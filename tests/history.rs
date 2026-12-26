use std::path::Path;

use crate::support::{Sandbox, Screen, find};

fn open(sandbox: &Sandbox) -> Screen {
    let screen = sandbox.open(100, 30);
    screen.wait_for(" diff");
    screen
}

fn wait_file(screen: &Screen, path: &Path, contents: Option<&str>) {
    screen.wait_until(&format!("{contents:?} in {}", path.display()), |_| {
        std::fs::read_to_string(path).ok().as_deref() == contents
    });
}

fn row_of(screen: &vt100::Screen, text: &str) -> u16 {
    find(screen, text)
        .unwrap_or_else(|| panic!("no {text:?}"))
        .0
}

fn is_undone(screen: &vt100::Screen, step: &str) -> bool {
    find(screen, step).is_some() && row_of(screen, step) < row_of(screen, "── now ")
}

// Copies 1, deletes 2 on the left, then copies 3.
fn three_actions(sandbox: &Sandbox) -> Screen {
    for name in ["1.txt", "2.txt", "3.txt"] {
        sandbox.write(&format!("left/{name}"), "new\n");
        sandbox.write(&format!("right/{name}"), "old\n");
    }
    let screen = open(sandbox);
    screen.press(">");
    wait_file(&screen, &sandbox.path("right/1.txt"), Some("new\n"));
    screen.press("jd");
    screen.wait_for("Delete");
    screen.press("y");
    wait_file(&screen, &sandbox.path("left/2.txt"), None);
    screen.press("j>");
    wait_file(&screen, &sandbox.path("right/3.txt"), Some("new\n"));
    screen.press("gh");
    screen.wait_for("copy   →     3.txt");
    screen
}

#[test]
fn enter_goes_back_to_the_chosen_step_then_forward_again() {
    let sandbox = Sandbox::new();
    let screen = three_actions(&sandbox);
    screen.press("G");
    screen.wait_for("<enter>: undo 3");
    screen.press("\r");
    screen.wait_for("<enter>: redo 1");
    screen.read(|screen| {
        for step in [
            "copy   →     1.txt",
            "delete left  2.txt",
            "copy   →     3.txt",
        ] {
            assert!(is_undone(screen, step), "{step}");
        }
    });
    for name in ["1.txt", "3.txt"] {
        wait_file(&screen, &sandbox.path("right").join(name), Some("old\n"));
    }
    wait_file(&screen, &sandbox.path("left/2.txt"), Some("new\n"));

    screen.press("k");
    screen.wait_for("<enter>: redo 2");
    screen.press("\r");
    screen.wait_for("<enter>: undo 1");
    wait_file(&screen, &sandbox.path("right/1.txt"), Some("new\n"));
    wait_file(&screen, &sandbox.path("left/2.txt"), None);
    wait_file(&screen, &sandbox.path("right/3.txt"), Some("old\n"));
    screen.read(|screen| {
        assert!(is_undone(screen, "copy   →     3.txt"));
        assert!(!is_undone(screen, "delete left  2.txt"));
    });
}

#[test]
fn going_back_stops_at_the_first_refusal_and_touches_nothing_below() {
    let sandbox = Sandbox::new();
    let screen = three_actions(&sandbox);
    sandbox.write("left/2.txt", "later work\n");
    screen.press("G\r");
    screen.wait_for("✗ delete left  2.txt");
    screen.wait_for("Not undone. 2.txt: ");
    screen.wait_until("no Enter offered", |screen| {
        find(screen, "<enter>").is_none()
    });
    screen.press("\r");
    screen.press("k");
    screen.wait_for("<enter>: redo 1");
    screen.read(|screen| {
        assert!(is_undone(screen, "copy   →     3.txt"));
        assert!(!is_undone(screen, "delete left  2.txt"));
        assert!(!is_undone(screen, "copy   →     1.txt"));
    });
    wait_file(&screen, &sandbox.path("right/3.txt"), Some("old\n"));
    wait_file(&screen, &sandbox.path("left/2.txt"), Some("later work\n"));
    wait_file(&screen, &sandbox.path("right/1.txt"), Some("new\n"));
}

