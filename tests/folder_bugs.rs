#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;

use crate::support::{Sandbox, Screen, find};

const DOWN: &str = "\x1b[B";
const ESC: &str = "\x1b";
const ENTER: &str = "\r";
const TAB: &str = "\t";

fn read(sandbox: &Sandbox, path: &str) -> String {
    fs::read_to_string(sandbox.path(path)).unwrap_or_default()
}

fn lines(screen: &vt100::Screen) -> Vec<String> {
    screen.rows(0, screen.size().1.get()).collect()
}

/// The row under the cursor, as the focused panel draws it.
fn selected(screen: &vt100::Screen) -> String {
    let (rows, columns) = screen.size();
    (0..rows.get())
        .map(|row| {
            (0..columns.get())
                .filter_map(|column| screen.cell(row, column))
                .filter(|cell| cell.inverse())
                .map(|cell| {
                    if cell.has_contents() {
                        cell.contents()
                    } else {
                        " "
                    }
                })
                .collect::<String>()
        })
        .find(|row| !row.trim().is_empty())
        .unwrap_or_default()
}

fn wait_selected(screen: &Screen, name: &str) {
    screen.wait_until(&format!("the cursor on {name:?}"), |shown| {
        selected(shown).contains(name)
    });
}

fn wait_gone(screen: &Screen, text: &str) {
    screen.wait_until(&format!("{text:?} gone"), |shown| {
        find(shown, text).is_none()
    });
}

fn rescan(screen: &Screen) {
    wait_gone(screen, "Scanned in");
    screen.press("r");
    screen.wait_for("Scanned in");
}

/// `old/` only on the left and `new/` only on the right, then paired with each other.
fn paired(sandbox: &Sandbox, columns: u16) -> Screen {
    sandbox.write("left/old/f.txt", "from old\n");
    sandbox.write("right/new/f.txt", "from new, longer\n");
    paired_screen(sandbox, columns)
}

fn paired_screen(sandbox: &Sandbox, columns: u16) -> Screen {
    let screen = sandbox.open(columns, 24);
    screen.wait_for("old/");
    screen.press("j");
    wait_selected(&screen, "old/");
    screen.press("m");
    screen.wait_for("[pair: old/]");
    screen.press(&format!("{TAB}k"));
    wait_selected(&screen, "new/");
    screen.press("m");
    screen.wait_for("paired: old/");
    screen.press(TAB);
    screen
}

#[test]
fn a_swap_holds_through_a_rescan_and_copies_what_is_on_screen() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "was left\n");
    sandbox.write("right/a.txt", "was on the right\n");
    let screen = sandbox.open(120, 20);
    screen.wait_for("a.txt");

    screen.press("zs");
    screen.wait_for("17 B → 9 B");
    rescan(&screen);
    screen.wait_for("17 B → 9 B");
    screen.press("H>");
    screen.wait_for("identical");

    assert_eq!(read(&sandbox, "left/a.txt"), "was on the right\n");
    assert_eq!(read(&sandbox, "right/a.txt"), "was on the right\n");
}

#[test]
fn keys_that_arrive_together_each_act_on_the_row_the_previous_one_left() {
    let sandbox = Sandbox::new();
    for name in ["a.txt", "b.txt", "c.txt"] {
        sandbox.write(&format!("left/{name}"), format!("left {name}\n"));
        sandbox.write(&format!("right/{name}"), "right\n");
    }
    let screen = sandbox.open(100, 20);
    screen.wait_for("c.txt");

    screen.press(&format!("j{DOWN}>"));
    screen.wait_for("2 diffs");

    assert_eq!(read(&sandbox, "right/c.txt"), "left c.txt\n");
    assert_eq!(read(&sandbox, "right/b.txt"), "right\n");
}

