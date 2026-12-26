use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use dircmp::settings::{Edit, PairFile, Paths};
use dircmp::side::Sides;

use crate::support::{Answer, BINARY, Sandbox, Screen, finish};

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

// Only this process and its children know of it.
struct Served(std::process::Child);

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const SERVERS: [&str; 3] = ["sftp", "webdav", "webdav without dates"];

// `s:right` is then the sandbox's own folder, on a real server.
fn serve(sandbox: &mut Sandbox, server: &str) -> Option<Served> {
    let root = sandbox.path("");
    sandbox.set("RCLONE_CONFIG", "/dev/null");
    if server == "sftp" {
        // Served by rclone too, whose cache would hide what a test changes there.
        let serve = format!(
            "exec rclone serve sftp --stdio --dir-cache-time 1ms '{}'",
            root.display()
        );
        let ssh = sandbox.script("ssh", &serve);
        sandbox.set("RCLONE_CONFIG_S_TYPE", "sftp");
        sandbox.set("RCLONE_CONFIG_S_SSH", ssh.to_str().unwrap());
        sandbox.set("RCLONE_CONFIG_S_SHELL_TYPE", "unix");
        return None;
    }
    let log = sandbox.path("served");
    let protocol: &[&str] = match server {
        "sftp on a port" => &["sftp", "--no-auth"],
        _ => &["webdav"],
    };
    let served = Served(
        sandbox
            .command("rclone")
            .arg("serve")
            .args(protocol)
            .args(["--addr", "127.0.0.1:0", "--dir-cache-time", "1ms"])
            .arg(&root)
            .stderr(fs::File::create(&log).unwrap())
            .spawn()
            .unwrap(),
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let port = loop {
        let said = fs::read_to_string(&log).unwrap();
        let after = said.split_once("127.0.0.1:");
        let port = after.and_then(|(_, rest)| rest.split_once(|c: char| !c.is_ascii_digit()));
        if let Some((port, _)) = port {
            break port.to_owned();
        }
        assert!(std::time::Instant::now() < deadline, "{said}");
        std::thread::sleep(Duration::from_millis(5));
    };
    if server == "sftp on a port" {
        // Without a password rclone asks for an SSH agent.
        let obscured = Command::new("rclone").args(["obscure", "any"]).output();
        let password = String::from_utf8(obscured.unwrap().stdout).unwrap();
        sandbox.set("RCLONE_CONFIG_S_TYPE", "sftp");
        sandbox.set("RCLONE_CONFIG_S_HOST", "127.0.0.1");
        sandbox.set("RCLONE_CONFIG_S_PORT", &port);
        sandbox.set("RCLONE_CONFIG_S_PASS", password.trim());
        return Some(served);
    }
    let keeps_dates = server == "webdav";
    sandbox.set("RCLONE_CONFIG_S_TYPE", "webdav");
    sandbox.set("RCLONE_CONFIG_S_URL", &format!("http://127.0.0.1:{port}"));
    let vendor = if keeps_dates { "rclone" } else { "other" };
    sandbox.set("RCLONE_CONFIG_S_VENDOR", vendor);
    Some(served)
}

const REFUSED: &str = "It changed on the server, look at it again first: s:right/p/changed";

fn kept_version(said: &str) -> &str {
    let (_, kept) = said
        .split_once("Not sent to s:right/p/changed, your version is in ")
        .unwrap_or_else(|| panic!("{said}"));
    kept.lines().next().unwrap()
}

#[test]
fn an_editor_opens_what_is_on_the_server_now() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    for server in SERVERS {
        let mut sandbox = remote();
        let _served = serve(&mut sandbox, server);
        let editor = sandbox.script("editor", "cat \"$1\" > seen; echo mine >> \"$1\"");
        sandbox.set("EDITOR", editor.to_str().unwrap());
        let mut screen = sandbox.open_with(&["left/p", "s:right/p"], 200, 24);
        screen.wait_for("[1 diff]");
        sandbox.write("right/p/changed", "newer and longer\n");
        screen.press("\te");
        screen.wait_for(REFUSED);
        assert!(!sandbox.path("seen").exists(), "{server}");
        screen.wait_for("17 B");

        screen.press("e");
        screen.wait_on("the upload", || {
            holds(&sandbox, "right/p/changed", "newer and longer\nmine\n")
        });
        assert!(holds(&sandbox, "seen", "newer and longer\n"), "{server}");
        screen.press("q");
        assert!(screen.wait_exit().success(), "{server}");
        assert!(!screen.text().contains("Not sent"), "{server}");
        assert_eq!(edited_copies(&sandbox), 0, "{server}");
    }
}

