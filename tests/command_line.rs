use std::time::{Duration, Instant};

use serde_json::{Value, json};

#[cfg(unix)]
use crate::support::BINARY;
use crate::support::Sandbox;
#[cfg(target_os = "linux")]
use crate::support::{Answer, finish};

const USAGE: &str = "Usage: dircmp <left-dir> <right-dir> [third-dir]
       dircmp diff|check <left-dir> <right-dir>
Run 'dircmp --help' for more information.";

fn differing() -> Sandbox {
    let sandbox = Sandbox::new();
    sandbox.write("left/same.txt", "same\n");
    sandbox.write("right/same.txt", "same\n");
    sandbox.write("left/p/changed.txt", "1\n2\n");
    sandbox.write("right/p/changed.txt", "1\n3\n4\n");
    sandbox.write("left/p/left.txt", "left");
    sandbox.write("right/right.txt", "right");
    sandbox
}

fn entries(sandbox: &Sandbox, options: &[&str]) -> Value {
    let answer =
        sandbox.answer(&[&["diff", "--format", "json", "left", "right"], options].concat());
    assert_eq!((answer.code, answer.errors.as_str()), (Some(0), ""));
    serde_json::from_str(&answer.out).unwrap()
}

fn native(path: &str) -> String {
    path.replace('/', std::path::MAIN_SEPARATOR_STR)
}

#[test]
fn check_answers_with_its_exit_code() {
    let sandbox = differing();
    let summary = "1 modified, 1 only in left, 1 only in right";
    sandbox
        .answer(&["check", "left", "right"])
        .assert(1, "", "");
    sandbox
        .answer(&["check", "--stat", "left", "right"])
        .assert(1, summary, "");
    sandbox.answer(&["check", "left", "left"]).assert(0, "", "");
    sandbox
        .answer(&["check", "--stat", "left", "left"])
        .assert(0, "Identical", "");
    sandbox
        .answer(&["diff", "--stat", "left", "right"])
        .assert(0, summary, "");
}

#[test]
fn diff_draws_a_tree_a_list_or_json() {
    let sandbox = differing();
    let (left, right) = (sandbox.path("left"), sandbox.path("right"));
    let tree = format!(
        "{}  ↔  {}\n\n  M p/\n  M   changed.txt  (4 B → 6 B, +2 -1)\n  -   left.txt  (4 B)\n  \
         + right.txt  (5 B)\n\n1 modified, 1 only in left, 1 only in right",
        left.display(),
        right.display()
    );
    let [changed, only] = ["p/changed.txt", "p/left.txt"].map(native);
    sandbox
        .answer(&["diff", "left", "right"])
        .assert(0, &tree, "");
    let flat = format!("M p/\nM {changed}  +2 -1\n- {only}\n+ right.txt");
    sandbox
        .answer(&["diff", "--format=flat", "left", "right"])
        .assert(0, &flat, "");
    assert_eq!(
        entries(&sandbox, &[]),
        json!([
            {"path": changed, "status": "modified", "type": "file",
             "leftSize": 4, "rightSize": 6, "linesAdded": 2, "linesRemoved": 1},
            {"path": only, "status": "only-left", "type": "file", "leftSize": 4},
            {"path": "right.txt", "status": "only-right", "type": "file", "rightSize": 5},
        ])
    );
}

#[cfg(unix)]
#[test]
fn json_gives_the_targets_of_links() {
    let sandbox = Sandbox::new();
    sandbox.write("left/file", "x");
    std::os::unix::fs::symlink("file", sandbox.path("left/link")).unwrap();
    std::os::unix::fs::symlink("elsewhere", sandbox.path("right/link")).unwrap();
    assert_eq!(
        entries(&sandbox, &["--only=modified"]),
        json!([{"path": "link", "status": "modified", "type": "symlink",
                "leftSize": 4, "rightSize": 9,
                "leftLinkTarget": "file", "rightLinkTarget": "elsewhere"}])
    );
    let followed = entries(&sandbox, &["--follow-symlinks", "--only=left-only"]);
    assert_eq!(
        followed[1],
        json!({"path": "link", "status": "only-left", "type": "file", "leftSize": 1})
    );
}

