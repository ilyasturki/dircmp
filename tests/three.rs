use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use dircmp::engine::{
    Matcher, Request, ScanOptions, Task, exchange, read_third, refresh_paths, run,
};
use dircmp::model::{CompareOptions, Comparison, Margin, Root, Stale, Status};
use dircmp::side::Sides;

use crate::support::{Sandbox, Screen, find};

const NAMES: [&str; 3] = ["laptop", "desktop", "server"];

fn write(sandbox: &Sandbox, name: &str, contents: [Option<&str>; 3]) {
    for (folder, contents) in NAMES.into_iter().zip(contents) {
        if let Some(contents) = contents {
            sandbox.write(&format!("{folder}/{name}"), contents);
        }
    }
}

fn drifted() -> Sandbox {
    let sandbox = Sandbox::new();
    let (one, two, six) = (Some("1\n"), Some("2\n"), Some("three\n"));
    write(&sandbox, "all-same", [one, one, one]);
    write(&sandbox, "conf/deep", [one, two, six]);
    write(&sandbox, "like-left", [one, two, one]);
    write(&sandbox, "like-right", [one, two, two]);
    write(&sandbox, "lone-left", [one, None, None]);
    write(&sandbox, "not-there", [one, two, None]);
    write(&sandbox, "quiet", [one, one, six]);
    write(&sandbox, "spare", [None, None, one]);
    sandbox
}

fn open(sandbox: &Sandbox, columns: u16) -> Screen {
    let screen = sandbox.open_with(&NAMES, columns, 24);
    screen.wait_for("[7 diffs]");
    screen
}

fn row(screen: &vt100::Screen, name: &str) -> String {
    let Some((row, _)) = find(screen, name) else {
        return String::new();
    };
    let columns = screen.size().1.into();
    screen.rows(0, columns).nth(row.into()).unwrap()
}

// The word in the margin on the row that shows `name`.
fn said(screen: &vt100::Screen, name: &str) -> String {
    let row = row(screen, name);
    let margin = row.trim_end_matches('┃').rsplit('┃').next();
    margin.unwrap_or_default().trim().to_owned()
}

fn wait_said(screen: &Screen, name: &str, word: &str) {
    screen.wait_until(&format!("{word:?} beside {name}"), |screen| {
        find(screen, name).is_some() && said(screen, name) == word
    });
}

fn wait_file(screen: &Screen, path: &std::path::Path, contents: &str) {
    screen.wait_until(&format!("{contents:?} in {}", path.display()), |_| {
        std::fs::read(path).is_ok_and(|found| found == contents.as_bytes())
    });
}

#[test]
fn the_margin_says_where_the_third_folder_stands() {
    let sandbox = drifted();
    for columns in [120, 80] {
        let screen = open(&sandbox, columns);
        for (name, word) in [
            ("all-same", ""),
            ("conf/", "differs"),
            ("like-left", "= left"),
            ("like-right", "= right"),
            ("lone-left", "missing"),
            ("not-there", "missing"),
            ("quiet", "differs"),
            ("(spare)", "only here"),
        ] {
            wait_said(&screen, name, word);
        }
        screen.wait_for("┏ server ━");
        screen.press("\r");
        wait_said(&screen, "deep", "differs");
    }
}

#[test]
fn o_swaps_the_margin_with_the_right_panel_where_the_cursor_is() {
    let sandbox = drifted();
    let screen = open(&sandbox, 120);
    let is_cursor_on = |screen: &vt100::Screen, name: &str| {
        find(screen, name).is_some_and(|(row, column)| screen.cell(row, column).unwrap().inverse())
    };
    screen.press("\rjjj");
    screen.wait_until("the cursor", |screen| is_cursor_on(screen, "like-left"));
    screen.press("o");
    screen.wait_for("┏ desktop ━");
    wait_said(&screen, "deep", "differs");
    wait_said(&screen, "like-left", "differs");
    wait_said(&screen, "like-right", "= right");
    wait_said(&screen, "quiet", "= left");
    wait_said(&screen, "spare", "missing");
    assert!(screen.read(|screen| is_cursor_on(screen, "like-left")));
    screen.press("o");
    screen.wait_for("┏ server ━");
    wait_said(&screen, "like-left", "= left");
}