#[test]
fn a_read_given_up_leaves_no_copy_of_the_file() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = remote();
    fake_rclone(
        &mut sandbox,
        r#"[ "$1" = mount ] && echo $$ > mounting; PATH=${PATH#*:} exec rclone "$@""#,
    );
    let editor = sandbox.script("editor", ": > edited");
    sandbox.set("EDITOR", editor.to_str().unwrap());
    let mut screen = sandbox.open_with(&["left/p", "x:right/p"], 200, 24);
    screen.wait_for("[1 diff]");
    let rclone = fs::read_to_string(sandbox.path("mounting")).unwrap();
    let signal = |name| {
        let sent = Command::new("kill").args([name, rclone.trim()]).status();
        assert!(sent.unwrap().success());
    };
    signal("-STOP");
    screen.press("\te");
    screen.wait_for("Reading x:right/p/changed");
    screen.send("\x03");
    screen.wait_for("Not opened");
    signal("-CONT");
    screen.press("e");
    screen.wait_on("the editor", || sandbox.path("edited").exists());
    screen.press("q");
    assert!(screen.wait_exit().success());
    assert_eq!(edited_copies(&sandbox), 0);
}

fn edited_copies(sandbox: &Sandbox) -> usize {
    fs::read_dir(sandbox.path("cache/dircmp/edited"))
        .unwrap()
        .count()
}

#[test]
fn a_file_saved_on_the_server_during_an_edit_stays_and_the_edited_one_is_kept() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    for (server, keys) in [
        ("sftp", "\te"),
        ("webdav without dates", "\te"),
        ("webdav", "\te"),
        ("sftp", "\r"),
    ] {
        let mut sandbox = remote();
        let _served = serve(&mut sandbox, server);
        let editor = sandbox.script(
            "editor",
            "echo newer and longer > right/p/changed; echo mine >> \"$1\"",
        );
        sandbox.set("EDITOR", editor.to_str().unwrap());
        let mut screen = sandbox.open_with(&["left/p", "s:right/p"], 200, 24);
        screen.wait_for("[1 diff]");
        screen.press(keys);
        if keys == "\r" {
            screen.wait_for("hunk 1 of 1");
            screen.press("\te");
        }
        screen.wait_for("Not sent, your version is in");
        screen.press("qq");
        screen.wait_exit();
        assert!(
            holds(&sandbox, "right/p/changed", "newer and longer\n"),
            "{server}"
        );
        let said = screen.text();
        let kept = fs::read_to_string(kept_version(&said)).unwrap();
        assert_eq!(kept, "1\n3\nmine\n", "{server}");
    }
}

#[test]
fn a_file_saved_after_its_editor_gave_the_screen_back_is_named_on_quit() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = remote();
    serve(&mut sandbox, "sftp");
    let editor = sandbox.script("editor", "echo \"$1\" > opened");
    sandbox.set("EDITOR", editor.to_str().unwrap());
    let mut screen = sandbox.open_with(&["left/p", "s:right/p"], 200, 24);
    screen.wait_for("[1 diff]");
    screen.press("\te");
    screen.wait_on("the editor", || {
        fs::read_to_string(sandbox.path("opened")).is_ok_and(|path| path.ends_with('\n'))
    });
    let opened = fs::read_to_string(sandbox.path("opened")).unwrap();
    screen.wait_until("the app's screen again", |screen| {
        screen.alternate_screen() && screen.contents().contains("[1 diff]")
    });
    fs::write(opened.trim_end(), "mine, later\n").unwrap();
    screen.press("q");
    screen.wait_exit();
    assert_eq!(kept_version(&screen.text()), opened.trim_end());
    assert!(holds(&sandbox, "right/p/changed", "1\n3\n"));
}

