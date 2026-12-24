use crate::support::{Sandbox, find};

#[test]
fn folders_open_and_close_with_their_colours() {
    let sandbox = Sandbox::new();
    sandbox.write("left/same.txt", "same\n");
    sandbox.write("right/same.txt", "same\n");
    sandbox.write("left/folder/inside.txt", "left\n");
    sandbox.write("right/folder/inside.txt", "right, longer\n");
    let mut screen = sandbox.open(100, 24);

    screen.wait_for("folder/");
    screen.wait_for("same.txt");
    assert!(!screen.text().contains("inside.txt"));

    screen.press("l");
    screen.wait_for("inside.txt");
    screen.press("G");
    let colour = |text: &str| {
        screen.read(|shown| {
            let (row, column) = find(shown, text).unwrap();
            shown.cell(row, column).unwrap().fgcolor()
        })
    };
    assert_ne!(colour("inside.txt"), colour("same.txt"));

    screen.press("ggh");
    screen.wait_until("the folder closed", |shown| {
        find(shown, "inside.txt").is_none()
    });
    screen.press("q");
    assert_eq!(screen.wait_exit().exit_code(), 0);
}

#[test]
fn a_file_opens_and_closes() {
    let sandbox = Sandbox::new();
    sandbox.write("left/changed.txt", "one\n");
    sandbox.write("right/changed.txt", "two\n");
    let screen = sandbox.open(100, 24);

    screen.wait_for("1 diff");
    screen.press("\r");
    screen.wait_until("the file screen", |shown| find(shown, "1 diff").is_none());
    screen.press("q");
    screen.wait_for("1 diff");
}
