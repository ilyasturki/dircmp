use std::fs;
use std::time::{Duration, Instant};

use crate::support::{Answer, Sandbox};

fn check(sandbox: &Sandbox, options: &[&str]) -> Answer {
    sandbox.answer(&[&["check", "--stat", "left", "right"], options].concat())
}

fn flat(sandbox: &Sandbox, options: &[&str]) -> Vec<String> {
    let answer = sandbox.answer(&[&["diff", "--format=flat", "left", "right"], options].concat());
    assert_eq!((answer.code, answer.errors.as_str()), (Some(0), ""));
    let lines = answer.lines().into_iter();
    lines
        .map(|line| line.replace(std::path::MAIN_SEPARATOR, "/"))
        .collect()
}

#[test]
fn an_empty_folder_counts_the_same_everywhere() {
    let sandbox = Sandbox::new();
    sandbox.write("left/shared/file", "same");
    sandbox.write("right/shared/file", "same");
    fs::create_dir_all(sandbox.path("left/shared/deep/empty")).unwrap();
    fs::create_dir(sandbox.path("right/bare")).unwrap();
    sandbox.write("left/new/a/one", "1");
    sandbox.write("left/new/a/two", "2");

    let summary = "3 only in left, 1 only in right";
    check(&sandbox, &[]).assert(1, summary, "");
    let stat = sandbox.answer(&["diff", "--stat", "left", "right"]);
    stat.assert(0, summary, "");
    assert_eq!(
        flat(&sandbox, &[]),
        [
            "+ bare/",
            "- new/",
            "- new/a/",
            "- new/a/one",
            "- new/a/two",
            "M shared/",
            "- shared/deep/",
            "- shared/deep/empty/",
        ]
    );
    let json = sandbox.answer(&["diff", "--format=json", "left", "right"]);
    let paths: Vec<serde_json::Value> = serde_json::from_str(&json.out).unwrap();
    let paths: Vec<&str> = paths
        .iter()
        .map(|entry| entry["path"].as_str().unwrap())
        .collect();
    let empty =
        ["bare", "shared/deep/empty"].map(|path| path.replace('/', std::path::MAIN_SEPARATOR_STR));
    assert!(
        empty.iter().all(|path| paths.contains(&path.as_str())),
        "{paths:?}"
    );
    assert_eq!(paths.len(), 4);
}

#[test]
fn a_file_and_a_folder_of_the_same_name_are_two_entries() {
    let sandbox = Sandbox::new();
    sandbox.write("left/name", "file");
    sandbox.write("right/name/inside", "file");
    assert_eq!(flat(&sandbox, &[]), ["+ name/", "+ name/inside", "- name"]);
}

#[test]
fn names_are_listed_folders_first_ignoring_case_and_accents() {
    let sandbox = Sandbox::new();
    for name in [
        "a10", "a2", "B", "a", "_x", "Zed", ".hidden", "é", "e", "f10", "F9", "zz/in",
    ] {
        sandbox.write(&format!("left/{name}"), "x");
    }
    let expected = [
        "- zz/",
        "- zz/in",
        "- _x",
        "- .hidden",
        "- a",
        "- a10",
        "- a2",
        "- B",
        "- e",
        "- é",
        "- f10",
        "- F9",
        "- Zed",
    ];
    assert_eq!(flat(&sandbox, &[]), expected);
}

#[test]
fn a_difference_is_found_wherever_it_is_in_the_file() {
    let sandbox = Sandbox::new();
    let mut contents = vec![7; 40 << 20];
    for (name, position) in [
        ("first", 0),
        ("middle", 20_000_001),
        ("last", contents.len() - 1),
    ] {
        sandbox.write(&format!("left/{name}"), &contents);
        contents[position] = 8;
        sandbox.write(&format!("right/{name}"), &contents);
        contents[position] = 7;
    }
    sandbox.write("left/same", &contents);
    sandbox.write("right/same", &contents);
    check(&sandbox, &[]).assert(1, "3 modified", "");
}

