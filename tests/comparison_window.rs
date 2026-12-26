use crate::support::{Sandbox, Screen, find};

const OPEN: &str = "\x07";

fn started(sandbox: &Sandbox) -> Screen {
    let screen = sandbox.open(100, 30);
    screen.wait_for(" diff");
    screen
}

fn write_both(sandbox: &Sandbox, path: &str, contents: [&str; 2]) {
    for (side, contents) in ["left", "right"].into_iter().zip(contents) {
        sandbox.write(&format!("{side}/{path}"), contents);
    }
}

// docs: 1 changed. src: 2 only left, 1 changed, 1 only right. At the top: 1 same.
fn mixed(sandbox: &Sandbox) {
    write_both(sandbox, "docs/guide.md", ["old\n", "new!\n"]);
    write_both(sandbox, "src/main.rs", ["old\n", "new!\n"]);
    write_both(sandbox, "readme.md", ["same\n", "same\n"]);
    sandbox.write("left/src/a.rs", "a\n");
    sandbox.write("left/src/deep/b.rs", "b\n");
    sandbox.write("right/src/c.rs", "c\n");
}

#[test]
fn the_counts_are_those_of_the_status_bar_and_of_check_stat() {
    let sandbox = Sandbox::new();
    mixed(&sandbox);
    let screen = started(&sandbox);
    screen.press(OPEN);
    screen.wait_for("2 only left  2 differ  1 same  1 only right");
    for shown in [
        "[5 diffs]",
        "5 files · 17 B",
        "4 files · 17 B",
        "Where                       left differ  right",
        "▸ src/                         2      1      1",
        "  docs/                               1",
        "Every byte compared, dates ignored",
        "Ignored: .git, node_modules, .DS_Store",
    ] {
        screen.wait_for(shown);
    }
    let stat = sandbox.answer(&["check", "--stat", "left", "right"]);
    assert_eq!(
        stat.lines(),
        ["2 modified, 2 only in left, 1 only in right"]
    );
}

#[test]
fn enter_goes_to_the_chosen_folder_even_when_the_filter_hid_it() {
    let sandbox = Sandbox::new();
    mixed(&sandbox);
    let screen = started(&sandbox);
    screen.press(OPEN);
    screen.wait_for("▸ src/");
    screen.press("\r");
    screen.wait_for("4 different files");

    screen.press("fjjj\r");
    screen.wait_for("[only-left (f)]");
    screen.press(OPEN);
    screen.wait_for("Filter in force: only-left. All files counted.");
    screen.press("j");
    screen.wait_for("▸ docs/");
    screen.press("\r");
    screen.wait_for("Filter off: it hid docs/");
    for shown in ["[all (f)]", "1 different file"] {
        screen.wait_for(shown);
    }
}

#[test]
fn a_folder_paired_by_hand_is_counted_once() {
    let sandbox = Sandbox::new();
    sandbox.write("left/old/same.txt", "same\n");
    sandbox.write("right/new/same.txt", "same\n");
    sandbox.write("left/old/more.txt", "more\n");
    let screen = started(&sandbox);
    screen.press(OPEN);
    screen.wait_for("2 only left  0 differ  0 same  1 only right");
    screen.press("\x1b");
    screen.wait_until("the window closed", |screen| {
        find(screen, "only left").is_none()
    });
    screen.press("gg");
    screen.press("mjm");
    screen.wait_for("paired: ");
    screen.press(OPEN);
    screen.wait_for("1 only left  0 differ  1 same  0 only right");
    for shown in ["[1 diff]", "2 files", "1 file ·"] {
        screen.wait_for(shown);
    }
}

#[test]
fn identical_folders_say_how_they_were_compared() {
    let sandbox = Sandbox::new();
    write_both(&sandbox, "a.txt", ["same\n", "same\n"]);
    write_both(&sandbox, "b/c.txt", ["same\n", "same\n"]);
    let screen = started(&sandbox);
    screen.press(OPEN);
    screen.wait_for("Identical: all 2 files are the same");
    screen.wait_for("Every byte compared, dates ignored");
    screen.wait_for("  esc: close");
    assert!(!screen.text().contains("Where"));
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_comes_before_the_folders() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new();
    mixed(&sandbox);
    write_both(&sandbox, "docs/secret", ["same\n", "same\n"]);
    let locked = std::fs::Permissions::from_mode(0o000);
    let secret = sandbox.path("left/docs/secret");
    std::fs::set_permissions(&secret, locked).unwrap();
    if std::fs::read(&secret).is_ok() {
        return;
    }
    let screen = started(&sandbox);
    screen.press(OPEN);
    screen.wait_for("2 only left  3 differ  1 same  1 only right");
    screen.wait_for("| esc: close");
    let shown = screen.text();
    let row = |text| {
        let row = shown.lines().position(|line| line.contains(text));
        row.unwrap_or_else(|| panic!("no {text:?} in\n{shown}"))
    };
    let said = row("1 could not be read: counted as different");
    assert_eq!(row("docs/secret: Permission denied"), said + 1);
    assert!(said < row("Where  "));
}

#[test]
fn ten_thousand_files_are_counted_too() {
    let sandbox = Sandbox::new();
    write_both(&sandbox, "same.txt", ["same\n", "same\n"]);
    for index in 0..10_001 {
        sandbox.write(&format!("left/many/{index}.txt"), "");
    }
    let screen = started(&sandbox);
    screen.press(OPEN);
    screen.wait_for("10001 only left");
    for shown in ["▸ many/", "1 same"] {
        screen.wait_for(shown);
    }
}

#[test]
fn an_empty_folder_differs_without_being_a_file() {
    let sandbox = Sandbox::new();
    write_both(&sandbox, "a.txt", ["same\n", "same\n"]);
    std::fs::create_dir(sandbox.path("left/empty")).unwrap();
    let screen = started(&sandbox);
    screen.press(OPEN);
    screen.wait_for("1 only left  0 differ  1 same  0 only right");
    screen.wait_for("1 file · 5 B                      1 file · 5 B");
}

#[cfg(unix)]
#[test]
fn a_low_terminal_says_that_the_list_of_folders_goes_on() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new();
    for index in 1..=12 {
        sandbox.write(&format!("left/dir{index:02}/a.txt"), "a\n");
    }
    for index in 1..=4 {
        write_both(&sandbox, &format!("u{index}"), ["a\n", "a\n"]);
        let locked = std::fs::Permissions::from_mode(0o000);
        std::fs::set_permissions(sandbox.path(&format!("left/u{index}")), locked).unwrap();
    }
    if std::fs::read(sandbox.path("left/u1")).is_ok() {
        return;
    }
    let screen = sandbox.open(80, 24);
    screen.wait_for(" diff");
    screen.press(OPEN);
    screen.wait_for("4 could not be read: counted as different");
    screen.wait_for("↓ 10 more");
    screen.press("G");
    screen.wait_for("▸ dir12/");
    screen.wait_for("↑ 10 more");
}
