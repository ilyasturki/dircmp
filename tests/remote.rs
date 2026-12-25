use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use dircmp::settings::{Edit, PairFile, Paths};
use dircmp::side::Sides;

use crate::support::{Answer, BINARY, Sandbox, finish};

// Each mount is a heavy program: two tests at a time.
static TURNS: [Mutex<()>; 2] = [const { Mutex::new(()) }; 2];

fn turn() -> MutexGuard<'static, ()> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let turn = &TURNS[NEXT.fetch_add(1, Ordering::Relaxed) % TURNS.len()];
    turn.lock().unwrap_or_else(PoisonError::into_inner)
}

fn can_mount() -> bool {
    let rclone = Command::new("rclone").arg("version").output();
    let usable =
        rclone.is_ok_and(|answer| answer.status.success()) && Path::new("/dev/fuse").exists();
    if !usable {
        eprintln!("rclone or FUSE is missing here: nothing was checked");
    }
    usable
}

fn remote() -> Sandbox {
    let mut sandbox = Sandbox::new();
    sandbox.lift_memory_limit();
    fs::create_dir(sandbox.path("tmp")).unwrap();
    let (temporary, target) = (sandbox.path("tmp"), sandbox.path(""));
    sandbox.set("TMPDIR", temporary.to_str().unwrap());
    sandbox.set("RCLONE_CONFIG_X_TYPE", "alias");
    sandbox.set("RCLONE_CONFIG_X_REMOTE", target.to_str().unwrap());
    sandbox.write("left/p/changed", "1\n2\n");
    sandbox.write("right/p/changed", "1\n3\n");
    sandbox.write("left/node_modules/hidden", "x");
    sandbox.write("right/same", "x");
    sandbox.write("left/same", "x");
    sandbox
}

fn leftovers(sandbox: &Sandbox) -> Vec<String> {
    let names = fs::read_dir(sandbox.path("tmp")).unwrap();
    names
        .map(|item| item.unwrap().file_name().into_string().unwrap())
        .collect()
}

fn fake_rclone(sandbox: &mut Sandbox, script: &str) {
    let written = sandbox.write("bin/script", format!("#!/bin/sh\n{script}\n"));
    fs::set_permissions(&written, fs::Permissions::from_mode(0o755)).unwrap();
    // Written here, it could still be open in a program another test starts: "text file busy".
    let copied = Command::new("cp")
        .arg(&written)
        .arg(sandbox.path("bin/rclone"))
        .status();
    assert!(copied.unwrap().success());
    let folder = sandbox.path("bin");
    let path = format!("{}:{}", folder.display(), std::env::var("PATH").unwrap());
    sandbox.set("PATH", &path);
}

fn refuse_control_socket(sandbox: &mut Sandbox) {
    fake_rclone(
        sandbox,
        r#"case "$*" in *--rc*) echo "Failed to start remote control: too many colons" >&2; exit 1;; esac
        PATH=${PATH#*:} exec rclone "$@""#,
    );
}

#[test]
fn a_remote_folder_is_compared_and_its_mount_goes() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let sandbox = remote();
    let answer = sandbox.answer(&["diff", "x:left", "x:right"]);
    let shown = "x:left  ↔  x:right\n\n  M p/\n  M   changed  (4 B → 4 B, +1 -1)\n\n1 modified";
    let mut said: Vec<&str> = answer.errors.lines().collect();
    said.sort_unstable();
    assert_eq!(said, ["Mounting x:left...", "Mounting x:right..."]);
    assert_eq!(
        (answer.code, answer.lines().join("\n").as_str()),
        (Some(0), shown)
    );
    assert_eq!(leftovers(&sandbox), [""; 0]);

    let mixed = sandbox.answer(&["check", "--stat", "left", "x:right"]);
    assert_eq!(
        (mixed.code, mixed.out.as_str()),
        (Some(1), "1 modified\n"),
        "{}",
        mixed.errors
    );
    assert_eq!(leftovers(&sandbox), [""; 0]);
}