#[test]
fn an_external_diff_shows_what_is_on_the_server_now() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = remote();
    serve(&mut sandbox, "sftp");
    let diff = sandbox.script("tool", "cat \"$1\" \"$2\" > seen");
    let command = format!("{{\"diffCommand\": \"{}\"}}", diff.display());
    sandbox.write("config/dircmp/config.json", command);
    let mut screen = sandbox.open_with(&["left/p", "s:right/p"], 200, 24);
    screen.wait_for("[1 diff]");
    sandbox.write("right/p/changed", "newer and longer\n");
    screen.press("\r");
    screen.wait_for(REFUSED);
    assert!(!sandbox.path("seen").exists());
    screen.wait_for("17 B");
    screen.press("\r");
    screen.wait_on("the diff", || {
        holds(&sandbox, "seen", "1\n2\nnewer and longer\n")
    });
    screen.press("q");
    assert!(screen.wait_exit().success());
    assert_eq!(edited_copies(&sandbox), 0);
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
fn what_is_on_a_server_is_named_as_it_was_typed() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let sandbox = remote();
    let mut screen = sandbox.open_with(&["left/p", "x:right/p/"], 200, 24);
    screen.wait_for("[1 diff]");
    screen.press("\r");
    screen.wait_for("x:right/p/changed");
    screen.press("q");
    screen.wait_for("[1 diff]");
    screen.press(">");
    screen.wait_for("[0 diffs]");
    screen.press("u");
    screen.wait_for("Undone: x:right/p/changed");
    screen.wait_for("[1 diff]");
    screen.press("\t");
    screen.press("d");
    screen.wait_for("from right panel?");
    screen.wait_for("┃  x:right/p/changed");
    screen.press("\x1b");
    screen.press("q");
    assert!(screen.wait_exit().success());

    let unreadable = sandbox.path("right/p/changed");
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
    let output = sandbox.run(&["check", "left/p", "x:right/p"]);
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("x:right/p/changed: "), "{said}");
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
fn the_old_version_of_a_file_not_sent_is_named_and_kept() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = long_upload("8k");
    sandbox.write("left/a", "new\n");
    sandbox.write("right/a", "older\n");
    sandbox.write("right/big", "the only copy\n");
    let mut screen = sandbox.open_with(&["left", "x:right"], 200, 24);
    screen.wait_for("[2 diffs]");
    screen.press(">");
    screen.wait_on("a file to be sent", || holds(&sandbox, "right/a", "new\n"));
    screen.press("j>");
    screen.wait_for("[0 diffs]");
    screen.press("q");
    screen.wait_for("Waiting for rclone to finish uploading");
    screen.send("\x03");
    assert_eq!(screen.wait_exit().exit_code(), 1);
    let said = screen.text();
    let (_, old) = said.split_once("What was there before is in ").unwrap();
    let old = Path::new(old.lines().next().unwrap());
    let session = old.parent().unwrap().parent().unwrap();

    sandbox.set("RCLONE_BWLIMIT", "off");
    let mut screen = sandbox.open_with(&["left", "x:right"], 200, 24);
    screen.wait_for("[1 diff]");
    screen.press("j>");
    screen.wait_for("[0 diffs]");
    screen.press("q");
    assert!(screen.wait_exit().success());
    assert!(!screen.text().contains("What was there before"));
    assert_eq!(fs::read_to_string(old).unwrap(), "the only copy\n");
    let slots = fs::read_dir(session).unwrap().flatten();
    let slots = slots.filter(|slot| slot.path().is_dir());
    assert_eq!(slots.count(), 1, "what was sent leaves nothing");
    let sessions = fs::read_dir(session.parent().unwrap()).unwrap();
    assert_eq!(sessions.count(), 1, "nothing is left once all is sent");
}