#[test]
fn a_paired_folder_hands_each_side_its_own_path_to_the_editor_the_clipboard_and_the_diff() {
    let mut sandbox = Sandbox::new();
    let log = sandbox.path("log");
    let record = format!("echo \"$@\" >> '{}'", log.display());
    let editor = sandbox.script("bin/editor", &record);
    let viewer = sandbox.script("bin/viewer", &record);
    for clipboard in ["bin/wl-copy", "bin/pbcopy"] {
        sandbox.script(
            clipboard,
            &format!("cat >> '{0}'; echo >> '{0}'", log.display()),
        );
    }
    let path = format!(
        "{}:{}",
        sandbox.path("bin").display(),
        std::env::var("PATH").unwrap()
    );
    sandbox.set("PATH", &path);
    sandbox.set("WAYLAND_DISPLAY", "test");
    sandbox.set("EDITOR", &editor.display().to_string());
    sandbox.write(
        "config/dircmp/config.json",
        format!(r#"{{"diffCommand": "{}"}}"#, viewer.display()),
    );
    let screen = paired(&sandbox, 120);
    screen.press("l");
    screen.wait_for("f.txt");
    screen.press("j");
    wait_selected(&screen, "f.txt");

    let left = sandbox.path("left/old/f.txt").display().to_string();
    let right = sandbox.path("right/new/f.txt").display().to_string();
    let mut said = String::new();
    let mut expect = |keys: &str, line: &str| {
        said = format!("{said}{line}\n");
        screen.press(keys);
        screen.wait_on(&format!("the log to say {said:?}"), || {
            read(&sandbox, "log") == said
        });
    };
    expect(ENTER, &format!("{left} {right}"));
    expect("e", &left);
    expect("y", &left);
    expect(&format!("{TAB}e"), &right);
    expect("y", &right);
}

#[test]
fn deleting_the_right_side_of_a_paired_folder_removes_that_folder() {
    let sandbox = Sandbox::new();
    let screen = paired(&sandbox, 100);

    screen.press(&format!("{TAB}d"));
    screen.wait_for("Delete new");
    screen.press("y");
    wait_gone(&screen, "new/");

    assert!(!sandbox.path("right/new").exists());
    assert!(sandbox.path("left/old/f.txt").exists());
}

#[test]
fn copying_inside_a_paired_folder_writes_the_paired_file_and_shows_no_phantom_row() {
    let sandbox = Sandbox::new();
    let screen = paired(&sandbox, 100);
    screen.press("lj");
    wait_selected(&screen, "f.txt");

    screen.press(">");
    screen.wait_for("identical");

    assert_eq!(read(&sandbox, "right/new/f.txt"), "from old\n");
    assert!(!sandbox.path("right/old").exists());
    screen.press(TAB);
    screen.wait_until("no second old/ on the right", |shown| {
        lines(shown)
            .iter()
            .all(|line| line.matches("old/").count() <= 1 || line.contains("paired"))
    });
}

#[test]
fn a_nested_one_sided_file_is_copied_under_its_folders_and_undone_without_leftovers() {
    let sandbox = Sandbox::new();
    sandbox.write("left/only/sub/b", "x");
    let screen = sandbox.open(100, 20);
    screen.wait_for("only/");
    screen.press("zRG");
    wait_selected(&screen, "b ");

    screen.press(">");
    screen.wait_for("identical");
    assert_eq!(read(&sandbox, "right/only/sub/b"), "x");
    screen.wait_until("the folders named on both sides", |shown| {
        shown.contents().matches("only/ ").count() >= 2
            && shown.contents().matches("sub/ ").count() >= 2
    });

    screen.press("u");
    screen.wait_for("only in left");
    screen.wait_until("the folders gone from the right", |shown| {
        shown.contents().matches("only/ ").count() == 1
    });
    assert!(!sandbox.path("right/only").exists());
}

#[test]
fn copying_a_folder_asks_before_removing_and_keeps_ignored_entries() {
    let sandbox = Sandbox::new();
    sandbox.write("left/d/a", "new\n");
    sandbox.write("right/d/a", "old\n");
    sandbox.write("right/d/extra", "extra\n");
    sandbox.write("right/d/node_modules/kept", "kept\n");
    let screen = sandbox.open(100, 20);
    screen.wait_for("d/");

    screen.press(">");
    screen.wait_for("Delete 1 file only in d from right panel?");
    screen.press("n");
    screen.wait_until("the question closed", |shown| {
        find(shown, "Delete 1 file").is_none()
    });
    assert_eq!(read(&sandbox, "right/d/a"), "old\n");
    assert_eq!(read(&sandbox, "right/d/extra"), "extra\n");

    screen.press(">");
    screen.wait_for("Delete 1 file only in d from right panel?");
    screen.press("y");
    screen.wait_for("0 diffs");

    assert_eq!(read(&sandbox, "right/d/a"), "new\n");
    assert!(!sandbox.path("right/d/extra").exists());
    assert_eq!(read(&sandbox, "right/d/node_modules/kept"), "kept\n");
}

#[test]
fn copying_a_file_over_a_folder_of_the_same_name_asks_first() {
    let sandbox = Sandbox::new();
    sandbox.write("left/x", "a file\n");
    sandbox.write("right/x/inside", "in the folder\n");
    let screen = sandbox.open(100, 20);
    screen.wait_for("x/");

    screen.press("j>");
    screen.wait_for("Delete x from right panel?");
    screen.wait_for("1 file will go with it");
    screen.press("n");
    screen.wait_until("the question closed", |shown| {
        find(shown, "Delete x").is_none()
    });
    assert!(sandbox.path("right/x").is_dir());

    screen.press(">");
    screen.wait_for("Delete x from right panel?");
    screen.press("y");
    screen.wait_for("0 diffs");

    assert!(sandbox.path("right/x").is_file());
}

#[test]
fn a_pairing_survives_a_swap_and_a_refresh() {
    let sandbox = Sandbox::new();
    let screen = paired(&sandbox, 100);

    screen.press("zs");
    screen.wait_for("paired: new/");
    rescan(&screen);

    screen.wait_for("paired: new/");
}

#[test]
fn quick_ignore_keeps_the_space_a_name_starts_with() {
    let sandbox = Sandbox::new();
    sandbox.write("left/sub/ a.txt", "left\n");
    sandbox.write("right/sub/ a.txt", "right\n");
    sandbox.write("left/sub/a.txt", "same\n");
    sandbox.write("right/sub/a.txt", "same\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("sub/");
    screen.press("l");
    screen.wait_for("a.txt");
    screen.press("j");
    wait_selected(&screen, "a.txt");

    screen.press("i");
    screen.wait_for("(name)  \\ a.txt");
    screen.press("2");
    screen.wait_for("0 diffs");
}

#[test]
fn quick_ignore_hides_exactly_the_entry_chosen() {
    let sandbox = Sandbox::new();
    for name in ["[a].txt", "a.txt", "sub/[a].txt"] {
        sandbox.write(&format!("left/{name}"), "left\n");
        sandbox.write(&format!("right/{name}"), "right\n");
    }
    let screen = sandbox.open(100, 24);
    screen.wait_for("[a].txt");
    screen.press("j");
    wait_selected(&screen, "[a].txt");

    screen.press("i");
    screen.wait_for("Ignore: [a].txt");
    screen.press(ENTER);
    screen.wait_for("2 diffs");

    screen.press("ggl");
    screen.wait_until("the nested file kept and the root one hidden", |shown| {
        let rows = lines(shown);
        let mut named = rows.iter().filter(|line| line.contains("[a].txt"));
        named.next().is_some_and(|line| line.starts_with("┃  ")) && named.next().is_none()
    });
    assert!(screen.text().contains(" a.txt"), "{}", screen.text());
}

#[test]
fn the_cursor_stays_on_screen_after_a_resize_and_a_search() {
    let sandbox = Sandbox::new();
    for number in 0..40 {
        sandbox.write(&format!("left/f{number:02}"), "x");
    }
    let screen = sandbox.open(100, 30);
    screen.wait_for("f00");
    screen.press("Gkk");
    wait_selected(&screen, "f37");

    screen.resize(100, 10);
    wait_selected(&screen, "f37");

    screen.press("gg/f3");
    screen.press(ENTER);
    screen.press("G");
    wait_selected(&screen, "f39");
}

#[test]
fn the_cursor_follows_its_file_through_sort_filter_and_search() {
    let sandbox = Sandbox::new();
    for (name, size) in [("a.txt", 9), ("b.txt", 5), ("c.txt", 7), ("d.txt", 3)] {
        sandbox.write(&format!("left/{name}"), "x".repeat(size));
    }
    let screen = sandbox.open(100, 24);
    screen.wait_for("d.txt");
    screen.press("j");
    wait_selected(&screen, "b.txt");

    screen.press("S");
    screen.wait_for("name ↓");
    wait_selected(&screen, "b.txt");

    screen.press("fjjj");
    screen.press(ENTER);
    screen.wait_for("[only-left");
    wait_selected(&screen, "b.txt");

    screen.press("/b");
    screen.press(ENTER);
    wait_selected(&screen, "b.txt");
}

/// A file `x` facing a folder `x/`, with a later change after them.
fn file_facing_folder(sandbox: &Sandbox) -> Screen {
    sandbox.write("left/x", "a file\n");
    sandbox.write("right/x/inside", "in the folder\n");
    sandbox.write("left/same", "same\n");
    sandbox.write("right/same", "same\n");
    sandbox.write("left/zzz", "one\n");
    sandbox.write("right/zzz", "another\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("zzz");
    screen
}

#[test]
fn next_change_goes_past_a_file_and_folder_of_the_same_name() {
    let sandbox = Sandbox::new();
    let screen = file_facing_folder(&sandbox);

    screen.press("]c]c]c");
    wait_selected(&screen, "zzz");
    screen.press("[c");
    wait_selected(&screen, "x ");
}

#[test]
fn next_change_moves_within_a_filtered_list() {
    let sandbox = Sandbox::new();
    for (name, right) in [("a", "another"), ("c", "another")] {
        sandbox.write(&format!("left/{name}"), "one");
        sandbox.write(&format!("right/{name}"), right);
    }
    sandbox.write("left/b", "one");
    let screen = sandbox.open(100, 24);
    screen.wait_for("c ");
    screen.press("fjj");
    screen.press(ENTER);
    screen.wait_for("[modified");
    wait_selected(&screen, "a");

    screen.press("]c");
    wait_selected(&screen, "c");
}

#[test]
fn a_filter_keeps_only_the_matching_one_of_a_file_and_folder_of_the_same_name() {
    let sandbox = Sandbox::new();
    let screen = file_facing_folder(&sandbox);

    screen.press("fjjj");
    screen.press(ENTER);
    screen.wait_for("[only-left");

    wait_gone(&screen, "zzz");
    let text = screen.text();
    let below_header = text.split_once('\n').unwrap().1;
    assert!(!below_header.contains("x/"), "{text}");
}

#[test]
fn a_refused_delete_says_why_in_one_line_and_leaves_the_screen_whole() {
    let sandbox = Sandbox::new();
    sandbox.write("left/kept/file.txt", "kept\n");
    let folder = sandbox.path("left/kept");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    let screen = sandbox.open(100, 20);
    screen.wait_for("kept/");
    screen.press("lj");
    wait_selected(&screen, "file.txt");

    screen.press("d");
    screen.wait_for("Delete file.txt");
    screen.press("y");
    screen.wait_for("Permission denied");
    let shown = screen.text();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();

    assert!(
        shown.contains("file.txt") && shown.contains("┗━"),
        "{shown}"
    );
    assert!(sandbox.path("left/kept/file.txt").exists());
}

#[test]
fn a_compared_folder_that_vanishes_can_be_read_again_once_back() {
    let sandbox = Sandbox::new();
    sandbox.write("left/file.txt", "x");
    sandbox.write("right/file.txt", "x");
    let screen = sandbox.open(100, 20);
    screen.wait_for("file.txt");

    fs::rename(sandbox.path("right"), sandbox.path("gone")).unwrap();
    screen.press("r");
    screen.wait_for("Error:");
    fs::rename(sandbox.path("gone"), sandbox.path("right")).unwrap();
    screen.press("r");

    screen.wait_for("file.txt");
}

#[test]
fn narrow_panels_keep_the_names_and_cut_them_with_an_ellipsis() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a-rather-long-file-name.txt", "x");
    sandbox.write("left/a/b/c/d/e/f/g/h/i/j/k/l/m/n/deepest", "x");
    let screen = sandbox.open(44, 40);

    screen.wait_until("the long name cut at the end, with no size left", |shown| {
        find(shown, "a-rather-long-").is_some()
            && find(shown, "…").is_some()
            && find(shown, "1 B").is_none()
    });
    screen.press("zR");
    screen.wait_for("deep");
    screen.wait_until("every row on one line inside its panel", |shown| {
        lines(shown)
            .iter()
            .filter(|line| line.starts_with('┃'))
            .all(|line| line.ends_with('┃') && line.chars().count() == 44)
    });
}

#[test]
fn wide_and_control_characters_in_names_keep_one_row_each() {
    let sandbox = Sandbox::new();
    for name in [
        "new\nline",
        "tab\there",
        "red\x1b[31mname",
        "日本語のファイル名.txt",
        "cafe\u{301}.txt",
    ] {
        sandbox.write(&format!("left/{name}"), "x");
    }
    let screen = sandbox.open(100, 20);
    screen.wait_for("caf");

    screen.wait_until("five rows with their size on the same line", |shown| {
        lines(shown)
            .iter()
            .filter(|line| line.starts_with('┃') && line.contains("1 B"))
            .count()
            == 5
    });
    for escaped in [r"new\nline", r"tab\there", r"red\u{1b}[31mname"] {
        screen.wait_for(escaped);
    }
    screen.read(|shown| {
        let (row, column) = find(shown, "name").unwrap();
        assert_eq!(shown.cell(row, column).unwrap().fgcolor(), {
            let (row, column) = find(shown, "caf").unwrap();
            shown.cell(row, column).unwrap().fgcolor()
        });
    });
}

#[test]
fn every_screen_and_dialog_draws_at_any_size() {
    let sandbox = Sandbox::new();
    sandbox.write("left/folder/file.txt", "left\n");
    sandbox.write("right/folder/file.txt", "right side\n");
    sandbox.write("left/only.txt", "x");
    let screen = sandbox.open(100, 24);
    screen.wait_for("only.txt");

    let openers = [
        "?", "f", "s", "I", "K", "n", ".", "i", "d", "/", ",", "zs", "",
    ];
    let sizes = [(1, 1), (2, 3), (5, 2), (12, 4), (20, 5), (40, 10), (60, 15)];
    for opener in openers {
        screen.press(&format!("gg{opener}"));
        for (columns, rows) in sizes {
            screen.redraw_at(columns, rows);
            screen.press("j");
        }
        screen.redraw_at(100, 24);
        screen.press(ESC);
        screen.wait_until(&format!("{opener:?} closed"), |shown| {
            shown.contents().matches('┓').count() == 2 && find(shown, "[all (f)]").is_some()
        });
    }
    screen.press("zMgg");
    screen.wait_for("only.txt");
    assert!(!screen.text().contains("panicked"), "{}", screen.text());
}

#[test]
fn a_size_that_goes_and_comes_back_leaves_a_whole_screen() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "x");
    let screen = sandbox.open(100, 24);
    screen.wait_for("a.txt");

    screen.resize(20, 5);
    screen.resize(100, 24);
    screen.press("j");

    screen.wait_until("both panels and the status bar", |shown| {
        shown.contents().matches('┓').count() == 2
            && shown.contents().matches('┛').count() == 2
            && find(shown, "[all (f)]").is_some()
    });
}