#[test]
fn a_remote_third_folder_is_compared_shown_on_the_right_and_copied_to() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let sandbox = remote();
    sandbox.write("third/p/changed", "1\n3\n");
    let mut screen = sandbox.open_with(&["left", "right", "x:third"], 120, 20);
    screen.wait_for("= right");
    screen.press("\rjo");
    screen.wait_for("┏ right ━");
    screen.wait_for("= right");
    screen.press(" ");
    screen.wait_for("differs");
    screen.press("q");
    assert!(screen.wait_exit().success());
    assert_eq!(
        fs::read(sandbox.path("third/p/changed")).unwrap(),
        b"1\n2\n"
    );
    assert_eq!(leftovers(&sandbox), [""; 0]);
}

#[test]
fn a_remote_opens_on_screen_and_its_mount_goes_on_quit() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let sandbox = remote();
    let mut screen = sandbox.open_with(&["x:left", "x:right"], 100, 24);
    screen.wait_for("1 different file");
    assert_eq!(leftovers(&sandbox).len(), 2);
    screen.press("q");
    assert!(screen.wait_exit().success());
    assert_eq!(leftovers(&sandbox), [""; 0]);
}

#[test]
fn a_copy_to_a_remote_is_there_after_quitting_at_once() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let sandbox = remote();
    let mut screen = sandbox.open_with(&["x:left", "x:right"], 100, 24);
    screen.wait_for("1 different file");
    screen.press(">");
    screen.wait_for("[0 diffs]");
    screen.press("q");
    assert!(screen.wait_exit().success());
    assert_eq!(
        fs::read(sandbox.path("right/p/changed")).unwrap(),
        b"1\n2\n"
    );
}

#[test]
fn an_rclone_without_a_control_socket_still_mounts() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = remote();
    refuse_control_socket(&mut sandbox);
    let answer = sandbox.answer(&["check", "--stat", "x:left", "x:right"]);
    assert_eq!(
        (answer.code, answer.out.as_str()),
        (Some(1), "1 modified\n")
    );
    assert_eq!(leftovers(&sandbox), [""; 0]);
    let caches = fs::read_dir(sandbox.path("cache/dircmp")).unwrap();
    assert_eq!(caches.count(), 0, "nothing was left to send");
}

#[test]
fn a_remote_pair_keeps_its_ignore_patterns_between_runs() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let sandbox = remote();
    let paths = Paths {
        config: sandbox.path("config/dircmp"),
        data: sandbox.path("data/dircmp"),
        cache: sandbox.path("cache/dircmp"),
    };
    let pair = Sides::new(Path::new("x:left"), Path::new("x:right"));
    PairFile::new(&paths, pair)
        .edit(Edit::Add("changed"))
        .unwrap();
    let answer = sandbox.answer(&["check", "--stat", "x:left", "x:right"]);
    assert_eq!((answer.code, answer.out.as_str()), (Some(0), "Identical\n"));
}

#[test]
fn an_interrupted_comparison_leaves_no_mount() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let sandbox = remote();
    let interrupted = "\"$0\" diff x:left x:right >/dev/null 2>&1 & run=$!
        until [ \"$(ls tmp | wc -l)\" = 2 ]; do :; done
        kill -TERM $run; wait $run; echo $?";
    let answer = finish(sandbox.command("bash").args(["-c", interrupted, BINARY]));
    let code = String::from_utf8(answer.stdout).unwrap();
    assert_eq!(code.trim(), "143");
    assert_eq!(leftovers(&sandbox), [""; 0]);
}

// Half an hour to read: a request waits for its answer all along.
fn slow_remote() -> Sandbox {
    let mut sandbox = remote();
    for path in ["slow-left/big", "slow-right/big"] {
        let file = fs::File::create(sandbox.write(path, "")).unwrap();
        file.set_len(400 << 20).unwrap();
    }
    sandbox.set("RCLONE_BWLIMIT", "256k");
    sandbox
}

fn is_running(sandbox: &Sandbox) -> bool {
    let all = Command::new("ps").args(["axww", "-o", "args="]).output();
    let folder = sandbox.path("tmp");
    String::from_utf8_lossy(&all.unwrap().stdout).contains(folder.to_str().unwrap())
}