#[test]
fn what_an_undo_replaced_is_kept_when_it_is_not_sent() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let sandbox = long_upload("8k");
    sandbox.write("left/big", "new\n");
    sandbox.write("right/big", vec![7; 80 << 10]);
    let mut screen = sandbox.open_with(&["left", "x:right"], 200, 24);
    screen.wait_for("[1 diff]");
    screen.press(">");
    screen.wait_on("a file to be sent", || {
        holds(&sandbox, "right/big", "new\n")
    });
    screen.wait_for("[0 diffs]");
    screen.press("u");
    screen.wait_for("Undone: x:right/big");
    screen.press("q");
    screen.wait_for("Waiting for rclone to finish uploading");
    screen.send("\x03");
    assert_eq!(screen.wait_exit().exit_code(), 1);
    let said = screen.text();
    let (_, old) = said.split_once("What was there before is in ").unwrap();
    let old = Path::new(old.lines().next().unwrap());
    assert_eq!(fs::read_to_string(old).unwrap(), "new\n");
}

#[test]
fn a_file_dircmp_did_not_send_is_still_where_the_message_says() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let sandbox = long_upload("8k");
    let mut screen = sandbox.open_with(&["left", "x:right"], 200, 24);
    screen.wait_for("only in left");
    let mount = fs::read_dir(sandbox.path("tmp")).unwrap().next().unwrap();
    let mount = mount.unwrap().path().join("mount");
    fs::write(mount.join("other"), vec![7; 1 << 19]).unwrap();
    screen.press("q");
    screen.wait_for("Waiting for rclone to finish uploading");
    screen.send("\x03");
    screen.wait_exit();
    let said = screen.text();
    let (_, kept) = said.split_once("Not sent to x:right, kept in ").unwrap();
    let (folder, names) = kept.split_once(":\n").unwrap();
    assert_eq!(names.trim_end(), "  other");
    let kept = fs::read(Path::new(folder).join("other")).unwrap();
    assert!(kept == vec![7; 1 << 19]);
}

fn start_upload(sandbox: &mut Sandbox, server: &str) -> (Option<Served>, Screen) {
    let served = serve(sandbox, server);
    sandbox.set("RCLONE_BWLIMIT", "200k");
    let screen = sandbox.open_with(&["left", "s:right"], 200, 24);
    screen.wait_for("only in left");
    screen.press(">");
    screen.wait_for("[0 diffs]");
    screen.press("q");
    screen.wait_on("the upload to be under way", || {
        let found = fs::read_dir(sandbox.path("right")).unwrap().flatten();
        found.into_iter().any(|file| {
            file.file_name().to_string_lossy().starts_with("big")
                && file.metadata().is_ok_and(|found| found.len() > 0)
        })
    });
    (served, screen)
}

fn assert_named_and_kept(screen: &mut Screen, server: &str) {
    assert_eq!(screen.wait_exit().exit_code(), 1, "{server}");
    let said = screen.text();
    let (_, kept) = said
        .split_once("Not sent to s:right, kept in ")
        .unwrap_or_else(|| panic!("{server}: {said}"));
    let (folder, names) = kept.split_once(":\n").unwrap();
    assert_eq!(names.trim_end(), "  big", "{server}");
    let kept = fs::read(Path::new(folder).join("big")).unwrap();
    assert!(kept == vec![7; 5 << 19], "{server}");
}

#[test]
fn an_upload_given_up_half_way_is_named_and_kept() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    for server in SERVERS {
        let mut sandbox = long_upload("off");
        let (_served, mut screen) = start_upload(&mut sandbox, server);
        screen.send("\x03");
        assert_named_and_kept(&mut screen, server);
        assert_eq!(leftovers(&sandbox), [""; 0], "{server}");
    }
}

#[test]
fn an_upload_whose_server_stops_is_named_and_kept() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    // Killed, then frozen.
    for (server, signal) in [("webdav", "-KILL"), ("sftp on a port", "-STOP")] {
        let mut sandbox = long_upload("off");
        let (served, mut screen) = start_upload(&mut sandbox, server);
        let id = served.as_ref().unwrap().0.id().to_string();
        let sent = Command::new("kill").args([signal, &id]).status();
        assert!(sent.unwrap().success());
        screen.wait_exit_within(Duration::from_secs(45));
        assert_named_and_kept(&mut screen, server);
    }
}

