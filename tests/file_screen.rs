use std::path::Path;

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
    screen.wait_for(&["left", "file.txt"].join(std::path::MAIN_SEPARATOR_STR));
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
fn gh_in_line_mode_keeps_the_focused_line() {
    let sandbox = Sandbox::new();
    let (left, right) = (numbered(9, &[]), numbered(9, &[4, 5]));
    let screen = open_pair(&sandbox, &left, &right, 100, 16);

    screen.wait_for("hunk 1 of 1");
    screen.press("a");
    screen.press("j");
    screen.wait_for("LINE 2 of 2");
    screen.press("gh");
    screen.wait_for("Nothing to undo");
    screen.press("\x1b");
    screen.wait_until("the window closed", |screen| {
        find(screen, "Nothing to undo").is_none()
    });
    screen.wait_for("LINE 2 of 2");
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
    // Else the app may see only the size it started at, and redraw only what it thinks changed.
    screen.wait_until("the last small size drawn", |screen| {
        find(screen, "┗").is_some_and(|(row, _)| row > 16)
    });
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
    screen.wait_for(" identical");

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

#[test]
fn a_path_that_is_not_there_is_named_in_red() {
    let mut sandbox = Sandbox::new();
    sandbox.write("file", "one\n");
    let colour = |sandbox: &Sandbox| {
        let screen = sandbox.open_with(&["file", "nope"], 100, 12);
        screen.wait_for("Path not found");
        screen.read(|screen| {
            let (row, column) = find(screen, "Path not found").unwrap();
            screen.cell(row, column).unwrap().fgcolor()
        })
    };
    assert_eq!(colour(&sandbox), vt100::Color::Idx(1));

    let piped = sandbox.run(&["file", "nope"]);
    assert!(!piped.stderr.contains(&0x1b));

    sandbox.set("NO_COLOR", "1");
    assert_eq!(colour(&sandbox), vt100::Color::Default);
}

#[cfg(unix)]
#[test]
fn a_file_replaced_by_a_special_one_is_not_read() {
    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "one\n", "two\n", 100, 12);
    screen.wait_for("hunk 1 of 1");

    let path = sandbox.path("right/file.txt");
    std::fs::remove_file(&path).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(path).unwrap();
    screen.press("r");
    screen.wait_for("The right side is not a regular file");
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

// Waits for the file to hold exactly those bytes: the copy happens behind the screen.
fn wait_bytes(screen: &Screen, path: &Path, expected: &[u8]) {
    screen.wait_until(&format!("{path:?} rewritten"), |_| {
        std::fs::read(path).is_ok_and(|bytes| bytes == expected)
    });
}

#[test]
fn copying_a_hunk_keeps_every_other_byte_of_the_file() {
    let sandbox = Sandbox::new();
    let (left, right) = (
        b"caf\xe9\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\nold\r\nend",
        b"caf\xe9\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\nnew\r\nend",
    );
    sandbox.write("left/f", left);
    let target = sandbox.write("right/f", right);
    let screen = sandbox.open_with(&["left/f", "right/f"], 100, 14);
    screen.wait_for("hunk 1 of 1");

    screen.press(">");
    wait_bytes(&screen, &target, left);
    screen.wait_for(" identical");
    screen.press("u");
    wait_bytes(&screen, &target, right);
    screen.wait_for("hunk 1 of 1");
    screen.press("U");
    wait_bytes(&screen, &target, left);
}

#[test]
fn each_key_copies_to_the_side_it_names() {
    let sandbox = Sandbox::new();
    let left = sandbox.write("left/f", "left\n");
    let right = sandbox.write("right/f", "right\n");
    let screen = sandbox.open_with(&["left/f", "right/f"], 100, 14);
    let undone = || {
        screen.press("u");
        wait_bytes(&screen, &left, b"left\n");
        wait_bytes(&screen, &right, b"right\n");
        screen.wait_for("hunk 1 of 1");
    };
    screen.wait_for("hunk 1 of 1");

    screen.press("<");
    wait_bytes(&screen, &left, b"right\n");
    screen.wait_for(" identical");
    undone();
    screen.press(" ");
    wait_bytes(&screen, &right, b"left\n");
    screen.wait_for(" identical");
    undone();
    screen.press("\t ");
    wait_bytes(&screen, &left, b"right\n");
}

#[test]
fn a_file_without_a_final_newline_copies_without_inventing_one() {
    let sandbox = Sandbox::new();
    sandbox.write("left/f", "x\nsame");
    let target = sandbox.write("right/f", "x\nsame\n");
    let screen = sandbox.open_with(&["left/f", "right/f"], 100, 14);
    screen.wait_for("hunk 1 of 1");
    assert!(!screen.text().contains("No newline"));

    screen.press(">");
    wait_bytes(&screen, &target, b"x\nsame");
}

#[test]
fn a_last_newline_differing_among_other_changes_is_copied_and_undone() {
    let sandbox = Sandbox::new();
    let (left, right) = (
        "a\n2\n3\n4\n5\n6\n7\n8\n}\n}",
        "b\n2\n3\n4\n5\n6\n7\n8\n}\n}\n",
    );
    let screen = open_pair(&sandbox, left, right, 100, 30);
    let target = sandbox.path("right/file.txt");
    screen.wait_for("hunk 1 of 2");
    screen.wait_for("no newline at end of file");

    screen.press("j");
    screen.wait_for("hunk 2 of 2");
    screen.press(">");
    wait_bytes(&screen, &target, b"b\n2\n3\n4\n5\n6\n7\n8\n}\n}");
    screen.wait_for("hunk 1 of 1");

    screen.press("u");
    wait_bytes(&screen, &target, right.as_bytes());
    screen.wait_for("hunk 1 of 2");
}

#[test]
fn with_no_context_a_copied_insertion_lands_where_it_was() {
    let sandbox = Sandbox::new();
    let left = "1\n2\n3\n4\n5\nINSERTED\n6\n7\n8\n9\n";
    sandbox.write("left/f", left);
    let target = sandbox.write("right/f", "1\n2\n3\n4\n5\n6\n7\n8\n9\n");
    let screen = sandbox.open_with(&["left/f", "right/f"], 100, 14);
    screen.wait_for("hunk 1 of 1");

    screen.press("{{{");
    screen.wait_for("context 0");
    screen.press(">");
    wait_bytes(&screen, &target, left.as_bytes());
}

#[test]
fn line_mode_copies_the_one_line_it_is_on() {
    let sandbox = Sandbox::new();
    sandbox.write("left/f", "a\nB\nC\nd\n");
    let target = sandbox.write("right/f", "a\nb\nd\n");
    let screen = sandbox.open_with(&["left/f", "right/f"], 100, 14);
    screen.wait_for("hunk 1 of 1");

    screen.press("aj>");
    wait_bytes(&screen, &target, b"a\nb\nC\nd\n");
    screen.wait_for("LINE 1 of 1");
    screen.press(">");
    wait_bytes(&screen, &target, b"a\nB\nC\nd\n");
    screen.wait_for(" identical");
    screen.press("uu");
    wait_bytes(&screen, &target, b"a\nb\nd\n");
}

#[test]
fn after_the_last_hunk_is_copied_the_one_before_it_is_focused() {
    let sandbox = Sandbox::new();
    let (left, right) = (numbered(40, &[]), numbered(40, &[5, 30]));
    let screen = open_pair(&sandbox, &left, &right, 100, 14);
    screen.wait_for("hunk 1 of 2");

    screen.press("j>");
    screen.wait_for("hunk 1 of 1");
    wait_focused(&screen, "line 5");
    screen.press(">");
    screen.wait_for(" identical");
    assert_eq!(
        std::fs::read_to_string(sandbox.path("right/file.txt")).unwrap(),
        left
    );
}

#[test]
fn a_hunk_is_not_copied_over_a_file_saved_since_it_was_shown() {
    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "one\n", "two\n", 100, 14);
    screen.wait_for("hunk 1 of 1");

    let target = sandbox.write("right/file.txt", "saved elsewhere\n");
    screen.press(">");
    screen.wait_for("It changed on disk");
    screen.wait_for("saved elsewhere");
    assert_eq!(std::fs::read(&target).unwrap(), b"saved elsewhere\n");
}

