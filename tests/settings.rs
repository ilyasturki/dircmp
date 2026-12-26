use std::path::Path;

use dircmp::settings::{Config, Edit, IgnorePatterns, Overrides, PairFile, Paths};
use dircmp::side::Sides;

use crate::support::Sandbox;

const OLD_CONFIG: &[u8] = include_bytes!("settings/old-app/config.json");
const OLD_KEYBINDINGS: &[u8] = include_bytes!("settings/old-app/keybindings.json");
const OLD_IGNORE: &[u8] = include_bytes!("settings/old-app/ignore");
const OLD_PAIR: &[u8] = include_bytes!("settings/old-app/705927949a7a.ignore");
const OLD_PAIR_NAME: &str = "data/dircmp/pairs/705927949a7a.ignore";

fn paths(sandbox: &Sandbox) -> Paths {
    Paths {
        config: sandbox.path("config/dircmp"),
        data: sandbox.path("data/dircmp"),
        cache: sandbox.path("cache/dircmp"),
    }
}

fn old_pair(paths: &Paths) -> PairFile {
    PairFile::new(
        paths,
        Sides::new(
            Path::new("/tmp/dircmp-old-app/right"),
            Path::new("/tmp/dircmp-old-app/left"),
        ),
    )
}

#[test]
fn files_of_the_old_app_are_understood_and_written_back_identical() {
    let sandbox = Sandbox::new();
    let config = sandbox.write("config/dircmp/config.json", OLD_CONFIG);
    let keybindings = sandbox.write("config/dircmp/keybindings.json", OLD_KEYBINDINGS);
    let ignore = sandbox.write("data/dircmp/ignore", OLD_IGNORE);
    let pair = sandbox.write(OLD_PAIR_NAME, OLD_PAIR);
    let paths = paths(&sandbox);

    let loaded = Config::load(&paths);
    assert_eq!(loaded.date_locale.as_deref(), Some("fr-FR"));
    assert_eq!(loaded.diff_command.as_deref(), Some("nvim -d"));
    assert!(!loaded.show_hints && !loaded.nerd_font && loaded.folders_first);
    let overrides = Overrides::load(&paths);
    assert_eq!(overrides.get("switchPanel").unwrap().text(), "é, F");
    let patterns = IgnorePatterns::load(&paths, &old_pair(&paths));
    assert_eq!(
        patterns.iter().collect::<Vec<_>>(),
        [
            ".git",
            "node_modules",
            ".DS_Store",
            "caf\\ é !x",
            "*.log",
            "build/"
        ]
    );

    for file in [&config, &keybindings, &ignore, &pair] {
        std::fs::remove_file(file).unwrap();
    }
    loaded.save(&loaded, &paths).unwrap();
    overrides.save(&paths, &[]).unwrap();
    for pattern in &patterns.global {
        IgnorePatterns::edit_global(&paths, Edit::Add(pattern)).unwrap();
    }
    for pattern in &patterns.pair {
        old_pair(&paths).edit(Edit::Add(pattern)).unwrap();
    }

    for (file, old) in [
        (&config, OLD_CONFIG),
        (&keybindings, OLD_KEYBINDINGS),
        (&ignore, OLD_IGNORE),
        (&pair, OLD_PAIR),
    ] {
        let written = std::fs::read(file).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&written),
            String::from_utf8_lossy(old),
            "{}",
            file.display()
        );
    }
}