#[test]
fn a_slow_remote_lets_an_interrupted_comparison_end_at_once() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let sandbox = slow_remote();
    let interrupted =
        "XDG_CACHE_HOME=\"$PWD/cache-$1\" \"$0\" diff x:slow-left x:slow-right 2>/dev/null & run=$!
        until [ -n \"$(find \"cache-$1\" -path '*/vfs/*' -name big 2>/dev/null)\" ]; do :; done
        kill -$1 $run; wait $run";
    for (signal, code) in [("INT", 130), ("HUP", 129), ("TERM", 143)] {
        let answer = finish(
            sandbox
                .command("bash")
                .args(["-c", interrupted, BINARY, signal]),
        );
        Answer::from(answer).assert(code, "", "");
        assert_eq!(leftovers(&sandbox), [""; 0]);
        assert!(!is_running(&sandbox), "{signal}");
    }
}

#[test]
fn an_interrupted_comparison_ends_its_listing() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = remote();
    let real = Command::new("sh")
        .args(["-c", "command -v rclone"])
        .output();
    let real = String::from_utf8(real.unwrap().stdout).unwrap();
    let slow = format!(
        "if [ \"$1\" = lsjson ]; then echo $$ >> listing; exec sleep 60; fi\nexec {} \"$@\"",
        real.trim()
    );
    fake_rclone(&mut sandbox, &slow);
    let interrupted = "\"$0\" diff left x:right 2>/dev/null & run=$!
        until [ -s listing ] && [ \"$(ls tmp)\" ]; do :; done
        kill -TERM $run; wait $run; code=$?
        kill -0 \"$(cat listing)\" 2>/dev/null && exit 1; exit $code";
    let answer = finish(sandbox.command("bash").args(["-c", interrupted, BINARY]));
    Answer::from(answer).assert(143, "", "");
    assert_eq!(leftovers(&sandbox), [""; 0]);
}

#[test]
fn a_slow_remote_lets_the_app_quit_at_once() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    for signal in [None, Some("INT"), Some("HUP"), Some("TERM")] {
        let mut sandbox = slow_remote();
        let cache = sandbox.path("cache-app");
        sandbox.set("XDG_CACHE_HOME", cache.to_str().unwrap());
        let mut screen = sandbox.open_with(&["x:slow-left", "x:slow-right"], 100, 24);
        let read =
            "until [ -n \"$(find \"$0\" -path '*/vfs/*' -name big 2>/dev/null)\" ]; do :; done";
        finish(Command::new("bash").args(["-c", read]).arg(&cache));
        match signal {
            None => screen.press("q"),
            Some(signal) => {
                let app = screen.process_id().to_string();
                let sent = Command::new("kill").args(["-s", signal, &app]).status();
                assert!(sent.unwrap().success());
            }
        }
        assert_eq!(screen.wait_exit().success(), signal.is_none());
        assert_eq!(leftovers(&sandbox), [""; 0]);
        assert!(!is_running(&sandbox), "{signal:?}");
    }
}

#[test]
fn an_interrupted_comparison_prints_no_result() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = remote();
    let contents = vec![7; 40 << 20];
    sandbox.write("big-left/big", &contents);
    sandbox.write("big-right/big", &contents);
    sandbox.set("RCLONE_BWLIMIT", "4M");
    // rclone's cache holds the file once the comparison reads it.
    let interrupted =
        "XDG_CACHE_HOME=\"$PWD/cache-$1\" \"$0\" check --stat big-left x:big-right & run=$!
        until [ -n \"$(find \"cache-$1\" -name big 2>/dev/null)\" ]; do :; done
        kill -$1 $run; wait $run";
    for (signal, code) in [("INT", 130), ("HUP", 129), ("TERM", 143)] {
        let answer = finish(
            sandbox
                .command("bash")
                .args(["-c", interrupted, BINARY, signal]),
        );
        Answer::from(answer).assert(code, "", "Mounting x:big-right...");
        assert_eq!(leftovers(&sandbox), [""; 0]);
    }
}

#[test]
fn a_remote_that_cannot_be_mounted_says_why() {
    let mut sandbox = remote();
    fake_rclone(&mut sandbox, "echo no such section >&2; exit 3");
    let answer = sandbox.answer(&["diff", "nowhere:left", "right"]);
    assert_eq!((answer.code, answer.out.as_str()), (Some(1), ""));
    let expected = "Failed to mount nowhere:left: no such section\n";
    assert!(answer.errors.ends_with(expected), "{answer:?}");
    assert_eq!(leftovers(&sandbox), [""; 0]);
}