#[cfg(unix)]
#[test]
fn a_copied_hunk_leaves_the_file_executable() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new();
    sandbox.write("left/f", "#!/bin/sh\necho new\n");
    let target = sandbox.write("right/f", "#!/bin/sh\necho old\n");
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
    let screen = sandbox.open_with(&["left/f", "right/f"], 100, 14);
    screen.wait_for("hunk 1 of 1");

    screen.press(">");
    wait_bytes(&screen, &target, b"#!/bin/sh\necho new\n");
    let mode = std::fs::metadata(&target).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o755);
}

#[test]
fn a_copied_hunk_is_undone_from_the_folder_screen() {
    let sandbox = Sandbox::new();
    sandbox.write("left/f.txt", "new\n");
    let target = sandbox.write("right/f.txt", "old\n");
    let screen = sandbox.open(100, 14);
    screen.wait_for("f.txt");

    screen.press("\r");
    screen.wait_for("hunk 1 of 1");
    screen.press(">");
    wait_bytes(&screen, &target, b"new\n");
    screen.press("q");
    screen.wait_until("the folder screen", |screen| {
        !screen.contents().contains("context ")
    });
    screen.press("u");
    wait_bytes(&screen, &target, b"old\n");
}

#[test]
fn nothing_to_undo_is_said_when_two_files_are_compared() {
    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "one\n", "two\n", 100, 14);
    screen.wait_for("hunk 1 of 1");
    screen.press("u");
    screen.wait_for("Nothing to undo");
}

