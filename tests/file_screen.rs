use crate::support::{Sandbox, Screen, find};

#[test]
fn diff_of_two_files_compares_their_bytes() {
    let sandbox = Sandbox::new();
    sandbox.write("latin-left", b"caf\xe9\n");
    sandbox.write("latin-right", b"caf\xe8\n");
    sandbox.write("one", b"a\0b\n");
    sandbox.write("two", b"a\0c\n");

    let said = |left, right| {
        let output = sandbox.run(&["diff", left, right]);
        String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned()
    };
    assert!(!said("latin-left", "latin-right").contains("identical"));
    assert_eq!(said("one", "two"), "Binary files differ");
    assert_eq!(said("one", "one"), "Files are identical");
}

fn numbered(lines: usize, changed: &[usize]) -> String {
    (1..=lines)
        .map(|number| match changed.contains(&number) {
            true => format!("new {number}\n"),
            false => format!("line {number}\n"),
        })
        .collect()
}

fn open_pair(sandbox: &Sandbox, left: &str, right: &str, columns: u16, rows: u16) -> Screen {
    sandbox.write("left/file.txt", left);
    sandbox.write("right/file.txt", right);
    sandbox.open_with(&["left/file.txt", "right/file.txt"], columns, rows)
}

// The text of the focused rows, which the left panel shows reversed.
fn focused(screen: &vt100::Screen) -> String {
    let (rows, columns) = screen.size();
    (0..rows.get())
        .map(|row| {
            (0..columns.get() / 2)
                .filter_map(|column| screen.cell(row, column))
                .filter(|cell| cell.inverse())
                .map(|cell| cell.contents())
                .collect::<String>()
        })
        .filter(|row| !row.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn wait_focused(screen: &Screen, text: &str) {
    screen.wait_until(&format!("{text:?} focused"), |screen| {
        focused(screen).contains(text)
    });
}

#[test]
fn a_file_pair_shows_its_hunks_and_the_keys_move_between_them() {
    let sandbox = Sandbox::new();
    let (left, right) = (numbered(60, &[]), numbered(60, &[10, 30, 50]));
    let mut screen = open_pair(&sandbox, &left, &right, 100, 14);

    screen.wait_for("hunk 1 of 3");
    screen.wait_for("left/file.txt");
    screen.wait_for("6 unchanged lines");
    wait_focused(&screen, "line 10");
    screen.press("j");
    screen.wait_for("hunk 2 of 3");
    wait_focused(&screen, "line 30");
    screen.press("G");
    wait_focused(&screen, "line 50");
    screen.press("k");
    wait_focused(&screen, "line 30");
    screen.press("gg");
    wait_focused(&screen, "line 10");
    screen.press("q");
    assert!(screen.wait_exit().success());
}

#[test]
fn z_and_ctrl_keys_scroll_around_the_focused_hunk() {
    let sandbox = Sandbox::new();
    let (left, right) = (numbered(80, &[]), numbered(80, &[10, 30, 50, 70]));
    let screen = open_pair(&sandbox, &left, &right, 100, 14);
    let at = |row: u16| {
        screen.wait_until(&format!("the change on row {row}"), |screen| {
            find(screen, "new 50").is_some_and(|found| found.0 == row)
        });
    };

    screen.wait_for("hunk 1 of 4");
    screen.press("jj");
    screen.wait_for("hunk 3 of 4");
    screen.press("zt");
    at(1);
    screen.press("zb");
    at(10);
    screen.press("zz");
    at(6);
    screen.press("\x05");
    at(5);
    screen.press("\x19\x19");
    at(7);
}

#[test]
fn braces_change_how_many_lines_surround_a_change() {
    let sandbox = Sandbox::new();
    let (left, right) = (numbered(20, &[]), numbered(20, &[10]));
    let screen = open_pair(&sandbox, &left, &right, 100, 30);

    screen.wait_for("context 3");
    screen.wait_for("6 unchanged lines");
    screen.press("}");
    screen.wait_for("context 4");
    screen.wait_for("5 unchanged lines");
    screen.press("{{{{{");
    screen.wait_for("context 0");
    screen.wait_for("9 unchanged lines");
}

#[test]
fn line_mode_steps_through_changed_lines_and_escape_leaves_it_first() {
    let sandbox = Sandbox::new();
    let (left, right) = (numbered(9, &[]), numbered(9, &[4, 5]));
    let mut screen = open_pair(&sandbox, &left, &right, 100, 16);

    screen.wait_for("hunk 1 of 1");
    screen.press("a");
    screen.wait_for("LINE 1 of 2");
    screen.press("j");
    screen.wait_for("LINE 2 of 2");
    screen.wait_until("only the second line focused", |screen| {
        focused(screen).contains("line 5") && !focused(screen).contains("line 4")
    });
    screen.press("\x1b");
    screen.wait_for("hunk 1 of 1");
    screen.press("q");
    assert!(screen.wait_exit().success());
}

#[test]
fn w_wraps_a_line_too_long_for_its_panel() {
    let sandbox = Sandbox::new();
    let long = format!("{} the-end\n", "word ".repeat(20));
    let screen = open_pair(&sandbox, "short\n", &long, 100, 12);

    screen.wait_for("›");
    assert!(!screen.text().contains("the-end"));
    screen.press("w");
    screen.wait_for("the-end");
    screen.press("w");
    screen.wait_until("the line cut again", |screen| {
        !screen.contents().contains("the-end")
    });
}

#[test]
fn tabs_wide_characters_and_carriage_returns_stay_on_their_row() {
    let sandbox = Sandbox::new();
    let left = "\tone\n日本語日本語日本語日本語日本語日本語\ncr\n\x1b[31mred\n";
    let right = "\ttwo\n日本語日本語日本語日本語日本語日本\ncr\r\n\x1b[31mred\n";
    let screen = open_pair(&sandbox, left, right, 40, 12);

    screen.wait_for("␍");
    screen.wait_until("every row between its borders", |screen| {
        (1..6).all(|row| {
            [0, 19, 20, 39].iter().all(|&column| {
                screen
                    .cell(row, column)
                    .is_some_and(|cell| cell.contents() == "┃")
            })
        })
    });
    assert!(screen.text().contains("1│         one"));
    assert!(screen.text().contains("\\x1b[31mred") || screen.text().contains("[31mred"));
}

#[test]
fn any_terminal_size_draws_the_file_screen_and_comes_back() {
    let sandbox = Sandbox::new();
    let (left, right) = (numbered(30, &[]), numbered(30, &[2, 20]));
    let mut screen = open_pair(&sandbox, &left, &right, 80, 16);
    screen.wait_for("hunk 1 of 2");

    screen.press("aw");
    for (columns, rows) in [(20, 5), (1, 1), (5, 3), (12, 40)] {
        screen.resize(columns, rows);
        screen.press("jkGzzzt}{");
    }
    screen.resize(80, 16);
    screen.wait_for("LINE ");
    screen.wait_for("new 20");
    screen.press("qq");
    assert!(screen.wait_exit().success());
}

#[test]
fn what_cannot_be_diffed_is_said_in_plain_words() {
    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "same\n", "same\n", 100, 12);
    screen.wait_for("Files are identical");

    sandbox.write("right/file.txt", b"a\0b");
    screen.press("r");
    screen.wait_for("Binary file — cannot display diff");

    std::fs::remove_file(sandbox.path("right/file.txt")).unwrap();
    screen.press("r");
    screen.wait_for("The right file no longer exists");

    std::fs::create_dir(sandbox.path("right/file.txt")).unwrap();
    screen.press("r");
    screen.wait_for("The right side is a folder");
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_named() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "one\n", "two\n", 100, 12);
    screen.wait_for("hunk 1 of 1");

    let locked = std::fs::Permissions::from_mode(0o000);
    std::fs::set_permissions(sandbox.path("left/file.txt"), locked).unwrap();
    screen.press("r");
    screen.wait_for("Cannot read the left file");
}

