use crate::support::{Sandbox, Screen, find};

const CLEAR: &str = "\x15";
const ESCAPE: &str = "\x1b";

fn listed(screen: &Screen, names: &'static [&str], hidden: &'static [&str]) {
    screen.wait_until("the listed entries", |shown| {
        find(shown, "Ignore Patterns").is_none()
            && names.iter().all(|name| find(shown, name).is_some())
            && hidden.iter().all(|name| find(shown, name).is_none())
    });
}

fn two_files(sandbox: &Sandbox) {
    for side in ["left", "right"] {
        sandbox.write(&format!("{side}/kept.log"), "x\n");
        sandbox.write(&format!("{side}/kept.txt"), "x\n");
    }
}

#[test]
fn an_ignore_pattern_is_added_edited_and_deleted_and_outlives_the_app() {
    let sandbox = Sandbox::new();
    two_files(&sandbox);
    let mut screen = sandbox.open(100, 30);
    screen.wait_for("kept.log");

    screen.press("I");
    screen.wait_for("No patterns defined");
    screen.press("a");
    screen.wait_for("Add:");
    screen.press("*.log\r");
    screen.wait_for("d: delete");
    screen.press("q");
    listed(&screen, &["kept.txt"], &["kept.log"]);
    screen.press("q");
    screen.wait_exit();

    let mut screen = sandbox.open(100, 30);
    screen.wait_for("kept.txt");
    listed(&screen, &["kept.txt"], &["kept.log"]);
    screen.press("I");
    screen.wait_for("*.log");
    screen.press("\r");
    screen.wait_for("<enter>: save");
    screen.press(&format!("{CLEAR}*.txt\r"));
    screen.wait_for("d: delete");
    screen.press("q");
    listed(&screen, &["kept.log"], &["kept.txt"]);

    screen.press("I");
    screen.wait_for("*.txt");
    screen.press("d");
    screen.wait_for("No patterns defined");
    screen.press("q");
    listed(&screen, &["kept.log", "kept.txt"], &[]);
    screen.press("q");
    screen.wait_exit();
}

#[test]
fn a_preference_applies_at_once_and_outlives_the_app() {
    let sandbox = Sandbox::new();
    two_files(&sandbox);
    let mut screen = sandbox.open(100, 30);
    screen.wait_for("space: push");

    screen.press(",");
    screen.wait_for("Show help hints");
    screen.press("j\r");
    screen.wait_until("hints off", |shown| {
        shown
            .contents()
            .lines()
            .any(|line| line.contains("* Show help hints") && line.contains("no"))
    });
    screen.press("q");
    screen.wait_until("the hints gone", |shown| {
        find(shown, "Preferences").is_none() && find(shown, "space: push").is_none()
    });
    screen.press("q");
    screen.wait_exit();

    let screen = sandbox.open(100, 30);
    screen.wait_for("kept.txt");
    assert!(!screen.text().contains("space: push"));
}

#[test]
fn a_rebound_key_acts_at_once_and_outlives_the_app() {
    let sandbox = Sandbox::new();
    two_files(&sandbox);
    let mut screen = sandbox.open(100, 30);
    screen.wait_for("kept.txt");

    screen.press("K");
    screen.wait_for("Focus left panel");
    screen.press("\r");
    screen.wait_for("esc: cancel");
    screen.press(&format!("{CLEAR}x\r"));
    screen.wait_for("d: reset");
    screen.press(ESCAPE);
    screen.wait_until("the list again", |shown| find(shown, "d: reset").is_none());
    screen.press("\tx.");
    screen.wait_for("Delete from left");
    screen.press(ESCAPE);
    screen.wait_until("the menu gone", |shown| {
        find(shown, "Delete from").is_none()
    });
    screen.press("q");
    screen.wait_exit();

    let screen = sandbox.open(100, 30);
    screen.wait_for("kept.txt");
    screen.press("\t.");
    screen.wait_for("Delete from right");
    screen.press(ESCAPE);
    screen.wait_until("the menu gone", |shown| {
        find(shown, "Delete from").is_none()
    });
    screen.press("x.");
    screen.wait_for("Delete from left");
}