#[test]
fn the_editor_is_not_opened_on_a_file_that_is_gone() {
    let mut sandbox = Sandbox::new();
    sandbox.set("EDITOR", "false");
    let screen = open_pair(&sandbox, "one\n", "two\n", 100, 14);
    screen.wait_for("hunk 1 of 1");

    std::fs::remove_file(sandbox.path("left/file.txt")).unwrap();
    screen.press("e");
    screen.wait_for("Only exists on right");
}

#[test]
fn files_of_two_names_are_each_copied_to_their_own_path() {
    let sandbox = Sandbox::new();
    let source = sandbox.write("left/old.txt", "a\nfrom the left\n");
    let target = sandbox.write("right/new.txt", "a\nfrom the right\n");
    let screen = sandbox.open_with(&["left/old.txt", "right/new.txt"], 100, 12);
    screen.wait_for("hunk 1 of 1");

    screen.press(">");
    wait_bytes(&screen, &target, b"a\nfrom the left\n");
    assert!(!sandbox.path("right/old.txt").exists());
    assert_eq!(std::fs::read(source).unwrap(), b"a\nfrom the left\n");
}

#[cfg(unix)]
#[test]
fn a_hunk_that_cannot_be_written_is_said_and_the_file_is_kept() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "one\n", "two\n", 100, 12);
    screen.wait_for("hunk 1 of 1");
    let folder = sandbox.path("right");
    let mode = |mode| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode));

    mode(0o555).unwrap();
    screen.press(">");
    screen.wait_for("Not saved");
    mode(0o755).unwrap();
    assert_eq!(std::fs::read(folder.join("file.txt")).unwrap(), b"two\n");
}

#[test]
fn an_empty_file_shows_the_other_one_as_added_lines_only() {
    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "", "first\nsecond\n", 100, 12);
    screen.wait_for("hunk 1 of 1");
    screen.wait_for("second");
    screen.press("aj");
    screen.wait_for("LINE 2 of 2");
    let text = screen.text();
    assert!(text.contains("2│ second"));
    let numbered = |line: &str| line.chars().take(50).any(|c| c.is_ascii_digit());
    assert!(!text.lines().skip(1).take(4).any(numbered), "{text}");
}

