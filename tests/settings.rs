use std::path::Path;

use dircmp::settings::{Config, IgnorePatterns, Overrides, PairFile, Paths};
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
    loaded.save(&paths).unwrap();
    overrides.save(&paths).unwrap();
    patterns.save_global(&paths).unwrap();
    patterns.save_pair(&old_pair(&paths)).unwrap();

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

    let mut config = Config::load(&paths);
    config.show_hints = true;
    config.save(&paths).unwrap();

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

    let mut config = Config::load(&paths);
    config.show_hints = false;
    config.save(&paths).unwrap();
    config.show_hints = true;
    config.save(&paths).unwrap();

    let kept = std::fs::read_to_string(link.with_extension("json.bak")).unwrap();
    assert_eq!(kept, "{ \"theme\": \"nord\", oops");
    assert_eq!(std::fs::read_link(&link).unwrap(), real);
    let saved = std::fs::read_to_string(&real).unwrap();
    assert!(saved.contains("\"showHints\": true"), "{saved}");
}