#[test]
fn thousands_of_folders_are_compared_in_a_moment() {
    let sandbox = Sandbox::new();
    for number in 0..8000 {
        for side in ["left", "right"] {
            let folder = sandbox.path(&format!("{side}/{number}"));
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("file"), "x").unwrap();
        }
    }
    let started = Instant::now();
    check(&sandbox, &[]).assert(0, "Identical", "");
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn entries_that_come_and_go_during_the_scan_never_stop_it() {
    let sandbox = Sandbox::new();
    for number in 0..3000 {
        sandbox.write(&format!("left/stable/{number}"), "x");
        sandbox.write(&format!("right/stable/{number}"), "x");
    }
    let churned = sandbox.path("left/churned");
    let done = std::sync::atomic::AtomicBool::new(false);
    let answers = std::thread::scope(|threads| {
        threads.spawn(|| {
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                for number in 0..50 {
                    let folder = churned.join(number.to_string());
                    fs::create_dir_all(&folder).unwrap();
                    fs::write(folder.join("file"), "x").unwrap();
                }
                fs::remove_dir_all(&churned).unwrap();
            }
        });
        let answers: Vec<Answer> = (0..30).map(|_| check(&sandbox, &[])).collect();
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        answers
    });
    for answer in answers {
        assert_eq!(answer.errors, "");
        let found = answer.out.trim_end();
        assert!(
            found == "Identical" || found.ends_with(" only in left"),
            "{found}"
        );
    }
}