#[test]
fn the_reason_of_a_failed_mount_is_shown_after_a_long_log() {
    let mut sandbox = remote();
    fake_rclone(
        &mut sandbox,
        "seq 1 3000 >&2; echo access denied >&2; exit 3",
    );
    let answer = sandbox.answer(&["diff", "nowhere:left", "right"]);
    assert!(answer.errors.ends_with("\naccess denied\n"), "{answer:?}");
}

#[test]
fn a_wrong_host_is_said_on_the_first_line() {
    let mut sandbox = remote();
    fake_rclone(
        &mut sandbox,
        r#"[ "$1" = lsjson ] && exit 1
        echo '2026/01/02 03:04:05 NOTICE: :sftp{r2Qn-}: No host key validation is being performed.' >&2
        echo '2026/01/02 03:04:05 CRITICAL: Failed to create file system for ":sftp,host=nosuchhost.invalid:/x": NewFs: couldn'"'"'t connect SSH: dial tcp: lookup nosuchhost.invalid: no such host' >&2
        exit 1"#,
    );
    let answer = sandbox.answer(&["diff", "sftp://nosuchhost.invalid/x", "right"]);
    let said: Vec<&str> = answer.errors.lines().collect();
    let failure = said.iter().find(|line| line.starts_with("Failed")).unwrap();
    assert_eq!(
        *failure,
        "Failed to mount sftp://nosuchhost.invalid/x: lookup nosuchhost.invalid: no such host"
    );
    assert!(
        answer.errors.contains("No host key validation"),
        "{answer:?}"
    );
}

#[test]
fn a_wrong_remote_folder_is_said_as_a_mount_that_failed() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let sandbox = remote();
    let answer = sandbox.answer(&["check", "left", "x:nowhere"]);
    let expected = "Mounting x:nowhere...\nFailed to mount x:nowhere: directory not found";
    answer.assert(1, "", expected);
    assert_eq!(leftovers(&sandbox), [""; 0]);
}

#[test]
fn a_remote_file_named_as_a_folder_does_not_hold_its_files() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = remote();
    fake_rclone(
        &mut sandbox,
        r#"[ "$1" != lsjson ] && PATH=${PATH#*:} exec rclone "$@"
        echo '[{"Path":"p","IsDir":true},{"Path":"p","Size":1,"IsDir":false},{"Path":"p/changed","Size":4,"IsDir":false}]'"#,
    );
    sandbox.write("local/p/changed", "1\n2\n");
    let answer = sandbox.answer(&["diff", "--stat", "x:left", "local"]);
    assert_eq!(
        (answer.code, answer.out.as_str()),
        (Some(0), "1 only in left\n")
    );
}

#[test]
fn a_missing_rclone_is_said() {
    let mut sandbox = remote();
    sandbox.set("PATH", "/nowhere");
    let said = "rclone is required for remote paths but was not found.\nInstall it from https://rclone.org/install/";
    sandbox
        .answer(&["diff", "sftp://me@host/folder", "right"])
        .assert(1, "", said);
    assert_eq!(leftovers(&sandbox), [""; 0]);
}

#[test]
fn a_local_folder_with_a_colon_is_not_a_remote() {
    let mut sandbox = Sandbox::new();
    fake_rclone(&mut sandbox, "echo called >&2; exit 1");
    sandbox.write("bk:1/file", "a");
    sandbox.write("bk:2/file", "b");
    sandbox
        .answer(&["check", "--stat", "bk:1", "bk:2"])
        .assert(1, "1 modified", "");
}

fn holds(sandbox: &Sandbox, path: &str, contents: &str) -> bool {
    fs::read(sandbox.path(path)).is_ok_and(|found| found == contents.as_bytes())
}

// Each version has the size of the others.
fn assert_changes_on_the_server_are_seen(sandbox: &Sandbox, server: &str) {
    let mut screen = sandbox.open_with(&["left", "x:right"], 120, 24);
    screen.wait_for("1 different file");

    sandbox.write("right/p/changed", "7\n7\n");
    screen.press(">");
    screen.wait_for("Not copied. It changed since the comparison, refresh first");
    assert!(holds(sandbox, "right/p/changed", "7\n7\n"), "{server}");
    screen.press("<");
    screen.wait_for("[0 diffs]");
    assert!(holds(sandbox, "left/p/changed", "7\n7\n"), "{server}");

    sandbox.write("right/p/changed", "8\n8\n");
    screen.press("r");
    screen.wait_for("1 different file");
    screen.press(">");
    screen.wait_for("[0 diffs]");
    screen.wait_on("the upload", || holds(sandbox, "right/p/changed", "7\n7\n"));

    sandbox.write("right/p/changed", "9\n9\n");
    screen.press("u");
    screen.wait_for("Not undone. It changed since");
    screen.press("q");
    assert!(screen.wait_exit().success());
    assert!(holds(sandbox, "right/p/changed", "9\n9\n"), "{server}");
}