#[test]
fn only_finds_entries_nested_in_folders_present_on_both_sides() {
    let sandbox = differing();
    let left = native("p/left.txt");
    for name in ["left-only", "only-left"] {
        let flat = ["diff", "--format=flat", "--only", name, "left", "right"];
        sandbox.answer(&flat).assert(0, &format!("- {left}"), "");
    }
    let tree = sandbox.answer(&["diff", "--only=left-only", "left", "right"]);
    assert_eq!(
        tree.lines()[2..],
        ["  M p/", "  -   left.txt  (4 B)", "", "1 only in left"]
    );
    let stat = |only| ["diff", "--stat", "--only", only, "left", "right"];
    sandbox
        .answer(&stat("left-only"))
        .assert(0, "1 only in left", "");
    sandbox
        .answer(&stat("right-only"))
        .assert(0, "1 only in right", "");
    sandbox
        .answer(&stat("modified"))
        .assert(0, "1 modified", "");
    let listed = entries(&sandbox, &["--only=right-only"]);
    assert_eq!(listed[0]["path"], "right.txt");
    assert_eq!(listed.as_array().unwrap().len(), 1);
}

#[test]
fn options_go_anywhere_and_take_an_equals_sign() {
    let sandbox = differing();
    let expected = format!("M {}  +2 -1", native("p/changed.txt"));
    for line in [
        "diff --format flat --only modified --ignore p.x left right",
        "--format=flat diff left --only=modified right",
        "diff left right --only modified --format flat --stat=false",
        "diff --stat --no-stat --format=flat --only=modified -- left right",
    ] {
        let arguments: Vec<&str> = line.split(' ').collect();
        let answer = sandbox.answer(&arguments);
        assert_eq!(answer.lines(), ["M p/", expected.as_str()], "{line}");
    }
}

#[test]
fn a_bad_command_line_is_refused_in_one_line_naming_the_culprit() {
    let sandbox = differing();
    let refused = [
        (
            "diff --format foo left right",
            "Invalid --format value: \"foo\". Must be one of: tree, flat, json",
        ),
        (
            "diff --only foo left right",
            "Invalid --only value: \"foo\". Must be one of: modified, left-only, right-only",
        ),
        (
            "diff --only= left right",
            "Invalid --only value: \"\". Must be one of: modified, left-only, right-only",
        ),
        ("diff left right --only", "Missing value for --only"),
        ("diff left right --ignore", "Missing value for --ignore"),
        (
            "diff left right --ignore --stat",
            "Missing value for --ignore",
        ),
        (
            "diff --format json --format flat left right",
            "--format can only be given once",
        ),
        (
            "check left right --folow-symlinks",
            "invalid option '--folow-symlinks'",
        ),
        (
            "check --folow-symlinks left right",
            "invalid option '--folow-symlinks'",
        ),
        ("check left right -x", "invalid option '-x'"),
        (
            "check --stat=maybe left right",
            "Invalid value for --stat: \"maybe\"",
        ),
    ];
    for (line, message) in refused {
        let arguments: Vec<&str> = line.split(' ').collect();
        let answer = sandbox.answer(&arguments);
        let found = (answer.code, answer.out.as_str(), answer.errors.trim_end());
        assert_eq!(found, (Some(1), "", message), "{line}");
    }
    sandbox.answer(&["diff", "left"]).assert(1, "", USAGE);
    sandbox
        .answer(&["left", "right", "left", "right"])
        .assert(1, "", USAGE);
}

#[test]
fn paths_that_cannot_be_compared_are_named() {
    let sandbox = differing();
    let missing = format!("Path not found: {}", sandbox.path("nowhere").display());
    sandbox
        .answer(&["diff", "nowhere", "right"])
        .assert(1, "", &missing);
    sandbox.answer(&["left", "nowhere"]).assert(1, "", &missing);
    sandbox
        .answer(&["left", "right", "nowhere"])
        .assert(1, "", &missing);
    let mixed = "Cannot compare a file with a directory";
    sandbox
        .answer(&["diff", "left/same.txt", "right"])
        .assert(1, "", mixed);
    sandbox
        .answer(&["left", "right", "left/same.txt"])
        .assert(1, "", mixed);
}