#[cfg(unix)]
#[test]
fn what_the_editor_saved_shows_when_it_closes() {
    use std::os::unix::fs::PermissionsExt;

    let mut sandbox = Sandbox::new();
    let editor = sandbox.write("editor", "#!/bin/sh\necho saved by the editor > \"$2\"\n");
    std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755)).unwrap();
    sandbox.set("EDITOR", &format!("{} --wait", editor.display()));
    let screen = open_pair(&sandbox, "one\n", "two\n", 100, 12);

    screen.wait_for("hunk 1 of 1");
    screen.press("\te");
    screen.wait_for("saved by the editor");
    screen.wait_for("hunk 1 of 1");
    assert_eq!(
        std::fs::read(sandbox.path("left/file.txt")).unwrap(),
        b"one\n"
    );
}

#[test]
fn an_editor_that_cannot_run_is_said_on_the_file_screen() {
    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "one\n", "two\n", 100, 12);
    screen.wait_for("hunk 1 of 1");
    screen.press("e");
    screen.wait_for("No editor set");

    let mut sandbox = Sandbox::new();
    sandbox.set("EDITOR", "false");
    let screen = open_pair(&sandbox, "one\n", "two\n", 100, 12);
    screen.wait_for("hunk 1 of 1");
    screen.press("e");
    screen.wait_for("The editor false failed");
}