#[test]
fn a_file_changed_on_the_server_is_never_overwritten() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    assert_changes_on_the_server_are_seen(&remote(), "with a control socket");
    let mut sandbox = remote();
    refuse_control_socket(&mut sandbox);
    assert_changes_on_the_server_are_seen(&sandbox, "without a control socket");
}

#[test]
fn a_server_that_keeps_no_dates_takes_copies_and_their_undoing() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = remote();
    sandbox.set("RCLONE_LOCAL_NO_SET_MODTIME", "true");
    let mut screen = sandbox.open_with(&["left", "x:right"], 120, 24);
    screen.wait_for("1 different file");
    for (key, contents, shown) in [
        (">", "1\n2\n", "[0 diffs]"),
        ("u", "1\n3\n", "1 different file"),
        ("U", "1\n2\n", "[0 diffs]"),
        ("u", "1\n3\n", "1 different file"),
    ] {
        screen.press(key);
        screen.wait_for(shown);
        screen.wait_on("the upload", || {
            holds(&sandbox, "right/p/changed", contents)
        });
    }

    sandbox.write("right/p/changed", "12\n34\n");
    screen.press("U");
    screen.wait_for("Not redone. It changed since");
    screen.press("q");
    assert!(screen.wait_exit().success());
    assert!(holds(&sandbox, "right/p/changed", "12\n34\n"));
}

#[test]
fn a_date_in_the_future_does_not_stop_the_others_from_being_checked() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = remote();
    sandbox.set("RCLONE_LOCAL_NO_SET_MODTIME", "true");
    let hour = Duration::from_secs(3600);
    let date = |path: &str, date: SystemTime| {
        let file = fs::File::options().write(true).open(sandbox.path(path));
        file.unwrap().set_modified(date).unwrap();
    };
    date("right/p/changed", SystemTime::now() - hour);
    date("right/same", SystemTime::now() + hour);
    let mut screen = sandbox.open_with(&["left", "x:right"], 120, 24);
    screen.wait_for("1 different file");

    sandbox.write("right/p/changed", "7\n7\n");
    screen.press(">");
    screen.wait_for("Not copied. It changed since the comparison, refresh first");
    screen.press("q");
    assert!(screen.wait_exit().success());
    assert!(holds(&sandbox, "right/p/changed", "7\n7\n"));
}

// Longer than what is granted to the uploads once quitting is interrupted.
fn long_upload(limit: &str) -> Sandbox {
    let mut sandbox = remote();
    fs::remove_dir_all(sandbox.path("left/p")).unwrap();
    fs::remove_dir_all(sandbox.path("right/p")).unwrap();
    sandbox.write("left/big", vec![7; 5 << 19]);
    sandbox.set("RCLONE_BWLIMIT", limit);
    sandbox
}

#[test]
fn a_ctrl_c_typed_in_an_editor_does_not_give_up_the_uploads() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = long_upload("320k");
    let editor = sandbox.script("editor", "trap '' INT; kill -INT 0; : > edited");
    sandbox.set("EDITOR", editor.to_str().unwrap());
    let mut screen = sandbox.open_with(&["left", "x:right"], 100, 24);
    screen.wait_for("only in left");
    screen.press("e");
    screen.wait_on("the editor", || sandbox.path("edited").exists());
    screen.wait_for("only in left");
    screen.press(">");
    screen.wait_for("[0 diffs]");
    screen.press("q");
    let ended = screen.wait_exit();
    assert_eq!(
        fs::read(sandbox.path("right/big"))
            .unwrap_or_default()
            .len(),
        5 << 19
    );
    assert!(ended.success(), "{}", screen.text());
}