#[test]
fn help_and_version_are_printed() {
    let sandbox = Sandbox::new();
    let version = env!("CARGO_PKG_VERSION");
    sandbox.answer(&["--version"]).assert(0, version, "");
    sandbox.answer(&["-v"]).assert(0, version, "");
    sandbox
        .answer(&["check", "--stat", "--version", "left", "right"])
        .assert(0, "Identical", "");
    let help = sandbox.answer(&["--help"]);
    assert!(help.out.contains("Options for check"), "{help:?}");
    for same in [
        &["-h"][..],
        &[],
        &["diff"],
        &["check"],
        &["left", "right", "-h"],
    ] {
        assert_eq!(sandbox.answer(same), help, "{same:?}");
    }
    let diff = sandbox.answer(&["diff", "left", "right", "--help"]);
    assert!(diff.out.contains("$ dircmp diff --format flat"), "{diff:?}");
    let check = sandbox.answer(&["check", "-h"]);
    assert!(check.out.contains("Silent comparison"), "{check:?}");
    assert_eq!(sandbox.answer(&["-hv"]), sandbox.answer(&["-v"]));
    assert_eq!(sandbox.answer(&["left", "right", "-vh"]), help);
}

#[test]
fn spellings_that_1_5_2_took_still_answer() {
    let sandbox = differing();
    let help = sandbox.answer(&["--help"]);
    let diff = sandbox.answer(&["diff", "--help"]);
    for same in [&["-V"][..], &["check", "-V"], &["diff", "-V"], &["-hV"]] {
        assert_eq!(sandbox.answer(same), help, "{same:?}");
    }
    assert_eq!(sandbox.answer(&["-help"]), help);
    assert_eq!(sandbox.answer(&["diff", "-help"]), diff);
    let plain = sandbox.answer(&["diff", "left", "right"]);
    for option in ["--no-follow-symlinks", "-V"] {
        let same = sandbox.answer(&["diff", "left", "right", option]);
        assert_eq!((same.code, &same), (Some(0), &plain), "{option}");
    }
}

#[cfg(unix)]
#[test]
fn no_follow_symlinks_compares_links_as_links() {
    let sandbox = Sandbox::new();
    sandbox.write("left/target", "same\n");
    sandbox.write("right/target", "same\n");
    sandbox.write("right/a", "same\n");
    std::os::unix::fs::symlink("target", sandbox.path("left/a")).unwrap();
    let code = |options: &[&str]| {
        let line = [&["check", "left", "right"], options].concat();
        sandbox.answer(&line).code
    };
    let (follow, not) = ("--follow-symlinks", "--no-follow-symlinks");
    assert_eq!(code(&[follow]), Some(0));
    assert_eq!(code(&[not]), Some(1));
    assert_eq!(code(&[follow, not]), Some(1));
    assert_eq!(code(&[not, follow]), Some(0));
}

#[test]
fn completions_offer_every_option_of_the_help() {
    let sandbox = Sandbox::new();
    let help = sandbox.answer(&["--help"]).out;
    let options: Vec<&str> = help
        .split_whitespace()
        .filter(|word| word.starts_with("--") && word.len() > 2)
        .map(|word| word.trim_matches(|char: char| !char.is_ascii_lowercase()))
        .collect();
    assert!(options.contains(&"follow-symlinks"));
    for shell in ["bash", "zsh", "fish"] {
        let script = sandbox.answer(&["completions", shell]);
        assert_eq!(script.code, Some(0));
        for option in &options {
            assert!(script.out.contains(option), "{shell} lacks {option}");
        }
    }
    let usage = "Usage: dircmp completions <shell>\n  Shells: bash, zsh, fish";
    sandbox.answer(&["completions"]).assert(1, "", usage);
    sandbox
        .answer(&["completions", "tcsh"])
        .assert(1, "", usage);
}