#[test]
fn a_dialog_taller_than_the_screen_scrolls() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(60, 14);
    screen.wait_for("(empty)");

    screen.press("?");
    screen.wait_for("Focus left panel");
    screen.press(&"j".repeat(60));
    screen.wait_until("the first entry scrolled away", |shown| {
        find(shown, "Focus left panel").is_none()
    });
    screen.resize(60, 60);
    screen.press("gg");
    screen.wait_for("Focus left panel");

    screen.press(ESC);
    screen.wait_until("the help closed", |shown| {
        find(shown, "Focus left panel").is_none()
    });
    screen.resize(60, 9);
    screen.press("fG");
    screen.wait_for("Same");
}

#[test]
fn swapping_turns_the_sizes_of_the_status_line_around() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "one\n");
    sandbox.write("right/a.txt", "two\nthree\n");
    let screen = sandbox.open(100, 20);
    screen.wait_for("+2 -1 · 4 B → 10 B");

    screen.press("zs");

    screen.wait_for("+1 -2 · 10 B → 4 B");
}

#[test]
fn a_modified_link_is_described_in_the_status_line() {
    let sandbox = Sandbox::new();
    std::os::unix::fs::symlink("first-target", sandbox.path("left/link")).unwrap();
    std::os::unix::fs::symlink("second-target", sandbox.path("right/link")).unwrap();
    let screen = sandbox.open(120, 20);

    screen.wait_for("12 B → 13 B");
    assert!(!screen.text().contains("..."), "{}", screen.text());
}