#[test]
fn files_not_sent_are_named_when_the_uploads_are_given_up() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = long_upload("8k");
    let mut screen = sandbox.open_with(&["left", "x:right"], 200, 24);
    screen.wait_for("only in left");
    screen.press(">");
    screen.wait_for("[0 diffs]");
    screen.press("q");
    screen.wait_for("Waiting for rclone to finish uploading");
    screen.send("\x03");
    let ended = screen.wait_exit();
    let said = screen.text();
    let (_, kept) = said.split_once("Not sent to x:right, kept in ").unwrap();
    let (folder, names) = kept.split_once(":\n").unwrap();
    assert_eq!(names.trim_end(), "  big");
    assert_eq!(ended.exit_code(), 1);
    assert!(!sandbox.path("right/big").exists());
    assert_eq!(leftovers(&sandbox), [""; 0]);

    sandbox.write("right/big", "newer");
    sandbox.set("RCLONE_BWLIMIT", "off");
    let mut screen = sandbox.open_with(&["left", "x:right"], 200, 24);
    screen.wait_for("[1 diff]");
    screen.press("q");
    assert!(screen.wait_exit().success());
    assert!(holds(&sandbox, "right/big", "newer"));
    let kept = fs::read(Path::new(folder).join("big")).unwrap();
    assert!(kept == vec![7; 5 << 19]);
    let caches = fs::read_dir(sandbox.path("cache/dircmp")).unwrap();
    assert_eq!(caches.count(), 1, "only the files not sent are kept");
}

#[test]
fn a_file_not_sent_is_kept_where_rclone_renames_the_remote_folder() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = long_upload("8k");
    sandbox.write("server/up/same", "x");
    let server = sandbox.path("server");
    let ssh = sandbox.script(
        "ssh",
        &format!("exec rclone serve sftp --stdio '{}'", server.display()),
    );
    sandbox.set("RCLONE_CONFIG_S_TYPE", "sftp");
    sandbox.set("RCLONE_CONFIG_S_SSH", ssh.to_str().unwrap());
    sandbox.set("RCLONE_CONFIG_S_SHELL_TYPE", "none");
    // Left to its default, rclone takes `..` for a folder of that name.
    sandbox.set("RCLONE_CONFIG_S_ENCODING", "Slash");
    // rclone resolves `..` through the remote's own name in its cache.
    let mut screen = sandbox.open_with(&["left", "s:../up"], 200, 24);
    screen.wait_for("only in left");
    screen.press(">");
    screen.wait_for("[0 diffs]");
    screen.press("q");
    screen.wait_for("Waiting for rclone to finish uploading");
    screen.send("\x03");
    let ended = screen.wait_exit();
    let said = screen.text();
    let (_, kept) = said
        .split_once("Some files may not have been sent to s:../up, what is left of them is in ")
        .unwrap();
    assert_eq!(ended.exit_code(), 1);
    let note = Path::new(kept.trim_end()).join("vfsMeta/up/big");
    assert!(note.is_file(), "{said}");
}

#[test]
fn a_remote_no_longer_mounted_refuses_every_operation() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    for key in [">", "<", "u", "\td", "r"] {
        let sandbox = remote();
        let mut screen = sandbox.open_with(&["left", "x:right"], 100, 24);
        screen.wait_for("1 different file");
        if key == "u" {
            screen.press(">");
            screen.wait_for("[0 diffs]");
            screen.wait_on("the upload", || {
                holds(&sandbox, "right/p/changed", "1\n2\n")
            });
        }
        let point = sandbox
            .path("tmp")
            .join(&leftovers(&sandbox)[0])
            .join("mount");
        let unmounted = ["fusermount3", "fusermount"].iter().any(|tool| {
            let done = Command::new(tool).arg("-uz").arg(&point).status();
            done.is_ok_and(|status| status.success())
        });
        assert!(unmounted);
        screen.press(key);
        if key.ends_with('d') {
            screen.wait_for("Cancel (n)");
            screen.press("y");
        }
        screen.wait_for("x:right is no longer mounted");
        assert_eq!(fs::read_dir(&point).unwrap().count(), 0, "{key}");
        assert!(holds(&sandbox, "left/p/changed", "1\n2\n"), "{key}");
        screen.press("q");
        screen.wait_exit();
        assert_eq!(leftovers(&sandbox), [""; 0]);
    }
}
