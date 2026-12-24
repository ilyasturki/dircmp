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