#[test]
fn the_list_is_compared_again_after_the_editor() {
    let mut sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "one\n");
    sandbox.write("right/a.txt", "two\n");
    let editor = sandbox.script("editor", "echo two > \"$1\"");
    sandbox.set("EDITOR", &editor.display().to_string());
    let screen = sandbox.open(100, 20);
    screen.wait_for("1 diff");

    screen.press("e");

    screen.wait_for("0 diffs");
}

#[test]
fn a_missing_editor_and_a_failing_one_are_said() {
    let mut sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "one\n");
    let screen = sandbox.open(100, 20);
    screen.wait_for("a.txt");
    screen.press("e");
    screen.wait_for("No editor set");
    screen.press("q");

    sandbox.set("EDITOR", "false");
    let screen = sandbox.open(100, 20);
    screen.wait_for("a.txt");
    screen.press("e");
    screen.wait_for("The editor false failed");
    screen.press("q");

    sandbox.set("EDITOR", "no-such-editor");
    let screen = sandbox.open(100, 20);
    screen.wait_for("a.txt");
    screen.press("e");
    screen.wait_for("Failed to run: no-such-editor");
}

#[test]
fn the_editor_and_the_clipboard_refuse_the_side_that_lacks_the_entry() {
    let mut sandbox = Sandbox::new();
    sandbox.write("left/only-left.txt", "x");
    sandbox.set("EDITOR", "true");
    let screen = sandbox.open(100, 20);
    screen.wait_for("only-left.txt");

    screen.press(&format!("{TAB}e"));
    screen.wait_for("Only exists on left");
    screen.press("y");
    screen.wait_for("Only exists on left");
}