#[test]
fn a_short_screen_keeps_the_question_of_a_confirmation_and_scrolls_the_rest() {
    let sandbox = Sandbox::new();
    sandbox.write("right/data/one", "1\n");
    sandbox.write("right/data/two", "2\n");
    let screen = sandbox.open(100, 30);
    screen.wait_for("data");
    screen.press("\td");
    screen.wait_for("Cancel (n)");

    for rows in [11, 8, 6] {
        screen.resize(100, rows);
        screen.wait_until("the question and its count", |shown| {
            shown.size().0.get() == rows
                && find(shown, "Delete data from right panel?").is_some()
                && find(shown, "2 files will go with it").is_some()
        });
    }
    screen.wait_for("↓");
    screen.press("jjj");
    screen.wait_for("Cancel (n)");
    screen.wait_for("↑");
}

#[test]
fn a_terminal_too_small_for_the_question_confirms_nothing() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "x\n");
    let screen = sandbox.open(100, 30);
    screen.wait_for("a.txt");
    screen.press("d");
    screen.wait_for("Delete a.txt from left panel?");

    screen.resize(20, 5);
    screen.wait_for("Terminal too");
    screen.press("yk\r");
    screen.wait_until("the dialog closed", |shown| {
        find(shown, "Terminal too").is_none()
    });
    screen.resize(100, 30);
    screen.wait_for("a.txt");
    assert!(sandbox.path("left/a.txt").exists());
}

#[test]
fn a_long_name_wraps_in_the_dialogs_that_show_it() {
    let sandbox = Sandbox::new();
    let name = format!("{}-the-end.txt", "long-name-".repeat(10));
    sandbox.write(&format!("left/{name}"), "x\n");
    let screen = sandbox.open(80, 24);
    screen.wait_for("long-name-");

    for (key, dialog) in [("d", "Cancel (n)"), (".", "Delete"), ("i", "Ignore:")] {
        screen.press(key);
        screen.wait_until(&format!("the whole name after {key:?}"), |shown| {
            find(shown, dialog).is_some() && find(shown, "-the-end.txt").is_some()
        });
        screen.press(ESCAPE);
        screen.wait_until("the dialog closed", |shown| {
            find(shown, "-the-end.txt").is_none()
        });
    }
}

#[test]
fn help_wraps_a_long_description() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(120, 35);
    screen.wait_for("Scanned in");
    screen.press("?");
    screen.wait_for("Keybindings");
    screen.press("/pair");
    screen.wait_for("diff them");
}

#[test]
fn a_long_entry_in_a_text_field_shows_all_of_it_and_the_cursor() {
    let sandbox = Sandbox::new();
    two_files(&sandbox);
    let screen = sandbox.open(80, 24);
    screen.wait_for("kept.log");
    screen.press("I");
    screen.wait_for("No patterns defined");
    screen.press("a");
    screen.wait_for("Add:");

    screen.press(&format!("START{}END", "a".repeat(80)));
    screen.press("\x1b[D\x1b[D\x1b[D");
    screen.wait_until("both ends and the cursor on the E of END", |shown| {
        find(shown, "START").is_some()
            && find(shown, "END")
                .is_some_and(|(row, column)| shown.cell(row, column).unwrap().inverse())
    });
}

#[cfg(unix)]
#[test]
fn a_text_taller_than_its_dialog_follows_the_cursor() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "x");
    let typed: String = (0..100).map(|number| format!("{number:03}")).collect();
    let (columns, rows) = (40, 8);
    for open in ["Ia", ",\r", "K\r", "?/", "n/"] {
        let screen = sandbox.open(columns, rows);
        screen.wait_for("a.txt");
        screen.press(open);
        screen.press(&typed);
        screen.press(&"\x1b[D".repeat(200));
        screen.press("@\x1b[D");
        screen.wait_until("the cursor on what was typed last", |shown| {
            let mut cells = (0..rows).flat_map(|row| (0..columns).map(move |column| (row, column)));
            cells.any(|(row, column)| {
                let cell = shown.cell(row, column);
                cell.is_some_and(|cell| cell.inverse() && cell.contents() == "@")
            })
        });
    }
}

#[test]
fn ignoring_a_very_long_name_keeps_both_choices_in_sight() {
    let sandbox = Sandbox::new();
    sandbox.write(&format!("left/{}.txt", "n".repeat(111)), "x");
    let screen = sandbox.open(40, 12);
    screen.wait_for("nnn");
    screen.press("i");
    screen.wait_until("both choices, the first selected", |shown| {
        find(shown, "▸ This comparison  /n").is_some() && find(shown, "  Global  /n").is_some()
    });
    screen.press("j");
    screen.wait_until("both choices, the second selected", |shown| {
        find(shown, "  This comparison  /n").is_some() && find(shown, "▸ Global  /n").is_some()
    });
}