#[test]
fn an_upload_whose_terminal_closes_is_kept() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = long_upload("off");
    let (_served, mut screen) = start_upload(&mut sandbox, "sftp");
    screen.hang_up();
    assert!(!screen.wait_exit().success());
    let mut caches = fs::read_dir(sandbox.path("cache/dircmp")).unwrap();
    let kept = caches.next().unwrap().unwrap().path().join("unsent/big");
    assert!(fs::read(kept).unwrap() == vec![7; 5 << 19]);
}

// rclone's first try fails here, and it waits before the next one.
#[test]
fn quitting_waits_for_a_slow_upload_over_a_file_of_the_server() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = long_upload("60k");
    sandbox.write("left/big", vec![7; 600 << 10]);
    sandbox.write("right/big", "older\n");
    let _served = serve(&mut sandbox, "sftp on a port");
    let mut screen = sandbox.open_with(&["left", "s:right"], 200, 24);
    screen.wait_for("[1 diff]");
    screen.press(">");
    screen.wait_for("[0 diffs]");
    screen.press("q");
    let ended = screen.wait_exit_within(Duration::from_secs(45));
    assert!(ended.success(), "{}", screen.text());
    assert!(fs::read(sandbox.path("right/big")).unwrap() == vec![7; 600 << 10]);
}

#[test]
fn a_change_of_the_same_size_a_second_later_is_seen() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    for server in ["sftp", "webdav"] {
        let mut sandbox = remote();
        let _served = serve(&mut sandbox, server);
        let written = sandbox.path("right/p/changed");
        let date = |seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        let set_date = |seconds| {
            let file = fs::File::options().write(true).open(&written).unwrap();
            file.set_modified(date(seconds)).unwrap();
        };
        set_date(1_700_000_000);
        let mut screen = sandbox.open_with(&["left/p", "s:right/p"], 200, 24);
        screen.wait_for("[1 diff]");
        fs::write(&written, "8\n8\n").unwrap();
        set_date(1_700_000_001);
        screen.press(">");
        screen.wait_for("Not copied. It changed since the comparison, refresh first");
        screen.press("q");
        screen.wait_exit();
        assert!(holds(&sandbox, "right/p/changed", "8\n8\n"), "{server}");
    }
}

#[test]
fn an_undo_is_refused_for_a_change_but_not_for_the_date_a_server_gave() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    for server in ["sftp", "webdav"] {
        let mut sandbox = remote();
        let _served = serve(&mut sandbox, server);
        let editor = sandbox.script("editor", "echo mine >> \"$1\"");
        sandbox.set("EDITOR", editor.to_str().unwrap());
        sandbox.write("left/p/a", "copied\n");
        let changed = sandbox.path("right/p/changed");
        let set_date = |date| {
            let file = fs::File::options().write(true).open(&changed).unwrap();
            file.set_modified(date).unwrap();
        };
        set_date(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000));
        let edited = "1\n3\nmine\n";
        let log = sandbox.path("log");
        sandbox.set("RCLONE_LOG_LEVEL", "INFO");
        sandbox.set("RCLONE_LOG_FILE", log.to_str().unwrap());
        // The server holds a file a little before rclone is done with it.
        let has_sent = |sandbox: &Sandbox, content: &str| {
            let log = fs::read_to_string(&log).unwrap();
            let last = log.lines().rfind(|line| line.contains(": changed: "));
            holds(sandbox, "right/p/changed", content)
                && last.is_some_and(|line| line.contains("upload succeeded"))
        };
        let mut screen = sandbox.open_with(&["left/p", "s:right/p"], 200, 24);
        screen.wait_for("[2 diffs]");
        screen.press(">");
        screen.wait_for("[1 diff]");
        screen.press("j\te");
        screen.wait_on("the uploads", || {
            holds(&sandbox, "right/p/a", "copied\n") && has_sent(&sandbox, edited)
        });
        screen.press("u");
        screen.wait_for("Undone: s:right/p/changed");
        screen.press("U");
        screen.wait_for("Redone: s:right/p/changed");
        screen.press("u");
        screen.wait_for("Undone: s:right/p/changed");
        screen.press("u");
        screen.wait_for("Undone: s:right/p/a");
        screen.wait_on("the uploads", || {
            !sandbox.path("right/p/a").exists() && has_sent(&sandbox, "1\n3\n")
        });
        screen.press("je");
        screen.wait_on("the upload", || has_sent(&sandbox, edited));

        let sent = fs::metadata(&changed).unwrap().modified().unwrap();
        fs::write(&changed, "7\n7\nmine\n").unwrap();
        set_date(sent + Duration::from_secs(1));
        screen.press("u");
        screen.wait_for("Not undone. It changed since: s:right/p/changed");
        screen.press("q");
        screen.wait_exit();
        assert!(
            holds(&sandbox, "right/p/changed", "7\n7\nmine\n"),
            "{server}"
        );
    }
}