#[test]
fn two_files_are_compared_byte_by_byte() {
    let sandbox = Sandbox::new();
    let pairs: [(&str, &[u8], &[u8], &str); 5] = [
        ("text", b"1\n2\n", b"1\n3\n", "- 2\n+ 3"),
        ("ending", b"a", b"a\n", "- a\n+ a"),
        ("windows", b"a\r\n", b"a\n", "- a\r\n+ a"),
        ("binary", b"a\0b\n", b"a\0c\n", "Binary files differ"),
        ("same", b"\0\xff", b"\0\xff", "Files are identical"),
    ];
    for (name, left, right, expected) in pairs {
        let sides = [
            sandbox.write(&format!("left/{name}"), left),
            sandbox.write(&format!("right/{name}"), right),
        ];
        let [left, right] = sides.each_ref().map(|path| path.to_str().unwrap());
        let diff = sandbox.answer(&["diff", left, right]);
        assert_eq!((diff.code, diff.errors.as_str()), (Some(0), ""), "{name}");
        let shown = diff.out.replace("\x1b[0m", "").replace('\r', "\\r");
        let shown: Vec<&str> = shown
            .lines()
            .map(|line| {
                line.rsplit_once('m')
                    .filter(|(start, _)| start.starts_with('\x1b'))
                    .map_or(line, |(_, rest)| rest)
            })
            .collect();
        assert_eq!(shown.join("\n"), expected.replace('\r', "\\r"), "{name}");

        let same = name == "same";
        let summary = if same { "Identical" } else { "1 modified" };
        let check = sandbox.answer(&["check", "--stat", left, right]);
        check.assert(i32::from(!same), summary, "");
    }

    sandbox.write("left/latin", b"\xe9\n");
    sandbox.write("right/latin", b"\xe8\n");
    let latin = sandbox.run(&["diff", "left/latin", "right/latin"]);
    let has = |bytes: &[u8]| latin.stdout.windows(bytes.len()).any(|part| part == bytes);
    assert!(has(b"- \xe9") && has(b"+ \xe8"), "{latin:?}");
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_named_in_one_line() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new();
    sandbox.write("right/file", "x");
    let locked = sandbox.write("left/file", "y");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let named = format!("Permission denied: {}", locked.display());
    for mode in ["diff", "check"] {
        sandbox
            .answer(&[mode, "left/file", "right/file"])
            .assert(1, "", &named);
    }
}

#[cfg(unix)]
#[test]
fn control_characters_in_names_never_reach_the_terminal() {
    let sandbox = Sandbox::new();
    sandbox.write("left/clear\x1b[2J", "x");
    sandbox.write("left/new\nline", "x");
    for format in ["flat", "tree"] {
        let answer = sandbox.answer(&["diff", "--format", format, "left", "right"]);
        assert!(!answer.out.contains("\x1b[2J"), "{answer:?}");
        assert!(answer.out.contains("clear\\u{1b}[2J"), "{answer:?}");
        assert!(answer.out.contains("new\\nline"), "{answer:?}");
    }
    let paths = entries(&sandbox, &[]);
    assert_eq!(paths[0]["path"], "clear\x1b[2J");
    assert_eq!(paths[1]["path"], "new\nline");
}

#[test]
fn a_large_rewritten_file_never_holds_diff_back() {
    let sandbox = Sandbox::new();
    let numbers = |from: u32| {
        (from..from + 60_000)
            .map(|line| format!("{line}\n"))
            .collect::<String>()
    };
    sandbox.write("left/big", numbers(1));
    sandbox.write("right/big", numbers(100_001));
    let started = Instant::now();
    let answer = sandbox.answer(&["diff", "--format=flat", "left", "right"]);
    assert!(answer.lines()[0].starts_with("M big"), "{answer:?}");
    assert!(started.elapsed() < Duration::from_secs(15));
}

#[test]
fn diff_prints_paths_with_the_separator_of_the_system() {
    let sandbox = Sandbox::new();
    sandbox.write("left/folder/inside/file.txt", "one\n");
    sandbox.write("right/folder/inside/file.txt", "two\n");
    let printed = |format| {
        let diff = sandbox.run(&["diff", "--format", format, "left", "right"]);
        String::from_utf8(diff.stdout).unwrap()
    };
    let path = ["folder", "inside", "file.txt"].join(std::path::MAIN_SEPARATOR_STR);

    let flat = printed("flat");
    assert!(flat.contains(&path), "{flat}");
    let json: serde_json::Value = serde_json::from_str(&printed("json")).unwrap();
    assert_eq!(json[0]["path"], path);
}