#[test]
fn diff_of_two_large_rewritten_files_ends() {
    let sandbox = Sandbox::new();
    let lines = |prefix: &str| {
        (0..60_000)
            .map(|number| format!("{prefix}{number}\n"))
            .collect::<String>()
    };
    sandbox.write("old", lines("old"));
    sandbox.write("new", lines("new"));
    let output = sandbox.run(&["diff", "old", "new"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("new59999"));
}

fn read(sandbox: &Sandbox, path: &str) -> String {
    std::fs::read_to_string(sandbox.path(path)).unwrap()
}

#[test]
fn nothing_is_copied_from_a_file_saved_since_it_was_shown() {
    let shown = "1\nTWO\n3\n";
    let other = "1\n2\n3\n";
    for (keys, left, right) in [
        (">", shown, other),
        ("<", other, shown),
        ("a>", shown, other),
        ("a<", other, shown),
    ] {
        let sandbox = Sandbox::new();
        let screen = open_pair(&sandbox, left, right, 100, 14);
        screen.wait_for("hunk 1 of 1");
        let (source, target, kept) = match keys.ends_with('>') {
            true => ("left/file.txt", "right/file.txt", right),
            false => ("right/file.txt", "left/file.txt", left),
        };

        sandbox.write(source, "1\nSAVED-IN-SOURCE\n3\n");
        screen.press(keys);
        screen.wait_for("It changed on disk");
        screen.wait_for("SAVED-IN-SOURCE");
        assert_eq!(read(&sandbox, target), kept, "{keys}");
    }
}

#[test]
fn undo_and_redo_name_the_file_they_put_back() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "new\n");
    sandbox.write("right/a.txt", "old\n");
    sandbox.write("left/b.txt", "one\n");
    sandbox.write("right/b.txt", "two\n");
    let screen = sandbox.open(100, 14);
    screen.wait_for("b.txt");

    screen.press("\r");
    screen.wait_for("hunk 1 of 1");
    screen.press(">");
    screen.wait_for(" identical");
    screen.press("qj\r");
    screen.wait_for("two");
    screen.press("u");
    screen.wait_for("Undone: ");
    screen.wait_for("a.txt");
    assert_eq!(read(&sandbox, "right/a.txt"), "old\n");

    screen.press("q");
    screen.wait_until("the folder screen", |screen| {
        !screen.contents().contains("hunk")
    });
    screen.press("U");
    screen.wait_for("Redone: ");
    screen.wait_until("the file named", |screen| {
        screen
            .contents()
            .lines()
            .any(|line| line.contains("Redone: ") && line.contains("a.txt"))
    });
    assert_eq!(read(&sandbox, "right/a.txt"), "new\n");
}

#[test]
fn line_mode_copies_past_a_line_that_differs_only_by_its_final_newline() {
    for (keys, left, right) in [
        ("a>", "x\nsame", "x\nsame\nmore\n"),
        ("a<", "x\nsame\nmore\n", "x\nsame"),
    ] {
        let sandbox = Sandbox::new();
        let screen = open_pair(&sandbox, left, right, 100, 14);
        screen.wait_for("hunk 1 of 1");
        screen.press(keys);
        let target = match keys.ends_with('>') {
            true => "right/file.txt",
            false => "left/file.txt",
        };
        wait_bytes(&screen, &sandbox.path(target), b"x\nsame\n");
        screen.wait_until("the extra line gone", |screen| {
            !screen.contents().contains("more")
        });
        screen.press(&keys[1..]);
        wait_bytes(&screen, &sandbox.path(target), b"x\nsame");
        screen.wait_for(" identical");
    }
}

#[test]
fn a_copied_line_takes_the_line_ending_of_the_file_it_goes_into() {
    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "rep2\na", "a\r\na\r\nx y\r\nrep0", 100, 16);
    screen.wait_for("hunk 1 of 2");
    screen.press("a");
    screen.wait_for("LINE 1 of");
    let target = sandbox.path("right/file.txt");

    screen.press(">");
    wait_bytes(&screen, &target, b"rep2\na\r\na\r\nx y\r\nrep0");
    screen.wait_for("LINE 1 of 3");
    screen.press(">");
    wait_bytes(&screen, &target, b"rep2\na\r\nx y\r\nrep0");
}

#[test]
fn the_scan_duration_stays_on_the_folder_screen() {
    let sandbox = Sandbox::new();
    sandbox.write("left/f.txt", "new\n");
    sandbox.write("right/f.txt", "old\n");
    let screen = sandbox.open(100, 14);
    screen.wait_for("Scanned in");

    screen.press("\r");
    screen.wait_for("hunk 1 of 1");
    let text = screen.text();
    assert!(
        text.contains("context 3") && !text.contains("Scanned in"),
        "{text}"
    );
}

fn footer_line(screen: &Screen, holding: &str, then: &str) {
    screen.wait_until(&format!("{holding:?} with {then:?}"), |screen| {
        screen
            .contents()
            .lines()
            .any(|line| line.contains(holding) && line.contains(then))
    });
}