#[cfg(windows)]
#[test]
fn a_folder_windows_refuses_to_list_is_still_reported() {
    let sandbox = Sandbox::new();
    sandbox.write("left/shut/file", "x");
    fs::create_dir_all(sandbox.path("right/shut")).unwrap();
    let icacls = |options: [&str; 2]| {
        let mut command = std::process::Command::new("icacls");
        command.arg(sandbox.path("left/shut")).args(options);
        assert!(command.output().unwrap().status.success());
    };
    // Everyone, by its identifier: the name is translated.
    icacls(["/deny", "*S-1-1-0:(RD)"]);
    let answer = check(&sandbox, &[]);
    icacls(["/remove:d", "*S-1-1-0"]);
    assert!(
        answer.errors.contains("shut: Permission denied"),
        "{answer:?}"
    );
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::os::unix::net::UnixListener;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;

    use dircmp::engine::{Matcher, Request, ScanOptions, Task, run};
    use dircmp::model::{CompareOptions, Root};
    use dircmp::side::{Side, Sides};

    use super::*;

    struct Locked(PathBuf);

    impl Drop for Locked {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }

    fn lock(sandbox: &Sandbox, path: &str, mode: u32) -> Locked {
        let path = sandbox.path(path);
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        Locked(path)
    }

    fn link(sandbox: &Sandbox, target: &str, path: &str) {
        symlink(target, sandbox.path(path)).unwrap();
    }

    #[test]
    fn side_by_side_follows_links_when_asked() {
        let mut sandbox = Sandbox::new();
        sandbox.set("COLUMNS", "47");
        for (side, contents) in [("left", "1"), ("right", "22")] {
            sandbox.write(&format!("{side}-target"), contents);
            link(
                &sandbox,
                &format!("../{side}-target"),
                &format!("{side}/to"),
            );
        }
        let entry = |options: &[&str]| {
            let start = ["diff", "--side-by-side", "left", "right"];
            sandbox.answer(&[&start, options].concat()).lines()[2].clone()
        };
        assert!(entry(&[]).starts_with("  M to@"), "{}", entry(&[]));
        assert_eq!(
            entry(&["--follow-symlinks"]),
            "  M to               1 B │ to               2 B"
        );
    }

    fn sparse(sandbox: &Sandbox, path: &str, length: u64) {
        let file = fs::File::create(sandbox.write(path, "")).unwrap();
        file.set_len(length).unwrap();
    }

    fn request(sandbox: &Sandbox, follow_links: bool) -> Request {
        Request {
            roots: Sides::from_fn(|side| {
                Arc::new(Root {
                    path: sandbox.path(side.label()),
                    ..Root::default()
                })
            }),
            scan: ScanOptions {
                ignore: Arc::new(Matcher::none()),
                follow_links,
            },
            pairs: Vec::new(),
            compare: CompareOptions {
                dates: false,
                contents: true,
            },
        }
    }

    #[test]
    fn a_folder_renamed_while_it_is_compared_is_left_out_without_an_error() {
        let sandbox = Sandbox::new();
        // Sparse, and compared first: reading it leaves the time to rename what comes after.
        for side in ["left", "right"] {
            sparse(&sandbox, &format!("{side}/first"), 1 << 30);
            sparse(&sandbox, &format!("{side}/folder/below/later"), 40 << 20);
        }
        let request = request(&sandbox, false);
        let task = Task::default();
        let comparison = std::thread::scope(|threads| {
            let running = threads.spawn(|| run(&request, &task));
            while task.scanned() < 8 {
                std::thread::yield_now();
            }
            fs::rename(sandbox.path("left/folder"), sandbox.path("left/renamed")).unwrap();
            running.join().unwrap().unwrap()
        });
        assert_eq!(comparison.errors(), []);
        let left = comparison.tree(Side::Left);
        assert_eq!(left.find(Path::new("folder")), None);
        assert_eq!(left.size(dircmp::model::Tree::ROOT), 1 << 30);
        let counts = comparison.counts(dircmp::model::Comparison::ROOT);
        assert_eq!((counts.modified, counts.only[Side::Left]), (0, 0));
        assert_eq!(counts.only[Side::Right], 1);
    }

    #[test]
    fn a_folder_renamed_and_put_back_while_it_is_compared_is_identical() {
        let sandbox = Sandbox::new();
        // Compared in this order, level by level: reading the last leaves the time to put it back.
        for side in ["left", "right"] {
            sparse(&sandbox, &format!("{side}/first"), 1 << 30);
            sparse(&sandbox, &format!("{side}/folder/below/later"), 40 << 20);
            sparse(&sandbox, &format!("{side}/last/below/it"), 4 << 30);
        }
        let request = request(&sandbox, false);
        let task = Task::default();
        let [folder, away] = ["left/folder", "left/renamed"].map(|path| sandbox.path(path));
        let comparison = std::thread::scope(|threads| {
            let running = threads.spawn(|| run(&request, &task));
            while task.scanned() < 14 {
                std::thread::yield_now();
            }
            fs::rename(&folder, &away).unwrap();
            while task.compared() < 2 {
                std::thread::yield_now();
            }
            fs::rename(&away, &folder).unwrap();
            running.join().unwrap().unwrap()
        });
        assert_eq!(comparison.errors(), []);
        let counts = comparison.counts(dircmp::model::Comparison::ROOT);
        assert_eq!(counts.total(), 0);
    }

    #[test]
    fn a_folder_reached_through_many_links_differs_in_each() {
        let sandbox = Sandbox::new();
        let mut expected = Vec::new();
        for side in ["left", "right"] {
            sandbox.write(&format!("{side}/shared/sub/cfg"), side);
            for number in 1..=12 {
                fs::create_dir(sandbox.path(&format!("{side}/pkg{number:02}"))).unwrap();
                link(
                    &sandbox,
                    "../shared",
                    &format!("{side}/pkg{number:02}/shared"),
                );
            }
        }
        let folders = (1..=12).map(|number| format!("pkg{number:02}/shared"));
        for folder in folders.chain(["shared".to_owned()]) {
            expected.extend(
                folder
                    .strip_suffix("/shared")
                    .map(|above| format!("M {above}/")),
            );
            expected.push(format!("M {folder}/"));
            expected.push(format!("M {folder}/sub/"));
            expected.push(format!("M {folder}/sub/cfg  +1 -1"));
        }
        assert_eq!(flat(&sandbox, &["--follow-symlinks"]), expected);
    }

    #[test]
    fn the_twelfth_link_leading_elsewhere_is_followed_too() {
        let sandbox = Sandbox::new();
        sandbox.write("A/f", "a");
        sandbox.write("B/f", "b");
        for side in ["left", "right"] {
            for number in 1..=12 {
                let elsewhere = side == "right" && number == 12;
                fs::create_dir(sandbox.path(&format!("{side}/p{number:02}"))).unwrap();
                link(
                    &sandbox,
                    if elsewhere { "../../B" } else { "../../A" },
                    &format!("{side}/p{number:02}/dep"),
                );
            }
        }
        assert_eq!(
            flat(&sandbox, &["--follow-symlinks"]),
            ["M p12/", "M p12/dep/", "M p12/dep/f  +1 -1"]
        );
    }

    #[test]
    fn a_folder_ignored_by_one_path_is_seen_by_another() {
        let sandbox = Sandbox::new();
        for side in ["left", "right"] {
            sandbox.write(&format!("{side}/shared/cfg"), side);
            for name in ["a", "b"] {
                fs::create_dir(sandbox.path(&format!("{side}/{name}"))).unwrap();
                link(&sandbox, "../shared", &format!("{side}/{name}/to"));
            }
        }
        let ignored = [
            "--follow-symlinks",
            "--ignore=/a/to/cfg",
            "--ignore=/shared",
        ];
        assert_eq!(
            flat(&sandbox, &ignored),
            ["M b/", "M b/to/", "M b/to/cfg  +1 -1"]
        );
    }

    fn double_at_every_folder(sandbox: &Sandbox, depth: usize) {
        for side in ["left", "right"] {
            sandbox.write(&format!("{side}/d{depth}/file"), "x");
            for above in 0..depth {
                sandbox.write(&format!("{side}/d{above}/file"), "x");
                for name in ["a", "b"] {
                    let target = format!("../d{}", above + 1);
                    link(sandbox, &target, &format!("{side}/d{above}/{name}"));
                }
            }
        }
    }

    #[test]
    fn a_file_reached_through_many_links_is_read_once() {
        let sandbox = Sandbox::new();
        double_at_every_folder(&sandbox, 12);
        let request = request(&sandbox, true);
        let task = Task::default();
        let comparison = run(&request, &task).unwrap();
        let counts = comparison.counts(dircmp::model::Comparison::ROOT);
        assert_eq!(counts.total(), 0);
        assert_eq!(task.compared(), 13);
        let deepest = Path::new("d0/a/b/a/b/a/b/a/b/a/b/a/b/file");
        assert!(comparison.tree(Side::Left).find(deepest).is_some());
    }

    #[test]
    fn links_that_double_without_end_are_refused_by_name() {
        let sandbox = Sandbox::new();
        double_at_every_folder(&sandbox, 40);
        let folder = fs::canonicalize(sandbox.path("left")).unwrap();
        let refused = format!(
            "Links repeat more than a million entries: {}/d",
            folder.display()
        );
        for command in ["check", "diff"] {
            let answer = sandbox.answer(&[command, "--follow-symlinks", "left", "right"]);
            assert_eq!((answer.code, answer.out.as_str()), (Some(1), ""));
            assert!(answer.errors.starts_with(&refused), "{}", answer.errors);
        }
        let screen = sandbox.open_with(&["--follow-symlinks", "left", "right"], 100, 24);
        screen.wait_for("Links repeat more than a million entries");
    }

    #[test]
    fn a_followed_link_to_a_sibling_folder_equals_a_copy_of_it() {
        let sandbox = Sandbox::new();
        sandbox.write("left/real/file", "x");
        sandbox.write("right/real/file", "x");
        sandbox.write("right/copy/file", "x");
        link(&sandbox, "real", "left/copy");
        check(&sandbox, &["--follow-symlinks"]).assert(0, "Identical", "");
    }

    #[test]
    fn a_place_inside_a_folder_that_became_unreadable_leads_nowhere() {
        let sandbox = Sandbox::new();
        sandbox.write("left/folder/inside", "x");
        sandbox.write("right/folder/inside", "x");
        let compare = || {
            let request = Request {
                roots: Sides::from_fn(|side| {
                    Arc::new(Root {
                        path: sandbox.path(side.label()),
                        ..Root::default()
                    })
                }),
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
            run(&request, &Task::default()).unwrap()
        };
        let before = compare();
        let entry = before.tree(Side::Left).find(Path::new("folder/inside"));
        let place = before.place(before.node_of(Side::Left, entry.unwrap()));
        let _locked = lock(&sandbox, "right/folder", 0o000);
        assert_eq!(compare().find(&place), None);
    }

    #[test]
    fn what_cannot_be_read_is_named_and_never_identical() {
        let sandbox = Sandbox::new();
        let mut locked = Vec::new();
        for side in ["left", "right"] {
            sandbox.write(&format!("{side}/file"), format!("{side:5}"));
            sandbox.write(&format!("{side}/folder/inside"), "x");
            sandbox.write(&format!("{side}/closed/inside"), "x");
        }
        sandbox.write("left/lonely/inside", "x");
        for path in [
            "left/file",
            "right/file",
            "left/folder",
            "right/folder",
            "left/lonely",
        ] {
            locked.push(lock(&sandbox, path, 0o000));
        }
        locked.push(lock(&sandbox, "right/closed", 0o600));

        let answer = check(&sandbox, &[]);
        assert_eq!(answer.code, Some(1));
        assert_eq!(answer.out, "3 modified, 1 only in left\n");
        for path in [
            "left/file",
            "left/folder",
            "left/lonely",
            "right/closed/inside",
        ] {
            let named = format!("{}: Permission denied", sandbox.path(path).display());
            assert!(
                answer.errors.lines().any(|line| line == named),
                "{answer:?}"
            );
        }
    }

    #[test]
    fn a_folder_that_cannot_be_opened_is_refused() {
        let sandbox = Sandbox::new();
        sandbox.write("left/file", "x");
        let _locked = lock(&sandbox, "right", 0o000);
        let named = format!("{}: Permission denied", sandbox.path("right").display());
        for mode in ["check", "diff"] {
            sandbox
                .answer(&[mode, "left", "right"])
                .assert(1, "", &named);
        }
    }

    #[test]
    fn pipes_and_sockets_are_never_opened_nor_taken_for_files() {
        let sandbox = Sandbox::new();
        let make_pipe = |path: &str| {
            let made = Command::new("mkfifo").arg(sandbox.path(path)).status();
            assert!(made.unwrap().success());
        };
        make_pipe("left/both");
        make_pipe("right/both");
        make_pipe("left/pipe");
        sandbox.write("right/pipe", "");
        let _socket = UnixListener::bind(sandbox.path("left/socket")).unwrap();
        sandbox.write("right/socket", "");
        assert_eq!(
            flat(&sandbox, &[]),
            ["- pipe", "+ pipe", "- socket", "+ socket"]
        );
    }

    #[test]
    fn links_are_compared_by_their_target() {
        let sandbox = Sandbox::new();
        for side in ["left", "right"] {
            sandbox.write(&format!("{side}/target"), "x");
            sandbox.write(&format!("{side}/folder/inside"), side);
            link(&sandbox, "target", &format!("{side}/same"));
            link(&sandbox, "nowhere", &format!("{side}/same-broken"));
            link(&sandbox, "folder", &format!("{side}/same-folder"));
            link(
                &sandbox,
                &format!("nowhere-{side}"),
                &format!("{side}/broken"),
            );
        }
        link(&sandbox, "target", "left/moved");
        link(&sandbox, "folder", "right/moved");
        link(&sandbox, "target", "left/replaced");
        sandbox.write("right/replaced", "x");
        assert_eq!(
            flat(&sandbox, &[]),
            [
                "M folder/",
                "M folder/inside  +1 -1",
                "M broken@",
                "M moved@",
                "- replaced@",
                "+ replaced",
            ]
        );
    }

    #[test]
    fn a_followed_link_is_what_it_leads_to_and_a_broken_one_stays_a_link() {
        let sandbox = Sandbox::new();
        sandbox.write("a/inside", "one\n");
        sandbox.write("b/inside", "two\n");
        link(&sandbox, "../a", "left/folder");
        link(&sandbox, "../b", "right/folder");
        link(&sandbox, "../a/inside", "left/same");
        link(&sandbox, "../left/../a/inside", "right/same");
        link(&sandbox, "nowhere-a", "left/broken");
        link(&sandbox, "nowhere-b", "right/broken");
        link(&sandbox, "nowhere", "left/facing-empty");
        sandbox.write("right/facing-empty", "");
        link(&sandbox, "itself", "left/itself");
        link(&sandbox, "itself", "right/itself");
        link(&sandbox, "/dev/zero", "left/device");
        link(&sandbox, "/dev/zero", "right/device");
        assert_eq!(
            flat(&sandbox, &["--follow-symlinks"]),
            [
                "M folder/",
                "M folder/inside  +1 -1",
                "M broken@",
                "- facing-empty@",
                "+ facing-empty",
            ]
        );
    }

    #[test]
    fn a_link_to_a_folder_above_is_listed_once() {
        let sandbox = Sandbox::new();
        for side in ["left", "right"] {
            sandbox.write(&format!("{side}/file"), side);
            fs::create_dir(sandbox.path(&format!("{side}/below"))).unwrap();
            link(&sandbox, "..", &format!("{side}/below/up"));
            link(&sandbox, ".", &format!("{side}/here"));
            link(&sandbox, ".", &format!("{side}/again"));
        }
        assert_eq!(flat(&sandbox, &["--follow-symlinks"]), ["M file  +1 -1"]);
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        use crate::support::{BINARY, finish};

        use super::*;

        #[test]
        fn names_and_targets_of_any_bytes_are_told_apart() {
            let sandbox = Sandbox::new();
            let name = |side: &str, name: &[u8]| sandbox.path(side).join(OsStr::from_bytes(name));
            fs::write(name("left", b"bad\xff"), "one\n").unwrap();
            fs::write(name("right", b"bad\xff"), "two\n").unwrap();
            fs::write(name("left", b"bad\xfe"), "x").unwrap();
            for side in ["left", "right"] {
                fs::create_dir(name(side, b"dir\xff")).unwrap();
                fs::write(name(side, b"dir\xff/file"), "same").unwrap();
            }
            symlink(OsStr::from_bytes(b"to\xfe"), name("left", b"link")).unwrap();
            symlink(OsStr::from_bytes(b"to\xff"), name("right", b"link")).unwrap();
            assert_eq!(
                flat(&sandbox, &[]),
                ["- bad\u{fffd}", "M bad\u{fffd}  +1 -1", "M link@"]
            );
        }

        #[test]
        fn a_tree_deeper_than_the_longest_path_is_compared_to_its_end() {
            let sandbox = Sandbox::new();
            for side in ["left", "right"] {
                let script = "n=$(printf 'n%.0s' $(seq 250)); \
                    for i in $(seq 18); do mkdir $n && cd -P $n || exit 1; done; printf $0 > f";
                let made = Command::new("bash")
                    .args(["-c", script, &side[..1]])
                    .current_dir(sandbox.path(side))
                    .status();
                assert!(made.unwrap().success());
            }
            check(&sandbox, &[]).assert(1, "1 modified", "");
        }

        #[test]
        fn a_file_that_reports_no_size_matches_its_copy() {
            let sandbox = Sandbox::new();
            sandbox.write("copy", fs::read("/proc/version").unwrap());
            sandbox
                .answer(&["check", "--stat", "/proc/version", "copy"])
                .assert(0, "Identical", "");
        }

        #[test]
        fn huge_files_are_compared_in_little_memory() {
            let sandbox = Sandbox::new();
            let size = |path: &str, megabytes: u64| {
                let file = fs::File::create(sandbox.path(path)).unwrap();
                file.set_len(megabytes << 20).unwrap();
            };
            for side in ["left", "right"] {
                size(&format!("{side}/beyond-4g"), 4300);
                size(&format!("{side}/large"), 1100);
            }
            let start = fs::File::options()
                .write(true)
                .open(sandbox.path("right/beyond-4g"));
            std::os::unix::fs::FileExt::write_at(&start.unwrap(), b"x", 0).unwrap();

            let limited = "ulimit -v 1000000; exec \"$0\" check --stat left right";
            let mut command = sandbox.command("sh");
            // glibc reserves 64 MB of addresses per thread, up to any limit.
            command.env("MALLOC_ARENA_MAX", "1");
            let answer = finish(command.args(["-c", limited, BINARY]));
            Answer::from(answer).assert(1, "1 modified", "");
        }
    }
}

#[test]
fn side_by_side_keeps_its_columns_aligned_and_takes_the_filters_of_the_tree() {
    let mut sandbox = Sandbox::new();
    sandbox.set("COLUMNS", "47");
    sandbox.write("left/日本語のとても長いファイル名.txt", "x");
    sandbox.write("right/日本語.txt", "xy");
    sandbox.write("right/skipped.log", "x");
    let entries = |options: &[&str]| {
        let start = ["diff", "--side-by-side", "left", "right"];
        let answer = sandbox.answer(&[&start, options].concat());
        assert_eq!((answer.code, answer.errors.as_str()), (Some(0), ""));
        let lines = answer.lines();
        lines[2..lines.len() - 2].to_vec()
    };
    let wrapped = ["  - 日本語のとても長 1 B │", "    いファイル名.txt     │"];
    let right = "  +                      │ 日本語.txt       2 B";
    let found = entries(&["--ignore", "*.log"]);
    assert_eq!(found, [&[right][..], &wrapped].concat());
    assert_eq!(entries(&["--only", "left-only"]), wrapped);
}

#[test]
fn side_by_side_never_draws_a_file_left_of_its_folder() {
    let mut sandbox = Sandbox::new();
    sandbox.set("COLUMNS", "80");
    // A long size leaves the file less room than its folder has.
    sandbox.write("left/a/b/c/d/e/f/g/h/i/file", "x".repeat(1023));
    sandbox.write("right/a/b/c/d/e/f/g/h/i/file", "22");
    let answer = sandbox.answer(&["diff", "--side-by-side", "left", "right"]);
    let indents: Vec<usize> = answer.lines()[2..12]
        .iter()
        .map(|line| line[4..].len() - line[4..].trim_start().len())
        .collect();
    assert_eq!(indents.len(), 10);
    assert!(indents.is_sorted(), "{:?}", answer.lines());
}