#[test]
fn side_by_side_faces_the_two_folders_entry_by_entry() {
    let mut sandbox = differing();
    sandbox.set("COLUMNS", "47");
    let answer = sandbox.answer(&["diff", "--side-by-side", "left", "right"]);
    assert_eq!((answer.code, answer.errors.as_str()), (Some(0), ""));
    let lines = answer.lines();
    let (left, right) = lines[0].split_once(" │ ").unwrap();
    assert!(left.trim_end().ends_with("left"), "{lines:?}");
    assert!(right.ends_with("right"), "{lines:?}");
    assert_eq!(
        lines[1..],
        [
            "",
            "  M p/                   │ p/",
            "  M   changed.txt    4 B │   changed.txt    6 B",
            "  -   left.txt       4 B │",
            "  +                      │ right.txt        5 B",
            "",
            "1 modified, 1 only in left, 1 only in right",
        ]
    );
}

#[test]
fn side_by_side_shows_the_hunks_of_two_files_in_two_columns() {
    let mut sandbox = Sandbox::new();
    sandbox.set("COLUMNS", "43");
    let common = "a\nb\nc\nd\ne\nf\ng\nh\n";
    sandbox.write("left/file", format!("old\n{common}end\n"));
    let long = "a line far too long for its column";
    sandbox.write("right/file", format!("new\n{common}end\n{long}\n"));
    let answer = sandbox.answer(&["diff", "--side-by-side", "left/file", "right/file"]);
    assert_eq!((answer.code, answer.errors.as_str()), (Some(0), ""));
    assert_eq!(
        answer.lines()[1..],
        [
            "──────────────────── │ ────────────────────",
            " 1│ old              │  1│ new",
            " 2│ a                │  2│ a",
            " 3│ b                │  3│ b",
            " 4│ c                │  4│ c",
            " 3 unchanged lines ─ │  3 unchanged lines ─",
            " 8│ g                │  8│ g",
            " 9│ h                │  9│ h",
            "10│ end              │ 10│ end",
            "  │                  │ 11│ a line far too l",
            "  │                  │   │ ong for its colu",
            "  │                  │   │ mn",
        ]
    );
}

#[test]
fn side_by_side_of_files_with_nothing_to_show_says_so_in_one_line() {
    let sandbox = differing();
    sandbox.write("left/binary", b"a\0b");
    sandbox.write("right/binary", b"a\0c");
    let files = |name: &str| {
        let [left, right] = ["left", "right"].map(|side| format!("{side}/{name}"));
        sandbox.answer(&["diff", "--side-by-side", &left, &right])
    };
    files("same.txt").assert(0, "Files are identical", "");
    files("binary").assert(0, "Binary files differ", "");
}

const CHANGED: [&str; 2] = ["left/p/changed.txt", "right/p/changed.txt"];

// The titles fill the columns, whatever the lines under them hold.
fn rule_width(printed: &str) -> usize {
    let answer = printed.lines().nth(1).unwrap_or_default();
    answer.matches(['─', '│', ' ']).count()
}