#[test]
fn a_message_too_long_for_its_row_keeps_the_name_of_the_file() {
    for columns in [80, 40] {
        let sandbox = Sandbox::new();
        let folder = "a-folder-with-a-long-name/and-one-more-below-it/and-a-last-one";
        let source = sandbox.write(&format!("left/{folder}/name.txt"), "new\n");
        let target = sandbox.write(&format!("right/{folder}/name.txt"), "old\n");
        let paths = ["left", "right"].map(|side| format!("{side}/{folder}/name.txt"));
        let screen = sandbox.open_with(&[&paths[0], &paths[1]], columns, 14);
        screen.wait_for("hunk 1 of 1");

        std::fs::write(&source, "saved\n").unwrap();
        screen.press(">");
        let name = format!("{}name.txt", std::path::MAIN_SEPARATOR);
        footer_line(&screen, "Not sav", &name);

        screen.wait_for("1│ saved");
        screen.press(">");
        wait_bytes(&screen, &target, b"saved\n");
        screen.wait_for(" identical");
        std::fs::write(&target, "saved again\n").unwrap();
        screen.press("u");
        footer_line(&screen, "Not und", &name);
    }
}

#[test]
fn a_narrow_footer_keeps_the_number_of_the_hunk() {
    let sandbox = Sandbox::new();
    let (left, right) = (numbered(60, &[]), numbered(60, &[10, 30, 50]));
    let screen = open_pair(&sandbox, &left, &right, 30, 14);

    footer_line(&screen, " 1/3", "context 3");
    screen.press("j");
    footer_line(&screen, " 2/3", "context 3");
    screen.press("a");
    footer_line(&screen, " 2/3", "context 3");
}

#[test]
fn a_file_pair_stops_loading_without_a_key_being_pressed() {
    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "one\n", "two\n", 100, 12);
    screen.wait_for("hunk 1 of 1");
}

fn row(screen: &vt100::Screen, number: usize) -> String {
    let columns = screen.size().1.get();
    screen.rows(0, columns).nth(number).unwrap_or_default()
}

fn wait_row(screen: &Screen, number: usize, text: &str) {
    screen.wait_until(&format!("row {number} to hold {text:?}"), |screen| {
        row(screen, number).contains(text)
    });
}

fn both_show(screen: &vt100::Screen, number: usize, text: &str) -> bool {
    row(screen, number).matches(text).count() == 2
}

#[test]
fn identical_files_show_their_whole_text_and_the_keys_move_the_view() {
    let sandbox = Sandbox::new();
    let text = numbered(60, &[]);
    let mut screen = open_pair(&sandbox, &text, &text, 100, 14);
    let top = |number: usize| {
        let line = format!("{number:>2}│ line {number} ");
        screen.wait_until(&format!("line {number} on top of both sides"), |screen| {
            both_show(screen, 1, &line)
        });
    };

    screen.wait_for(" identical");
    top(1);
    assert!(!screen.text().contains("unchanged"));
    assert!(screen.read(focused).is_empty());
    for (key, number) in [
        ("j", 2),
        ("\x1b[B", 3),
        ("k", 2),
        ("\x1b[A", 1),
        ("\x05", 2),
        ("\x19", 1),
    ] {
        screen.press(key);
        top(number);
    }
    screen.press("G");
    top(51);
    wait_row(&screen, 10, "60│ line 60");
    screen.press("j");
    screen.press("gg");
    top(1);

    screen.press("><  a{}yj");
    top(2);
    let shown = screen.text();
    assert!(
        shown.contains(" identical") && shown.contains("context 3"),
        "{shown}"
    );
    assert!(
        !shown.contains("LINE") && !shown.contains("Copied"),
        "{shown}"
    );
    assert_eq!(read(&sandbox, "left/file.txt"), text);
    assert_eq!(read(&sandbox, "right/file.txt"), text);
    screen.press("q");
    assert!(screen.wait_exit().success());
}

#[test]
fn two_empty_files_are_said_to_be_identical() {
    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "", "", 100, 12);
    screen.wait_for("Files are identical");
    screen.press("jkGgg>ya");
    screen.press("?");
    screen.wait_for("Keybindings");
}

#[test]
fn identical_files_open_on_their_text_from_the_folder_and_from_a_pair() {
    let sandbox = Sandbox::new();
    sandbox.write("left/same.txt", "kept as it was\n");
    sandbox.write("right/same.txt", "kept as it was\n");
    let screen = sandbox.open(100, 14);
    screen.wait_for("same.txt");
    screen.press("\r");
    screen.wait_for(" identical");
    wait_row(&screen, 1, "1│ kept as it was");

    let sandbox = Sandbox::new();
    sandbox.write("left/old.txt", "moved, not changed\n");
    sandbox.write("right/new.txt", "moved, not changed\n");
    let screen = sandbox.open(100, 14);
    screen.wait_for("new.txt");
    screen.press("m\tjm");
    screen.wait_for(" identical");
    wait_row(&screen, 1, "1│ moved, not changed");
}