#[test]
fn a_key_already_taken_is_refused_by_the_keybindings_dialog() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(120, 35);
    screen.wait_for("(empty)");

    screen.press("K");
    screen.wait_for("Keybindings");
    screen.press("e");
    screen.press("\x7f");
    screen.press("j");
    screen.press(ENTER);

    screen.wait_for("is taken: Move cursor");
    assert!(
        !read(&sandbox, "config/dircmp/keybindings.json").contains("\"j\""),
        "{}",
        read(&sandbox, "config/dircmp/keybindings.json")
    );
}

#[test]
fn an_unreadable_keybindings_file_is_said_and_kept_aside_before_being_replaced() {
    let sandbox = Sandbox::new();
    sandbox.write("config/dircmp/keybindings.json", "{ not json");
    let screen = sandbox.open(120, 35);
    screen.wait_for("keybindings.json");

    screen.press("K");
    screen.wait_for("Keybindings");
    screen.press("e");
    screen.press("\x7f\x7f\x7f");
    screen.press("Z");
    screen.press(ENTER);
    screen.wait_on("the new file", || {
        read(&sandbox, "config/dircmp/keybindings.json").contains("\"Z\"")
    });

    assert_eq!(
        read(&sandbox, "config/dircmp/keybindings.json.bak"),
        "{ not json"
    );
}