#[test]
fn a_file_just_sent_is_not_taken_for_a_change() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    let mut sandbox = remote();
    serve(&mut sandbox, "sftp");
    let file = fs::File::options()
        .write(true)
        .open(sandbox.path("left/p/changed"))
        .unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_millis(1_700_000_000_900))
        .unwrap();
    let mut screen = sandbox.open_with(&["left/p", "s:right/p"], 200, 24);
    screen.wait_for("[1 diff]");
    screen.press(">");
    screen.wait_for("[0 diffs]");
    screen.wait_on("the upload", || {
        holds(&sandbox, "right/p/changed", "1\n2\n")
    });
    screen.press("\td");
    screen.wait_for("Cancel (n)");
    screen.press("y");
    screen.wait_for("only in left");
    screen.press("q");
    assert!(screen.wait_exit().success());
    assert!(!sandbox.path("right/p/changed").exists());
}

#[test]
fn a_file_that_grew_on_the_server_never_holds_the_app() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    for server in SERVERS {
        let mut sandbox = remote();
        let _served = serve(&mut sandbox, server);
        sandbox.write("left/p/a", "1\n");
        sandbox.write("right/p/a", "2\n");
        let mut screen = sandbox.open_with(&["left/p", "s:right/p"], 200, 24);
        screen.wait_for("[2 diffs]");
        sandbox.write("right/p/changed", "newer and longer\n");
        // The status bar then counts its lines.
        screen.press("j");
        screen.wait_until("the count to end", |screen| {
            let text = screen.contents();
            text.contains("4 B") && !text.contains("... ·")
        });
        let asked = Instant::now();
        screen.press("r");
        screen.wait_for("17 B");
        screen.press("q");
        assert!(screen.wait_exit().success(), "{server}");
        let taken = asked.elapsed();
        assert!(taken < Duration::from_secs(10), "{server}: {taken:?}");
    }
}

#[test]
fn an_rclone_that_no_longer_answers_does_not_hold_the_app() {
    if !can_mount() {
        return;
    }
    let _turn = turn();
    for keys in ["q", ">qq"] {
        let mut sandbox = remote();
        fake_rclone(
            &mut sandbox,
            r#"[ "$1" = mount ] && echo $$ > mounting; PATH=${PATH#*:} exec rclone "$@""#,
        );
        let mut screen = sandbox.open_with(&["left", "x:right"], 200, 24);
        screen.wait_for("1 different file");
        let rclone = fs::read_to_string(sandbox.path("mounting")).unwrap();
        let stopped = Command::new("kill").args(["-STOP", rclone.trim()]).status();
        assert!(stopped.unwrap().success());
        let asked = Instant::now();
        screen.press(keys);
        let ended = screen.wait_exit();
        let taken = asked.elapsed();
        assert!(taken < Duration::from_secs(20), "{keys}: {taken:?}");
        let said = screen.text();
        let unfinished = said.contains("The last file operation was not finished");
        assert_eq!(
            (unfinished, ended.success()),
            (keys != "q", keys == "q"),
            "{said}"
        );
        assert_eq!(leftovers(&sandbox), [""; 0]);
    }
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