#[test]
fn copying_the_last_hunk_leaves_the_text_where_it_was() {
    for keys in [">", "<"] {
        let sandbox = Sandbox::new();
        let (left, right) = (numbered(200, &[]), numbered(200, &[100, 101]));
        let screen = open_pair(&sandbox, &left, &right, 100, 20);
        screen.wait_for("hunk 1 of 1");
        let changed = if keys == ">" { "line 100" } else { "new 100" };
        screen.wait_for("new 100");
        let at = screen.read(|screen| find(screen, "100│").unwrap().0);

        screen.press(keys);
        screen.wait_for(" identical");
        wait_row(&screen, usize::from(at), &format!("100│ {changed}"));
        wait_row(&screen, 1, &format!("{}│ ", 101 - usize::from(at)));
    }
}

#[cfg(unix)]
fn with_clipboard(sandbox: &mut Sandbox, body: &str) {
    for program in ["bin/wl-copy", "bin/pbcopy"] {
        sandbox.script(program, body);
    }
    let path = std::env::var("PATH").unwrap();
    let path = format!("{}:{path}", sandbox.path("bin").display());
    sandbox.set("PATH", &path);
    sandbox.set("WAYLAND_DISPLAY", "test");
}

#[cfg(unix)]
#[test]
fn quitting_right_after_y_leaves_a_slow_clipboard_the_whole_hunk() {
    let mut sandbox = Sandbox::new();
    let clip = sandbox.path("clip");
    with_clipboard(
        &mut sandbox,
        &format!("sleep 0.5; cat > '{}'", clip.display()),
    );
    let big = format!("{}\n", "a".repeat(99)).repeat(20_000);
    let mut screen = open_pair(&sandbox, &big, "b\n", 100, 14);
    screen.wait_for("hunk 1 of 1");

    screen.press("yq");

    assert!(screen.wait_exit().success());
    assert_eq!(std::fs::read(&clip).unwrap().len(), big.len());
}

#[cfg(unix)]
#[test]
fn quitting_does_not_wait_long_for_a_clipboard_that_takes_nothing() {
    let mut sandbox = Sandbox::new();
    with_clipboard(&mut sandbox, "exec sleep 60");
    let mut screen = open_pair(&sandbox, "one\n", "two\n", 100, 14);
    screen.wait_for("hunk 1 of 1");

    screen.press("yq");

    assert!(screen.wait_exit().success());
}

#[cfg(unix)]
#[test]
fn a_copy_that_fails_while_quitting_is_said_once_the_app_has_closed() {
    let mut sandbox = Sandbox::new();
    with_clipboard(&mut sandbox, "sleep 0.3; exit 1");
    let mut screen = open_pair(&sandbox, "one\n", "two\n", 100, 14);
    screen.wait_for("hunk 1 of 1");

    screen.press("yq");

    assert!(screen.wait_exit().success());
    screen.wait_for("Failed to run: ");
}

#[test]
fn half_width_letters_with_accents_are_drawn_with_their_accents() {
    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "ｶﾞﾊﾟ|\n", "other\n", 100, 14);
    // The test's terminal gives the accent no column of its own: one of them stays empty.
    screen.wait_until("both letters, their accents and what follows", |shown| {
        find(shown, "ｶﾞ ﾊﾟ |").is_some()
    });
}

#[test]
fn a_missing_last_newline_is_said_under_the_side_that_lacks_it() {
    let sandbox = Sandbox::new();
    let screen = open_pair(&sandbox, "one\nlast", "one\nlast\n", 100, 14);
    screen.wait_for("hunk 1 of 1");

    let said = |shown: &vt100::Screen| {
        let note = row(shown, 4);
        note.matches("no newline at end of file").count() == 1
            && note.find("no newline") < note.find("┃┃")
    };
    screen.wait_until("the note under the left line", said);
    screen.press("w");
    screen.wait_for("wrap (w)");
    screen.wait_until("the note without wrapping", said);
}

// Left to guess, wl-copy offers a script or `<?php` under a type no text field pastes.
#[cfg(target_os = "linux")]
#[test]
fn y_on_wayland_offers_the_lines_as_text() {
    let mut sandbox = Sandbox::new();
    let asked = sandbox.path("asked");
    with_clipboard(
        &mut sandbox,
        &format!("echo \"$*\" > '{}'; cat >/dev/null", asked.display()),
    );
    let screen = open_pair(&sandbox, "<?php\n", "two\n", 100, 14);
    screen.wait_for("hunk 1 of 1");

    screen.press("y");
    screen.wait_for("Copied 1 line");

    wait_bytes(&screen, &asked, b"--type text/plain\n");
}