#[test]
fn the_left_file_is_sent_to_both_others_and_taken_back() {
    let sandbox = Sandbox::new();
    write(
        &sandbox,
        "conf",
        [Some("1\n"), Some("two\n"), Some("three\n")],
    );
    let [desktop, server] = ["desktop", "server"].map(|name| sandbox.path(name).join("conf"));
    let screen = sandbox.open_with(&NAMES, 120, 14);
    wait_said(&screen, "conf", "differs");
    screen.press(" o ");
    wait_file(&screen, &desktop, "1\n");
    wait_file(&screen, &server, "1\n");
    screen.wait_for("[0 diffs]");
    screen.press("u");
    screen.wait_for("Undone in server: conf");
    wait_file(&screen, &server, "three\n");
    wait_file(&screen, &desktop, "1\n");
    screen.press("u");
    screen.wait_for("Undone in desktop: conf");
    wait_file(&screen, &desktop, "two\n");
    wait_said(&screen, "conf", "differs");
}

#[test]
fn nothing_acts_on_what_only_the_margin_has() {
    let sandbox = Sandbox::new();
    write(
        &sandbox,
        "quiet",
        [Some("1\n"), Some("1\n"), Some("three\n")],
    );
    write(&sandbox, "spare", [None, None, Some("1\n")]);
    let screen = sandbox.open_with(&NAMES, 120, 14);
    screen.wait_for("[2 diffs]");
    screen.press(" ");
    screen.wait_for("Only server differs here: press o to show it on the right");
    for key in ["d", " ", "<", "\r"] {
        screen.press("k");
        screen.wait_until("the cursor on quiet", |screen| {
            let (row, column) = find(screen, "quiet").unwrap();
            screen.cell(row, column).unwrap().inverse()
        });
        screen.press(" ");
        screen.wait_for("Only server differs here");
        screen.press(&format!("j{key}"));
        screen.wait_for("Only in server: press o to show it on the right");
    }
    assert!(!sandbox.path("laptop/spare").exists());
    assert!(!sandbox.path("desktop/spare").exists());
    assert!(sandbox.path("server/spare").exists());
}

#[test]
fn the_filter_and_the_jump_keep_what_only_the_third_changes() {
    let sandbox = Sandbox::new();
    write(&sandbox, "all-same", [Some("1\n"); 3]);
    write(
        &sandbox,
        "quiet",
        [Some("1\n"), Some("1\n"), Some("three\n")],
    );
    let screen = sandbox.open_with(&NAMES, 120, 14);
    screen.wait_for("[1 diff");
    screen.press("]c");
    screen.wait_until("the cursor on quiet", |screen| {
        let (row, column) = find(screen, "quiet").unwrap();
        screen.cell(row, column).unwrap().inverse()
    });
    screen.press("fj\r");
    screen.wait_until("the filter", |screen| find(screen, "all-same").is_none());
    wait_said(&screen, "quiet", "differs");
}

const LEFT: &str = "1\nless\n3\n4\n5\n6\n7\n8\n";
const RIGHT: &str = "1\nbat\n3\n4\n5\n6\n7\n8\n";
const THIRD: &str = "1\nless\n3\nfour\n5\n6\nextra\n7\n";

fn hunks(screen: &vt100::Screen) -> Vec<String> {
    let rows = screen.rows(0, screen.size().1.into());
    rows.filter_map(|row| {
        let word = row.trim_end().strip_suffix('┃')?.rsplit('┃').next()?.trim();
        (!word.is_empty()).then(|| word.to_owned())
    })
    .collect()
}

#[test]
fn each_hunk_of_a_file_says_where_the_third_stands() {
    let sandbox = Sandbox::new();
    write(&sandbox, "conf", [Some(LEFT), Some(RIGHT), Some(THIRD)]);
    let third = sandbox.path("server/conf");
    let screen = sandbox.open_with(&NAMES, 120, 20);
    wait_said(&screen, "conf", "differs");
    screen.press("\r");
    screen.wait_for("hunk 1 of 4");
    screen.wait_until("the words", |screen| {
        hunks(screen) == ["= left", "differs", "only here", "missing"]
    });
    screen.press("j ");
    screen.wait_for("Only server differs here: press o to show it on the right");
    screen.press("o");
    screen.wait_for("┏ desktop ━");
    screen.wait_until("the words after the swap", |screen| {
        hunks(screen) == ["differs", "= left", "= left", "= left"]
    });
    screen.press(" ");
    wait_file(&screen, &third, &THIRD.replace("four", "4"));
    screen.wait_for("of 3");
    screen.press("ou");
    screen.wait_for("Undone in server: conf");
    wait_file(&screen, &third, THIRD);
    screen.wait_for("of 4");
    screen.press("q");
    wait_said(&screen, "conf", "differs");
    screen.wait_for("┏ server ━");
}

#[test]
fn a_hunk_is_sent_to_both_other_files_however_fast_it_is_typed() {
    let sandbox = Sandbox::new();
    write(
        &sandbox,
        "conf",
        [Some("1\n"), Some("two\n"), Some("three\n")],
    );
    let paths = NAMES.map(|name| format!("{name}/conf"));
    let screen = sandbox.open_with(&paths.each_ref().map(String::as_str), 100, 14);
    screen.wait_until("the word", |screen| hunks(screen) == ["differs"]);
    screen.press(" o ");
    wait_file(&screen, &sandbox.path("desktop/conf"), "1\n");
    wait_file(&screen, &sandbox.path("server/conf"), "1\n");
    screen.wait_for("identical");
}