#[test]
fn an_unreadable_keybindings_file_is_named_even_at_the_end_of_a_long_path() {
    let sandbox = Sandbox::new();
    sandbox.write("config/dircmp/keybindings.json", "{ not json");
    let screen = sandbox.open(60, 24);
    screen.wait_for("Default keys are used. Cannot read: …");
    screen.wait_for("keybindings.json");
}

#[test]
fn the_key_shown_in_the_action_menu_runs_the_action() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "x");
    let screen = sandbox.open(100, 20);
    screen.wait_for("a.txt");

    screen.press(".");
    screen.wait_for("Delete from left  d");
    screen.press("d");

    screen.wait_for("Delete a.txt from left panel?");
}

#[test]
fn ctrl_u_clears_a_text_field_and_alt_keys_do_nothing_in_the_list() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "x");
    sandbox.write("left/b.txt", "x");
    let screen = sandbox.open(100, 20);
    screen.wait_for("b.txt");

    screen.press("/zz");
    screen.wait_for("0 matches");
    screen.press("\x15");
    screen.wait_for("2 matches");
    screen.press(ENTER);

    screen.press(&format!("{ESC}d{ESC}j"));
    screen.press("j");
    wait_selected(&screen, "b.txt");
    assert!(!screen.text().contains("Delete"), "{}", screen.text());
}