#[cfg(unix)]
#[test]
fn a_terminal_closed_while_quitting_waits_for_a_copy_ends_the_app() {
    let mut sandbox = Sandbox::new();
    with_clipboard(&mut sandbox, "exec sleep 60");
    let mut screen = open_pair(&sandbox, "one\n", "two\n", 100, 14);
    screen.wait_for("hunk 1 of 1");

    screen.press("yq");
    screen.wait_until("the screen given back", |shown| !shown.alternate_screen());
    screen.hang_up();

    // 129: it ended itself as after SIGHUP, neither killed nor by a panic.
    assert_eq!(screen.wait_gone(std::time::Duration::from_secs(5)), 129);
}

#[cfg(unix)]
#[test]
fn y_copies_the_focused_lines_to_the_clipboard_as_they_are_in_the_file() {
    let mut sandbox = Sandbox::new();
    let clip = sandbox.path("clip");
    with_clipboard(&mut sandbox, &format!("cat > '{}'", clip.display()));
    let screen = open_pair(
        &sandbox,
        "same\nold one\nold two\n",
        "same\n\tnew\x1b one \r\nnew two",
        100,
        14,
    );
    screen.wait_for("hunk 1 of 1");

    screen.press("y");
    screen.wait_for("Copied 2 lines");
    wait_bytes(&screen, &clip, b"old one\nold two\n");
    screen.press("\ty");
    wait_bytes(&screen, &clip, b"\tnew\x1b one \r\nnew two");
    screen.press("ay");
    screen.wait_for("Copied 1 line");
    wait_bytes(&screen, &clip, b"\tnew\x1b one \r\n");
    screen.press("jy");
    wait_bytes(&screen, &clip, b"new two");
}

#[cfg(unix)]
#[test]
fn a_hunk_with_nothing_on_the_focused_side_is_said_and_not_copied() {
    let mut sandbox = Sandbox::new();
    let clip = sandbox.path("clip");
    with_clipboard(&mut sandbox, &format!("cat > '{}'", clip.display()));
    let screen = open_pair(&sandbox, "same\n", "same\nadded\n", 100, 14);
    screen.wait_for("hunk 1 of 1");

    screen.press("y");
    screen.wait_for("Only exists on right");
    screen.press("\ty");
    wait_bytes(&screen, &clip, b"added\n");
}

#[cfg(unix)]
#[test]
fn the_screen_answers_while_the_clipboard_takes_a_large_hunk() {
    let mut sandbox = Sandbox::new();
    let (gate, clip) = (sandbox.path("gate"), sandbox.path("clip"));
    let body = format!(
        "while [ ! -e '{}' ]; do sleep 0.01; done; cat > '{}'",
        gate.display(),
        clip.display()
    );
    with_clipboard(&mut sandbox, &body);
    let large = numbered(100_000, &[]);
    let screen = open_pair(&sandbox, &large, "", 100, 14);
    screen.wait_for("hunk 1 of 1");

    screen.press("ya");
    screen.wait_for("LINE 1 of 100000");
    assert!(!screen.text().contains("Copied"));
    sandbox.write("gate", "");
    screen.wait_for("Copied 100000 lines");
    wait_bytes(&screen, &clip, large.as_bytes());
}

#[cfg(unix)]
#[test]
fn a_clipboard_program_that_fails_is_said() {
    let mut sandbox = Sandbox::new();
    with_clipboard(&mut sandbox, "exit 1");
    let screen = open_pair(&sandbox, "one\n", "two\n", 100, 14);
    screen.wait_for("hunk 1 of 1");
    screen.press("y");
    screen.wait_for("Failed to run: ");
    assert!(!screen.text().contains("Copied"));
}

// The two panels of a 40 column screen, each with 15 columns for the text.
fn wait_panels(screen: &Screen, at: usize, line: usize, left: &str, right: &str) {
    let expected = format!("┃{line}│ {left:<15}┃┃{line}│ {right:<15}┃");
    screen.wait_until(&format!("row {at} to be {expected:?}"), |screen| {
        row(screen, at) == expected
    });
}