#[test]
fn a_third_file_without_text_says_how_it_stands_as_a_whole() {
    let sandbox = Sandbox::new();
    sandbox.write("a", "1\n");
    sandbox.write("b", "2\n");
    sandbox.write("c", b"\0\x01");
    sandbox.write("d", b"\0\x02");
    let screen = sandbox.open_with(&["a", "b", "c"], 100, 14);
    screen.wait_until("the word", |screen| hunks(screen) == ["differs"]);
    let screen = sandbox.open_with(&["c", "d", "d"], 100, 14);
    screen.wait_until("the word", |screen| hunks(screen) == ["= right"]);
    let screen = sandbox.open_with(&["a", "b", "b"], 100, 14);
    screen.wait_until("the word", |screen| hunks(screen) == ["= right"]);
    std::fs::remove_file(sandbox.path("b")).unwrap();
    screen.press("r");
    screen.wait_until("the word", |screen| hunks(screen) == ["missing"]);
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_not_said_to_differ_from_the_third() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new();
    sandbox.write("a", "1\n");
    sandbox.write("b", "2\n");
    sandbox.write("c", "1\n");
    let locked = std::fs::Permissions::from_mode(0o000);
    std::fs::set_permissions(sandbox.path("a"), locked).unwrap();
    let screen = sandbox.open_with(&["a", "b", "c"], 100, 14);
    screen.wait_until("the reason in the margin", |screen| {
        hunks(screen).join(" ").contains("denied")
    });
    let screen = sandbox.open_with(&["a", "c", "c"], 100, 14);
    screen.wait_until("the side it can tell", |screen| {
        hunks(screen) == ["= right"]
    });
}

#[test]
fn a_third_folder_that_disappears_leaves_the_two_others_at_work() {
    let sandbox = Sandbox::new();
    write(
        &sandbox,
        "conf",
        [Some("1\n"), Some("two\n"), Some("three\n")],
    );
    let screen = sandbox.open_with(&NAMES, 120, 14);
    wait_said(&screen, "conf", "differs");
    std::fs::rename(sandbox.path("server"), sandbox.path("away")).unwrap();
    screen.press("r");
    screen.wait_until("the reason in the margin", |screen| hunks(screen).len() > 2);
    screen.press("o");
    screen.wait_for("(r to read it again)");
    screen.press(" ");
    wait_file(&screen, &sandbox.path("desktop/conf"), "1\n");
    std::fs::rename(sandbox.path("away"), sandbox.path("server")).unwrap();
    screen.press("r");
    wait_said(&screen, "conf", "differs");
}

#[test]
fn with_two_folders_o_says_that_there_is_no_other() {
    let sandbox = drifted();
    let screen = sandbox.open_with(&["laptop", "desktop"], 120, 24);
    screen.wait_for("like-left");
    screen.wait_for("space: push");
    assert!(!screen.text().contains("other folder"));
    screen.press("o");
    screen.wait_for("There is no other folder: dircmp takes a third one");
    screen.press("jjj\r");
    screen.wait_for("hunk 1 of 1");
    assert!(!screen.text().contains("other file"));
    screen.press("o");
    screen.wait_for("There is no other file: dircmp takes a third one");
}

#[test]
fn with_three_folders_swapping_and_pairing_say_that_they_take_two() {
    let sandbox = drifted();
    let screen = open(&sandbox, 120);
    for keys in ["zs", "m"] {
        screen.press(keys);
        screen.wait_for("Not with three folders: open two to do this");
        screen.press("o");
        screen.wait_for("┏ desktop ━");
        screen.press("r");
        screen.wait_for("Scanned in");
        screen.press("o");
        screen.wait_for("┏ server ━");
        wait_said(&screen, "like-left", "= left");
    }
}

#[test]
fn comparing_dates_holds_for_the_third_folder_too() {
    let sandbox = Sandbox::new();
    write(&sandbox, "conf", [Some("1\n"); 3]);
    for (name, seconds) in [("laptop", 0), ("desktop", 0), ("server", 9000)] {
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + seconds);
        let file = std::fs::File::options()
            .write(true)
            .open(sandbox.path(name).join("conf"));
        file.unwrap().set_modified(time).unwrap();
    }
    let screen = sandbox.open_with(&NAMES, 120, 14);
    screen.wait_for("[0 diffs]");
    screen.press("zd");
    screen.wait_for("[1 diff]");
    wait_said(&screen, "conf", "differs");
    screen.press("zd");
    screen.wait_for("[0 diffs]");
}