#[test]
fn dates_are_not_compared_when_the_file_does_not_say() {
    let sandbox = Sandbox::new();
    sandbox.write("config/dircmp/config.json", r#"{"showHints": false}"#);
    assert!(!Config::load(&paths(&sandbox)).compare_dates);
}

#[cfg(unix)]
#[test]
fn a_linked_settings_file_is_written_through_its_link() {
    let sandbox = Sandbox::new();
    let real = sandbox.write("dotfiles/config.json", OLD_CONFIG);
    let link = sandbox.path("config/dircmp/config.json");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let paths = paths(&sandbox);

    let before = Config::load(&paths);
    let mut config = before.clone();
    config.show_hints = true;
    config.save(&before, &paths).unwrap();

    assert_eq!(std::fs::read_link(&link).unwrap(), real);
    assert!(
        std::fs::read_to_string(&real)
            .unwrap()
            .contains("\"showHints\": true")
    );
}

#[cfg(unix)]
#[test]
fn an_unreadable_settings_file_is_kept_aside_before_the_first_saved_preference() {
    let sandbox = Sandbox::new();
    let real = sandbox.write("dotfiles/config.json", "{ \"theme\": \"nord\", oops");
    let link = sandbox.path("config/dircmp/config.json");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let paths = paths(&sandbox);

    let before = Config::load(&paths);
    let mut hidden = before.clone();
    hidden.show_hints = false;
    hidden.save(&before, &paths).unwrap();
    before.save(&hidden, &paths).unwrap();

    let kept = std::fs::read_to_string(link.with_extension("json.bak")).unwrap();
    assert_eq!(kept, "{ \"theme\": \"nord\", oops");
    assert_eq!(std::fs::read_link(&link).unwrap(), real);
    let saved = std::fs::read_to_string(&real).unwrap();
    assert!(saved.contains("\"showHints\": true"), "{saved}");
}

#[cfg(unix)]
mod saved_from_the_app {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use dircmp::settings::{Edit, PairFile};
    use dircmp::side::Sides;

    use crate::support::{BINARY, Sandbox, Screen, find};

    fn two_files(sandbox: &Sandbox) {
        for side in ["left", "right"] {
            sandbox.write(&format!("{side}/a.txt"), "x\n");
            sandbox.write(&format!("{side}/kept.log"), "x\n");
        }
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    fn pair_file(sandbox: &Sandbox) -> PathBuf {
        let roots = [sandbox.path("left"), sandbox.path("right")];
        let pair = PairFile::new(&super::paths(sandbox), Sides::new(&roots[0], &roots[1]));
        pair.edit(Edit::Add("seed")).unwrap();
        let mut pairs = std::fs::read_dir(sandbox.path("data/dircmp/pairs")).unwrap();
        pairs.next().unwrap().unwrap().path()
    }

    fn toggle_hints(screen: &Screen) {
        screen.press(",");
        screen.wait_for("Show help hints");
        screen.press("j\r");
        screen.wait_until("hints off", |shown| {
            shown
                .contents()
                .lines()
                .any(|line| line.contains("* Show help hints") && line.contains("no"))
        });
    }

    #[test]
    fn an_empty_key_leaves_the_other_shortcuts_working() {
        let sandbox = Sandbox::new();
        two_files(&sandbox);
        sandbox.write(
            "config/dircmp/keybindings.json",
            r#"{ "openInEditor": "", "refresh": [""] }"#,
        );
        let screen = sandbox.open(100, 30);
        screen.wait_for("a.txt");

        screen.press("zd,");
        screen.wait_until("dates compared, nothing to delete", |shown| {
            find(shown, "* Compare dates").is_some()
        });
    }

    #[test]
    fn ignoring_an_entry_starts_a_line_of_its_own() {
        let sandbox = Sandbox::new();
        two_files(&sandbox);
        let pair = pair_file(&sandbox);
        std::fs::write(&pair, "# mine\n*.log").unwrap();
        let screen = sandbox.open(100, 30);
        screen.wait_for("a.txt");

        screen.press("i");
        screen.wait_for("This comparison");
        screen.press("1");
        screen.wait_until("the entry hidden", |shown| find(shown, "a.txt").is_none());
        assert_eq!(read(&pair), "# mine\n*.log\n/a.txt\n");
    }

    #[test]
    fn a_preference_keeps_what_an_editor_wrote_and_only_writes_what_changed() {
        let sandbox = Sandbox::new();
        two_files(&sandbox);
        let config = sandbox.write("config/dircmp/config.json", "{}");
        let screen = sandbox.open(100, 30);
        screen.wait_for("a.txt");

        std::fs::write(
            &config,
            r#"{ "theme": "nord", "diffCommand": "meld", "nerdFont": "no" }"#,
        )
        .unwrap();
        toggle_hints(&screen);

        assert_eq!(
            read(&config),
            "{\n  \"theme\": \"nord\",\n  \"diffCommand\": \"meld\",\n  \"nerdFont\": \"no\",\n  \
             \"showHints\": false\n}\n"
        );
    }

    #[test]
    fn a_key_keeps_what_an_editor_wrote_while_the_dialog_was_open() {
        let sandbox = Sandbox::new();
        two_files(&sandbox);
        let keys = sandbox.write("config/dircmp/keybindings.json", "{}");
        let screen = sandbox.open(100, 30);
        screen.wait_for("a.txt");
        screen.press("K");
        screen.wait_for("Focus left panel");

        std::fs::write(&keys, r#"{ "mine": 3, "quit": 7, "refresh": "x" }"#).unwrap();
        screen.press("e");
        screen.wait_for("esc: cancel");
        screen.press("\x15v\r");
        screen.wait_until("the new key", |shown| {
            find(shown, "v *Focus left").is_some()
        });

        assert_eq!(
            read(&keys),
            "{\n  \"mine\": 3,\n  \"quit\": 7,\n  \"refresh\": \"x\",\n  \"focusLeft\": \"v\"\n}\n"
        );
        screen.press("d");
        screen.wait_until("the default", |shown| {
            find(shown, "H  Focus left").is_some()
        });
        assert_eq!(
            read(&keys),
            "{\n  \"mine\": 3,\n  \"quit\": 7,\n  \"refresh\": \"x\"\n}\n"
        );
    }

    #[test]
    fn a_pattern_is_found_by_its_text_and_the_lines_around_it_stay() {
        let sandbox = Sandbox::new();
        two_files(&sandbox);
        let global = sandbox.write("data/dircmp/ignore", "# logs\n*.log\n# end");
        let screen = sandbox.open(100, 30);
        screen.wait_for("a.txt");
        screen.press("I");
        screen.wait_for("*.log");

        std::fs::write(
            &global,
            "# tmp\r\n*.tmp\r\n# logs\r\n*.log\r\n\r\n# end\r\n",
        )
        .unwrap();
        screen.press("j\r");
        screen.wait_for("<enter>: save");
        screen.press("\x15*.bak\r");
        screen.wait_until("the list reread", |shown| {
            find(shown, "d: delete").is_some() && find(shown, "*.tmp").is_some()
        });
        assert_eq!(
            read(&global),
            "# tmp\r\n*.tmp\r\n# logs\r\n*.bak\r\n\r\n# end\r\n"
        );

        std::fs::write(&global, "*.new\n# logs\n*.bak\n*.tmp\n").unwrap();
        screen.press("d");
        screen.wait_until("the chosen one gone", |shown| {
            find(shown, "*.new").is_some() && find(shown, "*.bak").is_none()
        });
        assert_eq!(read(&global), "*.new\n# logs\n*.tmp\n");

        screen.press("a");
        screen.wait_for("Add:");
        screen.press("*.old\r");
        screen.wait_until("added", |shown| find(shown, "*.old").is_some());
        assert_eq!(read(&global), "*.new\n# logs\n*.tmp\n*.old\n");
    }

    #[test]
    fn a_settings_file_that_cannot_be_written_whole_is_left_as_it_was() {
        let sandbox = Sandbox::new();
        two_files(&sandbox);
        let before = format!("{{ \"note\": \"{}\" }}\n", "a".repeat(4000));
        let config = sandbox.write("config/dircmp/config.json", &before);
        // The write fails past the first block, as on a full disk.
        let script = "trap '' XFSZ; ulimit -f 1; exec \"$0\" left right";
        let screen = sandbox.start(Path::new("/bin/sh"), &["-c", script, BINARY], 100, 30);
        screen.wait_for("a.txt");

        screen.press(",");
        screen.wait_for("Show help hints");
        screen.press("j\rq");
        screen.wait_for("Failed to save preferences");

        assert_eq!(read(&config), before);
        let beside = std::fs::read_dir(config.parent().unwrap()).unwrap();
        assert_eq!(beside.count(), 1);
    }

    #[test]
    fn a_temporary_file_left_behind_does_not_cost_a_save() {
        let sandbox = Sandbox::new();
        two_files(&sandbox);
        let config = sandbox.write("config/dircmp/config.json", "{}");
        let screen = sandbox.open(100, 30);
        screen.wait_for("a.txt");
        let left = format!("config/dircmp/.config.json.{}.tmp", screen.process_id());
        sandbox.write(&left, "{");

        toggle_hints(&screen);

        screen.wait_until("the preference saved", |_| {
            read(&config).contains("\"showHints\": false")
        });
    }

    #[test]
    fn a_save_goes_through_links_and_keeps_the_rights() {
        let sandbox = Sandbox::new();
        two_files(&sandbox);
        let real = sandbox.write("dotfiles/config.json", "{}");
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = sandbox.path("config/dircmp/config.json");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        let hop = sandbox.path("dotfiles/hop.json");
        std::os::unix::fs::symlink("config.json", &hop).unwrap();
        std::os::unix::fs::symlink("../../dotfiles/hop.json", &link).unwrap();
        let screen = sandbox.open(100, 30);
        screen.wait_for("a.txt");

        toggle_hints(&screen);

        assert!(link.symlink_metadata().unwrap().is_symlink());
        assert!(hop.symlink_metadata().unwrap().is_symlink());
        assert!(read(&real).contains("\"showHints\": false"));
        let mode = std::fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o640);
    }

    #[test]
    fn a_writable_settings_file_in_a_read_only_folder_is_saved() {
        let sandbox = Sandbox::new();
        two_files(&sandbox);
        let config = sandbox.write("config/dircmp/config.json", "{}");
        let folder = config.parent().unwrap();
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o500)).unwrap();
        let screen = sandbox.open(100, 30);
        screen.wait_for("a.txt");

        toggle_hints(&screen);

        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(read(&config).contains("\"showHints\": false"));
    }
}

#[test]
fn files_edited_by_hand_keep_their_comments_and_unknown_keys() {
    let sandbox = Sandbox::new();
    let ignore = sandbox.write("data/dircmp/ignore", b"\xef\xbb\xbf# caf\xe9\na\n");
    let paths = paths(&sandbox);
    let pair = old_pair(&paths);
    let pair_path = sandbox.write(OLD_PAIR_NAME, "# mine\n\n  b  \n# end\n");

    IgnorePatterns::edit_global(&paths, Edit::Add("c")).unwrap();
    pair.edit(Edit::Remove("b")).unwrap();

    assert_eq!(
        std::fs::read(&ignore).unwrap(),
        b"\xef\xbb\xbf# caf\xe9\na\nc\n"
    );
    assert_eq!(
        std::fs::read_to_string(&pair_path).unwrap(),
        "# mine\n\n# end\n"
    );
}