#[test]
fn h_and_l_scroll_both_sides_as_far_as_the_longest_line_needs() {
    let sandbox = Sandbox::new();
    let screen = open_pair(
        &sandbox,
        "abcdefghijklmnopqrstuvwxyz0123456789\nhi\n\n",
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ\nhi\n\n",
        40,
        10,
    );
    let first = |left, right| wait_panels(&screen, 2, 1, left, right);

    first("abcdefghijklmn›", "ABCDEFGHIJKLMN›");
    screen.press("h");
    screen.press("l");
    first("‹jklmnopqrstuv›", "‹JKLMNOPQRSTUV›");
    wait_panels(&screen, 3, 2, "‹", "‹");
    wait_panels(&screen, 4, 3, "", "");
    screen.press("\x1b[C");
    first("‹rstuvwxyz0123›", "‹RSTUVWXYZ");
    screen.press("llll");
    first("‹wxyz0123456789", "‹WXYZ");
    screen.press("h");
    first("‹opqrstuvwxyz0›", "‹OPQRSTUVWXYZ");
    screen.press("\x1b[D");
    first("‹ghijklmnopqrs›", "‹GHIJKLMNOPQRS›");
    screen.press("hh");
    first("abcdefghijklmn›", "ABCDEFGHIJKLMN›");
}

#[test]
fn wrapping_brings_back_the_first_column_and_stops_h_and_l() {
    let sandbox = Sandbox::new();
    let line = "abcdefghijklmnopqrstuvwxyz\n";
    let screen = open_pair(&sandbox, line, "short\n", 40, 10);
    let first = |left, right| wait_panels(&screen, 2, 1, left, right);

    first("abcdefghijklmn›", "short");
    screen.press("l");
    first("‹jklmnopqrstuv›", "‹");
    screen.press("w");
    first("abcdefghijklmno", "short");
    screen.press("ll");
    screen.press("w");
    first("abcdefghijklmn›", "short");
}

#[test]
fn a_move_to_shorter_lines_brings_the_view_back_to_their_text() {
    let sandbox = Sandbox::new();
    let same = "x\n".repeat(20);
    let text = |long: &str, short| format!("{long}abcdefghijklmnopqrstuvwxyz\n{same}{short}\n");
    let screen = open_pair(&sandbox, &text("1", "left"), &text("2", "right"), 40, 10);
    screen.wait_for("hunk 1 of 2");

    screen.press("lll");
    let scrolled = "┃ 1│ ‹nopqrstuvwxyz┃".repeat(2);
    screen.wait_until("the long line scrolled", |shown| row(shown, 2) == scrolled);
    screen.press("j");
    screen.wait_for("hunk 2 of 2");
    screen.wait_until("the short lines", |shown| {
        row(shown, 6).contains("22│ left ") && row(shown, 6).contains("22│ right ")
    });
}

#[test]
fn what_is_cut_at_the_left_edge_stays_aligned() {
    let sandbox = Sandbox::new();
    let text = "\tabcdefghijklmnopqrstuvwxyz\n\
                日本語日本語日本語日本語日本語\n\
                abcdef\x1bghijklmnopqrstuvwxyz\n";
    let screen = open_pair(&sandbox, text, text, 40, 10);
    screen.wait_for(" identical");

    screen.press("l");
    for (number, shown) in [
        (1, "‹bcdefghijklmn›"),
        (2, "‹ 語日本語日本›"),
        (3, "‹   ghijklmnop›"),
    ] {
        let panel = format!("┃{number}│ {shown}┃");
        wait_row(&screen, number, &panel.repeat(2));
    }
}

#[cfg(unix)]
#[test]
fn e_takes_visual_with_its_arguments_when_editor_is_blank() {
    let mut sandbox = Sandbox::new();
    let log = sandbox.path("log");
    let editor = sandbox.script("editor", &format!("echo \"$@\" > '{}'", log.display()));
    sandbox.set("EDITOR", " ");
    sandbox.set("VISUAL", &format!("{} --wait", editor.display()));
    let screen = open_pair(&sandbox, "one\n", "two\n", 100, 12);
    screen.wait_for("hunk 1 of 1");

    screen.press("e");
    screen.wait_on("the editor given its argument and the file", || {
        std::fs::read_to_string(&log)
            .is_ok_and(|said| said.starts_with("--wait ") && said.ends_with("left/file.txt\n"))
    });
}