#[test]
fn what_cannot_be_read_or_is_special_is_never_called_identical() {
    let sandbox = Sandbox::new();
    sandbox.write("left/locked", "aaaa");
    sandbox.write("right/locked", "bbbb");
    sandbox.write("left/socket", "");
    let _socket = std::os::unix::net::UnixListener::bind(sandbox.path("right/socket")).unwrap();
    let made = std::process::Command::new("mkfifo")
        .args([sandbox.path("left/pipe"), sandbox.path("right/pipe")])
        .status()
        .unwrap();
    assert!(made.success());
    fs::create_dir(sandbox.path("left/empty")).unwrap();
    let locked = sandbox.path("left/locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let screen = sandbox.open(100, 20);

    screen.wait_for("locked");
    screen.wait_for("pipe");
    screen.press("f");
    screen.press("j");
    screen.press(ENTER);
    screen.wait_for("[different");

    for name in ["locked", "socket", "empty/"] {
        screen.wait_for(name);
    }
}

fn only_differences(sandbox: &Sandbox, files: &[&str]) -> Screen {
    for file in files {
        sandbox.write(&format!("left/{file}"), "changed on the left\n");
        sandbox.write(&format!("right/{file}"), "right\n");
    }
    let screen = sandbox.open(100, 24);
    screen.wait_for("diffs");
    screen.press(&format!("fj{ENTER}"));
    screen.wait_for("[different (f)]");
    screen
}

#[test]
fn under_a_filter_each_copy_leaves_the_cursor_on_the_next_file() {
    let sandbox = Sandbox::new();
    let files = ["d/alpha", "d/beta", "e/gamma", "omega"];
    let screen = only_differences(&sandbox, &files);
    screen.press("j");
    wait_selected(&screen, "alpha");

    screen.press(">");
    wait_gone(&screen, "alpha");
    wait_selected(&screen, "beta");

    // The folder goes with its last file: the next folder takes its place.
    screen.press(">");
    wait_gone(&screen, "beta");
    wait_selected(&screen, "e/");

    screen.press("j>");
    wait_gone(&screen, "gamma");
    wait_selected(&screen, "omega");

    assert_eq!(read(&sandbox, "right/d/beta"), "changed on the left\n");
    assert_eq!(read(&sandbox, "right/omega"), "right\n");
}

#[cfg(target_os = "linux")]
#[test]
fn the_actions_menu_leaves_the_other_files_alone_once_its_own_has_left_the_list() {
    let mut sandbox = Sandbox::new();
    crate::trash::pause_at(&mut sandbox, "/alpha");
    sandbox.write("left/aa/alpha", "only on the left\n");
    let screen = only_differences(&sandbox, &["beta"]);
    wait_selected(&screen, "aa/");
    screen.press(">");
    crate::trash::wait_for_the_pause(&sandbox, &screen);
    screen.press(".");
    screen.wait_for("Copy to right");
    sandbox.write("pause.go", "");
    screen.wait_for("[1 diff]");

    screen.press(">");

    screen.wait_for("aa is no longer in the list");
    wait_gone(&screen, "Copy to right");
    assert_eq!(read(&sandbox, "right/beta"), "right\n");
}

#[test]
fn escape_typed_fast_before_a_key_and_control_chords_confirm_nothing() {
    let sandbox = Sandbox::new();
    sandbox.write("left/kept", "kept\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("kept");

    // Escape then Enter or a letter, typed fast, reach the app as that key with Alt.
    for typed in [format!("{ESC}y"), format!("{ESC}{ENTER}")] {
        screen.press("d");
        screen.wait_for("Confirm (y)");
        screen.press("k");
        screen.press(&typed);
        wait_gone(&screen, "Confirm (y)");
    }
    screen.press("d");
    screen.wait_for("Confirm (y)");
    screen.press("\x19");
    screen.press("n");
    wait_gone(&screen, "Confirm (y)");

    screen.press(".");
    screen.wait_for("Copy to right");
    screen.press(&format!("{ESC}{ENTER}"));
    wait_gone(&screen, "Copy to right");

    rescan(&screen);
    assert_eq!(read(&sandbox, "left/kept"), "kept\n");
    assert!(!sandbox.path("right/kept").exists());
}

#[test]
fn deleting_a_folder_names_the_ignored_files_it_takes() {
    let sandbox = Sandbox::new();
    sandbox.write("left/proj/.git/HEAD", "ref\n");
    sandbox.write("left/proj/web/node_modules/pkg/index.js", "x\n");
    sandbox.write("left/proj/web/index.js", "x\n");
    let screen = sandbox.open(120, 24);
    screen.wait_for("proj/");

    screen.press("d");
    screen.wait_for("Ignored files go too: .git, web/node_modules");
    screen.press("y");
    screen.wait_for("0 diffs");

    assert!(!sandbox.path("left/proj").exists());
}

#[test]
fn an_ignored_file_the_question_did_not_name_stops_the_deletion() {
    let sandbox = Sandbox::new();
    sandbox.write("left/proj/.git/HEAD", "ref\n");
    sandbox.write("left/proj/main.rs", "x\n");
    let screen = sandbox.open(120, 24);
    screen.wait_for("proj/");

    screen.press("d");
    screen.wait_for("Ignored files go too: .git");
    sandbox.write("left/proj/node_modules/index.js", "new\n");
    screen.press("y");

    screen.wait_for("Not deleted. It holds ignored files the question did not name");
    screen.wait_for("node_modules");
    assert_eq!(read(&sandbox, "left/proj/node_modules/index.js"), "new\n");
    assert_eq!(read(&sandbox, "left/proj/main.rs"), "x\n");
}

#[test]
fn deleting_a_file_named_like_a_paired_folder_s_partner_keeps_the_pair() {
    let sandbox = Sandbox::new();
    sandbox.write("left/new", "a file, not the folder\n");
    let screen = paired(&sandbox, 120);
    screen.press("G");
    screen.wait_for("only in left");
    screen.press("d");
    screen.wait_for("Confirm (y)");
    screen.press("y");
    screen.wait_for("[1 diff]");

    screen.wait_until("the pair still listed", |shown| {
        find(shown, "old/").is_some() && find(shown, "new/").is_some()
    });
}

#[test]
fn copying_over_a_folder_paired_with_another_asks_first() {
    let sandbox = Sandbox::new();
    let screen = paired(&sandbox, 120);
    sandbox.write("left/new/f.txt", "from the folder beside it\n");
    rescan(&screen);
    screen.press("gg");
    screen.wait_for("only in left");

    screen.press(">");
    screen.wait_for("Copy over new on right panel?");
    screen.wait_for("It is paired with old");
    screen.press("n");
    wait_gone(&screen, "Confirm (y)");
    assert_eq!(read(&sandbox, "right/new/f.txt"), "from new, longer\n");

    screen.press(">");
    screen.wait_for("Confirm (y)");
    screen.press("y");
    wait_gone(&screen, "Confirm (y)");
    screen.wait_on("the copy", || {
        read(&sandbox, "right/new/f.txt") == "from the folder beside it\n"
    });
}

#[test]
fn copying_a_file_over_a_folder_paired_with_another_names_what_goes() {
    let sandbox = Sandbox::new();
    sandbox.write("left/new", "a file, not the folder\n");
    let screen = paired(&sandbox, 120);
    screen.press("G");
    screen.wait_for("only in left");

    screen.press(">");

    screen.wait_for("Delete new from right panel?");
    screen.wait_for("It is paired with old");
    screen.wait_for("1 file will go with it");
    screen.press("y");
    screen.wait_on("the copy", || {
        read(&sandbox, "right/new") == "a file, not the folder\n"
    });
}

#[test]
fn merging_over_a_folder_paired_with_another_names_what_only_it_holds() {
    let sandbox = Sandbox::new();
    let screen = paired(&sandbox, 120);
    sandbox.write("left/new/g.txt", "from the folder beside it\n");
    rescan(&screen);
    screen.press("gg");
    screen.wait_for("only in left");

    screen.press(">");

    screen.wait_for("Copy over new on right panel?");
    screen.wait_for("1 file only in it will be deleted");
    screen.press("y");
    screen.wait_on("the copy", || {
        sandbox.path("right/new/g.txt").exists() && !sandbox.path("right/new/f.txt").exists()
    });
}

#[test]
fn copying_a_file_over_a_link_of_the_same_name_asks_first() {
    let sandbox = Sandbox::new();
    sandbox.write("left/x", "a file\n");
    sandbox.write("right/kept", "kept\n");
    std::os::unix::fs::symlink("kept", sandbox.path("right/x")).unwrap();
    let screen = sandbox.open(120, 24);
    screen.wait_for("x");
    screen.press("j");
    screen.wait_for("only in left");

    screen.press(">");

    screen.wait_for("Delete x from right panel?");
    assert!(sandbox.path("right/x").is_symlink());
}

#[test]
fn a_key_typed_right_after_a_long_jump_waits_for_it() {
    let sandbox = Sandbox::new();
    for index in 0..10_100 {
        sandbox.write(&format!("left/a/{index}"), "");
        sandbox.write(&format!("right/a/{index}"), "");
    }
    sandbox.write("left/z", "changed on the left\n");
    sandbox.write("right/z", "right\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("[1 diff]");

    screen.press("]cd");

    screen.wait_for("Delete z from left panel?");
}

#[test]
fn copying_a_paired_folder_from_its_own_line_names_no_other_line() {
    let sandbox = Sandbox::new();
    sandbox.write("right/new/extra.txt", "only in new\n");
    let screen = paired(&sandbox, 120);
    screen.press("gg");
    wait_selected(&screen, "old/");

    screen.press(">");

    screen.wait_for("Confirm (y)");
    let asked = screen.text();
    assert!(asked.contains("new"), "{asked}");
    assert!(!asked.contains("not with this line"), "{asked}");
}