#[test]
fn side_by_side_is_as_wide_as_columns_says() {
    let mut sandbox = differing();
    sandbox.set("COLUMNS", "81");
    let answer = sandbox.answer(&["diff", "--side-by-side", CHANGED[0], CHANGED[1]]);
    assert_eq!(rule_width(&answer.lines().join("\n")), 81, "{answer:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn side_by_side_is_160_wide_where_there_is_no_terminal_at_all() {
    let sandbox = differing();
    let mut command = sandbox.command("setsid");
    let answer = finish(command.args([BINARY, "diff", "--side-by-side", CHANGED[0], CHANGED[1]]));
    let answer = Answer::from(answer);
    assert_eq!(rule_width(&answer.lines().join("\n")), 159, "{answer:?}");
}

#[cfg(unix)]
#[test]
fn side_by_side_into_a_pipe_is_as_wide_as_the_terminal() {
    let mut sandbox = differing();
    let printed = |sandbox: &Sandbox, errors: &str| {
        let script = format!(
            "\"$0\" diff --side-by-side {} {} {errors} | cat > printed; echo finished",
            CHANGED[0], CHANGED[1]
        );
        let mut screen = sandbox.start("/bin/sh".as_ref(), &["-c", &script, BINARY], 72, 24);
        screen.wait_for("finished");
        screen.wait_exit();
        rule_width(&std::fs::read_to_string(sandbox.path("printed")).unwrap())
    };
    // Colours add no rule, bar or space.
    assert_eq!(printed(&sandbox, ""), 71);
    assert_eq!(printed(&sandbox, "2>/dev/null"), 71);
    sandbox.set("COLUMNS", "many");
    assert_eq!(printed(&sandbox, ""), 71);
    sandbox.set("COLUMNS", "41");
    assert_eq!(printed(&sandbox, ""), 41);
}

#[test]
fn side_by_side_wraps_long_lines_so_their_ends_can_be_compared() {
    let mut sandbox = Sandbox::new();
    sandbox.set("COLUMNS", "43");
    sandbox.write("left/file", "the same long start, then the word ONE\n");
    sandbox.write("right/file", "the same long start, then the word TWO\n");
    let answer = sandbox.answer(&["diff", "--side-by-side", "left/file", "right/file"]);
    assert_eq!(
        answer.lines()[2..],
        [
            "1│ the same long sta │ 1│ the same long sta",
            " │ rt, then the word │  │ rt, then the word",
            " │  ONE              │  │  TWO",
        ]
    );
    // Bold red, as the file screen singles out a changed word.
    for word in ["ONE", "TWO"] {
        let marked = format!("\x1b[1m\x1b[31m{word}");
        assert!(answer.out.contains(&marked), "{answer:?}");
    }
}

#[test]
fn side_by_side_says_which_side_lacks_the_last_newline() {
    let mut sandbox = Sandbox::new();
    sandbox.set("COLUMNS", "71");
    sandbox.write("left/file", "first\nlast");
    sandbox.write("right/file", "first\nlast\n");
    let lines = |files: [&str; 2]| {
        let answer = sandbox.answer(&["diff", "--side-by-side", files[0], files[1]]);
        answer.lines()[3..].to_vec()
    };
    assert_eq!(
        lines(["left/file", "right/file"]),
        [
            "2│ last                            │ 2│ last",
            " │ no newline at end of file       │  │",
        ]
    );
    assert_eq!(
        lines(["right/file", "left/file"])[1],
        " │                                 │  │ no newline at end of file"
    );
    assert!(
        sandbox
            .answer(&["diff", "--side-by-side", "left/file", "right/file"])
            .out
            .contains("\x1b[90m no newline")
    );

    // The unended line reads like one the other file ends further up.
    sandbox.write("left/file", "}\n}");
    sandbox.write("right/file", "}\n}\n");
    assert_eq!(
        lines(["left/file", "right/file"]),
        [
            "2│ }                               │ 2│ }",
            " │ no newline at end of file       │  │",
        ]
    );
}

#[test]
fn side_by_side_shows_the_last_lines_as_different_only_when_they_are() {
    let mut sandbox = Sandbox::new();
    sandbox.set("COLUMNS", "71");
    let rows = |left: &str, right: &str| {
        sandbox.write("left/file", left);
        sandbox.write("right/file", right);
        let answer = sandbox.answer(&["diff", "--side-by-side", "left/file", "right/file"]);
        // A changed line is coloured, a matched one is not.
        let changed: Vec<bool> = answer
            .out
            .lines()
            .skip(2)
            .map(|row| row.contains("[3"))
            .collect();
        let shown = answer.lines()[2..].to_vec();
        (shown, changed)
    };

    // The files differ elsewhere too.
    let (shown, _) = rows("a\n}\n}", "b\n}\n}\n");
    assert_eq!(
        shown.last().unwrap(),
        " │ no newline at end of file       │  │"
    );

    // Both last lines lack their newline, one file ending its lines the Windows way.
    let (shown, changed) = rows("a\r\nx", "x\r\nx");
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert_eq!(changed, [true, false], "{shown:?}");
    let (shown, changed) = rows("a\r\nx\r\ny\r\nx", "b\r\nx");
    assert_eq!(
        shown.last().unwrap(),
        "4│ x                               │ 2│ x"
    );
    assert_eq!(changed.last(), Some(&false), "{shown:?}");

    // Windows endings on one side only: the missing newline is still said.
    let (shown, _) = rows("a\r\nx", "a\r\nx\r\n");
    assert_eq!(
        shown.last().unwrap(),
        " │ no newline at end of file       │  │"
    );

    // The unended line is matched with the line that ends like its own file.
    let (shown, changed) = rows("b\nx", "x\r\nx\nc\n");
    assert_eq!(changed, [true, false, true], "{shown:?}");
}

#[test]
fn side_by_side_never_cuts_two_different_names_into_one() {
    let mut sandbox = Sandbox::new();
    sandbox.set("COLUMNS", "47");
    let tail = "a-checkout-with-a-very-long-name/of-the-project";
    for side in ["one", "two"] {
        sandbox.write(&format!("{side}/{tail}/file"), side);
    }
    let [one, two] = ["one", "two"].map(|side| format!("{side}/{tail}"));
    for [left, right] in [
        [one.clone(), two.clone()],
        [format!("{one}/file"), format!("{two}/file")],
    ] {
        let answer = sandbox.answer(&["diff", "--side-by-side", &left, &right]);
        let titles = answer.lines()[0].clone();
        let (left, right) = titles.split_once(" │ ").unwrap();
        assert!(left.contains("one") && right.contains("two"), "{titles}");
        assert!(
            titles.ends_with("ject") || titles.ends_with("file"),
            "{titles}"
        );
    }
}

#[test]
fn side_by_side_is_refused_where_there_are_no_two_columns_to_print() {
    let sandbox = differing();
    for (options, other) in [
        (&["--format", "flat"][..], "--format flat"),
        (&["--format=json"], "--format json"),
        (&["--stat"], "--stat"),
    ] {
        let start = ["diff", "--side-by-side", "left", "right"];
        let refused = format!("--side-by-side cannot be used with {other}");
        sandbox
            .answer(&[&start, options].concat())
            .assert(1, "", &refused);
    }
    let tree = sandbox.answer(&["diff", "--side-by-side", "--format=tree", "left", "right"]);
    assert_eq!(tree.code, Some(0), "{tree:?}");
    sandbox
        .answer(&["check", "--side-by-side", "--stat", "left", "left"])
        .assert(0, "Identical", "");
    let help = sandbox.answer(&["diff", "--help"]);
    assert!(help.out.contains("--side-by-side"), "{help:?}");
}

#[test]
fn side_by_side_wraps_long_names_in_their_column_instead_of_cutting_them() {
    let mut sandbox = Sandbox::new();
    sandbox.set("COLUMNS", "47");
    sandbox.write("left/a-very-long-folder-name-LEFT/f", "x\n");
    sandbox.write("right/a-very-long-folder-name-RIGHT/f", "y\n");
    sandbox.write("left/a-long-file-name-that-goes-on.txt", "same\n");
    sandbox.write("right/a-long-file-name-that-goes-on.txt", "different\n");
    let answer = sandbox.answer(&["diff", "--side-by-side", "left", "right"]);
    assert_eq!((answer.code, answer.errors.as_str()), (Some(0), ""));
    assert_eq!(
        answer.lines()[2..9],
        [
            "  - a-very-long-folder-n │",
            "    ame-LEFT/            │",
            "  -   f              2 B │",
            "  +                      │ a-very-long-folder-n",
            "                         │ ame-RIGHT/",
            "  +                      │   f              2 B",
            "  M a-long-file-name 5 B │ a-long-file-nam 10 B",
        ]
    );
    assert_eq!(
        answer.lines()[9],
        "    -that-goes-on.tx     │ e-that-goes-on."
    );
}