#[test]
fn a_swap_reads_what_the_third_folder_had_not_taken_in_yet() {
    let sandbox = Sandbox::new();
    write(&sandbox, "conf", [Some("1\n"); 3]);
    let root = |name: &str| {
        Arc::new(Root {
            path: sandbox.path(name),
            ..Root::default()
        })
    };
    let request = |right: &str| Request {
        roots: Sides::new(root("laptop"), root(right)),
        scan: ScanOptions {
            ignore: Arc::new(Matcher::none()),
            follow_links: false,
        },
        pairs: Vec::new(),
        compare: CompareOptions {
            dates: false,
            contents: true,
        },
    };
    let (task, none) = (Task::default(), BTreeSet::new());
    let pair = request("desktop");
    let shown = run(&pair, &task).unwrap();
    let beside = read_third(&shown, &root("server"), &pair, &task).unwrap();
    let shown = Margin::around(Arc::new(shown), beside, Stale::NONE);
    sandbox.write("laptop/conf", "22\n");
    let changed = BTreeSet::from([PathBuf::from("conf")]);
    let shown = refresh_paths(&shown, &pair, &changed, &task).unwrap();

    let margin = shown.margin().unwrap();
    let swapped = exchange(margin, &request("server"), &none, &task).unwrap();

    let conf = swapped.children(Comparison::ROOT)[0];
    assert_eq!(swapped.status(conf), Status::Modified);
}

#[test]
fn a_third_folder_facing_a_file_is_one_difference() {
    let sandbox = Sandbox::new();
    write(&sandbox, "conf", [Some("1\n"), Some("two\n"), None]);
    for name in ["a", "b", "c"] {
        sandbox.write(&format!("server/conf/{name}"), "1\n");
    }
    let screen = sandbox.open_with(&NAMES, 120, 14);
    wait_said(&screen, "conf", "differs");
    screen.wait_for("[1 diff]");
}

#[test]
fn folders_of_one_name_are_told_apart_by_as_much_of_their_path_as_it_takes() {
    let sandbox = Sandbox::new();
    let folders = NAMES.map(|name| format!("{name}/.config/app"));
    for folder in &folders {
        sandbox.write(&format!("{folder}/conf"), "1\n");
    }
    let screen = sandbox.open_with(&folders.each_ref().map(String::as_str), 120, 14);
    let told_apart = ["┏ server", ".config"].join(std::path::MAIN_SEPARATOR_STR);
    screen.wait_for(&told_apart);
}

#[test]
fn check_and_diff_say_that_they_take_two() {
    let sandbox = drifted();
    for command in ["check", "diff"] {
        let answer = sandbox.answer(&[&[command], &NAMES[..]].concat());
        answer.assert(
            1,
            "",
            &format!(
                "dircmp {command} compares two folders or files, not three.\n\
                 To compare three on screen: dircmp <left> <right> <third>"
            ),
        );
    }
}

#[test]
fn a_file_opens_at_its_first_difference_even_one_only_the_third_has() {
    let sandbox = Sandbox::new();
    let left: String = (1..=30).map(|line| format!("line {line}\n")).collect();
    let right = left.replace("line 28\n", "right's own\n");
    let third = left.replace("line 2\n", "third's own\n");
    write(&sandbox, "conf", [Some(&left), Some(&right), Some(&third)]);
    let screen = sandbox.open_with(&NAMES, 80, 14);
    wait_said(&screen, "conf", "differs");

    screen.press("\r");

    screen.wait_for("hunk 1 of 2");
    screen.wait_for("line 2");
}

#[test]
fn a_line_only_the_third_changes_is_not_called_just_identical_and_pairing_is_not_hinted() {
    let sandbox = drifted();
    let screen = open(&sandbox, 200);
    wait_said(&screen, "quiet", "differs");
    screen.wait_for("o: other folder");
    assert!(!screen.text().contains("m: pair"), "{}", screen.text());

    let narrow = open(&sandbox, 80);
    wait_said(&narrow, "quiet", "differs");
    narrow.press("Gk");

    narrow.wait_for("panels identical · 2 B");
}

#[test]
fn the_comparison_window_counts_the_two_folders_shown() {
    let sandbox = drifted();
    let screen = open(&sandbox, 120);
    screen.press("\x07");
    screen.wait_for("1 only left  4 differ  2 same  0 only right");
    screen.wait_for("▸ ./                           1      3");
    screen.press("\x1b");
    screen.wait_until("the window closed", |screen| {
        find(screen, "only left").is_none()
    });
    screen.press("o\x07");
    screen.wait_for("2 only left  3 differ  2 same  1 only right");
}