#[test]
fn u_moves_one_step_and_the_window_follows_from_the_file_screen_too() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "1\ntwo\n3\n");
    sandbox.write("right/a.txt", "1\n2\n3\n");
    let screen = open(&sandbox);
    screen.press("\r");
    screen.wait_for("hunk 1 of 1");
    screen.press(">");
    wait_file(&screen, &sandbox.path("right/a.txt"), Some("1\ntwo\n3\n"));
    screen.press("gh");
    screen.wait_for("hunk   →     a.txt");
    screen.press("u");
    screen.wait_for("<enter>: redo 1");
    wait_file(&screen, &sandbox.path("right/a.txt"), Some("1\n2\n3\n"));
    screen.press("U");
    screen.wait_for("<enter>: undo 1");
    wait_file(&screen, &sandbox.path("right/a.txt"), Some("1\ntwo\n3\n"));
    screen.press("u");
    screen.wait_for("<enter>: redo 1");
    screen.press("\x1b");
    screen.wait_for("hunk 1 of 1");
}

#[test]
fn a_swap_of_the_panels_turns_every_arrow() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "new\n");
    sandbox.write("right/b.txt", "new\n");
    // Wide enough for the whole path of a temporary folder on macOS.
    let screen = sandbox.open(240, 30);
    screen.wait_for(" diff");
    screen.press(">");
    wait_file(&screen, &sandbox.path("right/a.txt"), Some("new\n"));
    screen.press("gh");
    screen.wait_for("copy   →     a.txt");
    screen.press("q");
    screen.press("zs");
    screen.wait_until("the panels swapped", |screen| {
        let columns =
            ["left ━", "right ━"].map(|root| find(screen, root).map(|(_, column)| column));
        columns[1] < columns[0]
    });
    screen.press("gh");
    screen.wait_for("copy   ←     a.txt");
}

#[test]
fn a_step_in_the_folder_set_aside_is_named_after_it() {
    let sandbox = Sandbox::new();
    for (folder, contents) in [("laptop", "1\n"), ("desktop", "2\n"), ("server", "3\n")] {
        sandbox.write(&format!("{folder}/a.txt"), contents);
    }
    let screen = sandbox.open_with(&["laptop", "desktop", "server"], 100, 24);
    screen.wait_for("┏ server ━");
    screen.press(">");
    wait_file(&screen, &sandbox.path("desktop/a.txt"), Some("1\n"));
    screen.press("gh");
    screen.wait_for("copy   →     a.txt");
    screen.press("qo");
    screen.wait_for("┏ desktop ━");
    screen.press("gh");
    screen.wait_for("copy   to desktop a.txt");
    screen.press("\r");
    screen.wait_for("<enter>: redo 1");
    wait_file(&screen, &sandbox.path("desktop/a.txt"), Some("2\n"));
    wait_file(&screen, &sandbox.path("server/a.txt"), Some("3\n"));
}

#[test]
fn an_empty_history_says_what_lands_there() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "x\n");
    let screen = open(&sandbox);
    screen.press("gh");
    screen.wait_for("Nothing to undo");
    screen.press("\r");
    screen.press("\x1b");
    screen.wait_until("the window closed", |screen| {
        find(screen, "Nothing to undo").is_none()
    });
}

#[test]
fn an_empty_folder_is_not_counted_as_a_file() {
    let sandbox = Sandbox::new();
    sandbox.write("left/new/a.txt", "a\n");
    std::fs::create_dir(sandbox.path("left/new/empty")).unwrap();
    sandbox.write("right/other.txt", "x\n");
    let screen = open(&sandbox);
    screen.press(">");
    wait_file(&screen, &sandbox.path("right/new/a.txt"), Some("a\n"));
    screen.press("gh");
    screen.wait_for("new/");
    screen.wait_for(" 1 file");
}
