use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use dircmp::side::Side;
use tempfile::TempDir;

use crate::operations::{Desk, message};
use crate::support::{BINARY, Sandbox, Screen, as_its_own_root, passes_as_its_own_root};

const EIO: &str = "5";
const EINVAL: &str = "22";

fn on_another_disk() -> TempDir {
    tempfile::tempdir_in("/dev/shm").unwrap()
}

fn succeeds(command: &mut Command) {
    assert!(command.status().unwrap().success(), "{command:?}");
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

// The app's calls to the system go through `pause.c`.
fn intercept(sandbox: &mut Sandbox) {
    let library = sandbox.path("pause.so");
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/pause.c");
    let mut compiler = Command::new("cc");
    succeeds(
        compiler
            .args(["-shared", "-fPIC", "-o"])
            .args([library.as_os_str(), source.as_ref()]),
    );
    sandbox.set("LD_PRELOAD", library.to_str().unwrap());
}

pub(crate) fn pause_at(sandbox: &mut Sandbox, copied: &str) {
    intercept(sandbox);
    let flag = sandbox.path("pause");
    sandbox.set("PAUSE_AT", copied);
    sandbox.set("PAUSE_FLAG", flag.to_str().unwrap());
}

pub(crate) fn wait_for_the_pause(sandbox: &Sandbox, screen: &Screen) {
    let reached = sandbox.path("pause.reached");
    screen.wait_on("the copy to pause", || reached.exists());
}

fn trash_on_another_disk(sandbox: &mut Sandbox) -> (TempDir, PathBuf) {
    let elsewhere = on_another_disk();
    sandbox.set("XDG_CACHE_HOME", elsewhere.path().to_str().unwrap());
    let trash = elsewhere.path().join("dircmp/trash");
    (elsewhere, trash)
}

fn recovered(trash: &Path) -> Vec<PathBuf> {
    fs::read_dir(trash)
        .into_iter()
        .flatten()
        .map(|item| item.unwrap().path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_str().unwrap();
            name.starts_with("recovered-")
        })
        .collect()
}

#[test]
fn a_file_saved_or_added_while_its_folder_goes_to_the_trash_is_not_deleted() {
    for (changed, content) in [("left/d/a", "saved meanwhile"), ("left/d/new", "added")] {
        let mut sandbox = Sandbox::new();
        let (_elsewhere, _) = trash_on_another_disk(&mut sandbox);
        for name in ["a", "z"] {
            sandbox.write(&format!("left/d/{name}"), name);
        }
        pause_at(&mut sandbox, "/z");
        let screen = sandbox.open(200, 24);
        screen.wait_for("d/");

        screen.press("d");
        screen.wait_for("Cancel (n)");
        screen.press("y");
        wait_for_the_pause(&sandbox, &screen);
        sandbox.write(changed, content);
        sandbox.write("pause.go", "");

        screen.wait_for("Not deleted. It changed since");
        screen.wait_for(changed);
        assert_eq!(read(&sandbox.path(changed)), content);
        assert_eq!(read(&sandbox.path("left/d/z")), "z");
    }
}

#[test]
fn a_removal_cut_halfway_keeps_every_file_and_says_where() {
    if can_mount() {
        passes_as_its_own_root("trash::a_removal_cut_halfway");
    }
}

fn can_mount() -> bool {
    let probe = as_its_own_root("mount".as_ref())
        .args(["-t", "tmpfs", "tmpfs", "/tmp"])
        .output();
    let can = probe.is_ok_and(|answer| answer.status.success());
    if !can {
        eprintln!("nothing can be mounted here: nothing was checked");
    }
    can
}

fn mount_small_disk(folder: &Path) {
    let mut mount = Command::new("mount");
    succeeds(
        mount
            .args(["-t", "tmpfs", "-o", "size=4M", "tmpfs"])
            .arg(folder),
    );
}

// Its own mount: it can be read, not removed.
fn pin(file: &Path) {
    succeeds(Command::new("mount").arg("--bind").args([file, file]));
}

#[test]
#[ignore = "run by a_removal_cut_halfway_keeps_every_file_and_says_where"]
fn a_removal_cut_halfway() {
    let mut desk = Desk::new();
    mount_small_disk(&desk.sandbox.path("left"));
    // Mostly a hole: once gone, its copy no longer fits on that disk.
    let big = desk.sandbox.write("left/d/a", "");
    let big = fs::File::options().write(true).open(big).unwrap();
    big.set_len(8_000_000).unwrap();
    for name in ["b", "m", "z"] {
        desk.sandbox.write(&format!("left/d/{name}"), name);
    }
    pin(&desk.sandbox.path("left/d/m"));

    let refused = message(desk.run(desk.delete(Side::Left, "d")));

    let (_, kept) = refused.split_once("What was there is in ").unwrap();
    let kept = Path::new(kept);
    let holds_all = || {
        assert_eq!(fs::metadata(kept.join("a")).unwrap().len(), 8_000_000);
        for name in ["b", "m", "z"] {
            assert_eq!(read(&kept.join(name)), name);
        }
    };
    holds_all();
    let sandbox = desk.close();
    holds_all();
    let cache = sandbox.path("cache/dircmp");
    let mut desk = Desk::with_cache(sandbox, &cache);
    assert_eq!(message(desk.undo()), "Nothing to undo");
    holds_all();
}

#[test]
fn an_undo_that_half_failed_is_finished_by_the_next_one() {
    if can_mount() {
        passes_as_its_own_root("trash::an_undo_that_half_failed");
    }
}

#[test]
#[ignore = "run by an_undo_that_half_failed_is_finished_by_the_next_one"]
fn an_undo_that_half_failed() {
    let mut desk = Desk::new();
    mount_small_disk(&desk.sandbox.path("right"));
    let new = "n".repeat(2_000_000);
    desk.sandbox.write("left/d/a", &new);
    desk.sandbox.write("left/d/b", "new b");
    let first = desk.sandbox.write("right/d/a", "old a");
    let second = desk.sandbox.write("right/d/b", "old b");
    desk.run(desk.copy(Side::Left, "d")).unwrap();

    // Undone, the first file leaves no room to be copied again.
    let link = desk.sandbox.path("right/link");
    fs::hard_link(&first, &link).unwrap();
    let filling = desk.sandbox.write("right/filling", vec![0; 1_000_000]);
    pin(&second);
    let refused = message(desk.undo());
    let (_, kept) = refused.split_once("What was there is in ").unwrap();
    assert_eq!(read(Path::new(kept)), new);
    assert_eq!(
        (read(&first), read(&second)),
        ("old a".into(), "new b".into())
    );

    succeeds(Command::new("umount").arg(&second));
    desk.undo().unwrap();
    assert_eq!(
        (read(&first), read(&second)),
        ("old a".into(), "old b".into())
    );

    fs::remove_file(link).unwrap();
    fs::remove_file(filling).unwrap();
    desk.redo().unwrap();
    assert_eq!((read(&first), read(&second)), (new, "new b".into()));
    desk.undo().unwrap();
    assert_eq!(
        (read(&first), read(&second)),
        ("old a".into(), "old b".into())
    );
}

#[test]
fn a_write_error_told_late_leaves_the_file_that_was_to_be_replaced() {
    let mut sandbox = Sandbox::new();
    sandbox.write("left/a", "new\n");
    let target = sandbox.write("right/a", "old\n");
    intercept(&mut sandbox);
    sandbox.set("SYNC_ERROR", EIO);
    let screen = sandbox.open(200, 24);
    screen.wait_for("1 diff");

    screen.press(">");
    screen.wait_for("Not copied. ");
    screen.wait_for("nput/output error");
    assert_eq!(read(&target), "old\n");

    screen.press("\r");
    screen.wait_for("old");
    screen.press(">");
    screen.wait_for("Not saved. ");
    assert_eq!(read(&target), "old\n");
}

#[test]
fn a_write_error_told_late_stops_a_copy_of_many_files() {
    let mut sandbox = Sandbox::new();
    let names: Vec<String> = (0..40).map(|file| format!("d/{file:02}")).collect();
    for name in &names {
        sandbox.write(&format!("left/{name}"), "newer\n");
        sandbox.write(&format!("right/{name}"), "old\n");
    }
    intercept(&mut sandbox);
    sandbox.set("SYNC_ERROR", EIO);
    let screen = sandbox.open(200, 24);
    screen.wait_for("40 diffs");

    screen.press(">");

    screen.wait_for("Not copied. ");
    screen.wait_for("nput/output error");
    for name in &names {
        assert_eq!(read(&sandbox.path(&format!("right/{name}"))), "old\n");
    }
}

#[test]
fn a_disk_that_cannot_sync_still_gets_its_copies() {
    let mut sandbox = Sandbox::new();
    sandbox.write("left/a", "new\n");
    let target = sandbox.write("right/a", "old\n");
    intercept(&mut sandbox);
    sandbox.set("SYNC_ERROR", EINVAL);
    let screen = sandbox.open(100, 24);
    screen.wait_for("1 diff");

    screen.press(">");

    screen.wait_for("0 diffs");
    assert_eq!(read(&target), "new\n");
}

#[test]
fn a_session_killed_while_it_moves_files_is_recovered_by_the_next_start() {
    let mut sandbox = Sandbox::new();
    let (_elsewhere, trash) = trash_on_another_disk(&mut sandbox);
    for name in ["a", "z"] {
        sandbox.write(&format!("left/d/{name}"), name);
    }
    pause_at(&mut sandbox, "/z");
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("d/");
    screen.press("d");
    screen.wait_for("Cancel (n)");
    screen.press("y");
    wait_for_the_pause(&sandbox, &screen);
    kill(&mut screen);

    sandbox.set("PAUSE_AT", "");
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("Recovered from an interrupted session: ");
    let kept = recovered(&trash);
    let [kept] = kept.as_slice() else {
        panic!("{kept:?}");
    };
    assert_eq!(read(&kept.join("1/d/a")), "a");
    screen.press("q");
    screen.wait_exit();
    let said = format!("Recovered from an interrupted session: {}", kept.display());
    assert!(
        screen.text().replace('\n', "").contains(&said),
        "{}",
        screen.text()
    );
    assert_eq!(read(&kept.join("1/d/a")), "a");
}

#[test]
fn a_dead_session_whose_number_another_program_took_is_announced() {
    let mut sandbox = Sandbox::new();
    let (_elsewhere, trash) = trash_on_another_disk(&mut sandbox);
    sandbox.write("left/d/z", "z");
    pause_at(&mut sandbox, "/z");
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("d/");
    screen.press("d");
    screen.wait_for("Cancel (n)");
    screen.press("y");
    wait_for_the_pause(&sandbox, &screen);
    kill(&mut screen);
    let dead = fs::read_dir(&trash).unwrap().next().unwrap().unwrap();
    let dead = dead.file_name().into_string().unwrap();
    let (_, started) = dead.split_once('-').unwrap();
    let taken = format!("{}-{started}", std::process::id());
    fs::rename(trash.join(&dead), trash.join(&taken)).unwrap();

    sandbox.set("PAUSE_AT", "");
    let screen = sandbox.open(100, 24);

    screen.wait_for("Recovered from an interrupted session: ");
    assert_eq!(
        recovered(&trash),
        [trash.join(format!("recovered-{taken}"))]
    );
}

#[test]
fn a_session_at_work_is_left_alone_by_another_start() {
    let mut sandbox = Sandbox::new();
    let (_elsewhere, trash) = trash_on_another_disk(&mut sandbox);
    sandbox.write("left/d/z", "z");
    pause_at(&mut sandbox, "/z");
    let first = sandbox.open(100, 24);
    first.wait_for("d/");
    first.press("d");
    first.wait_for("Cancel (n)");
    first.press("y");
    wait_for_the_pause(&sandbox, &first);

    sandbox.set("PAUSE_AT", "");
    let mut second = sandbox.open(100, 24);
    second.wait_for("Scanned in");
    second.press("q");
    second.wait_exit();
    assert!(recovered(&trash).is_empty());
    sandbox.write("pause.go", "");

    first.wait_for("0 diffs");
}

#[test]
fn a_failed_undo_is_forgotten_once_undoing_again_succeeds() {
    if can_mount() {
        passes_as_its_own_root("trash::a_failed_undo_then_done_again");
    }
}

#[test]
#[ignore = "run by a_failed_undo_is_forgotten_once_undoing_again_succeeds"]
fn a_failed_undo_then_done_again() {
    // In doubt, what was set aside stays: the file already put back was saved over since, or what
    // was set aside was edited where it is kept.
    for [is_saved_over, is_edited] in [[false, false], [true, false], [false, true]] {
        let sandbox = Sandbox::new();
        sandbox.write("left/d/a", "n".repeat(2_000_000));
        sandbox.write("left/d/b", "new b");
        fs::create_dir_all(sandbox.path("right")).unwrap();
        mount_small_disk(&sandbox.path("right"));
        let first = sandbox.write("right/d/a", "old a");
        let second = sandbox.write("right/d/b", "old b");
        let trash = sandbox.path("cache/dircmp/trash");
        let mut screen = sandbox.open(200, 24);
        screen.wait_for("d/");
        screen.press(">");
        screen.wait_for("0 diffs");
        // Undone, the first file leaves no room to be copied again.
        fs::hard_link(&first, sandbox.path("right/link")).unwrap();
        sandbox.write("right/filling", vec![0; 1_000_000]);
        pin(&second);
        screen.press("u");
        screen.wait_for("What was there is in ");
        let kept = recovered(&trash);
        assert_eq!(kept.len(), 1);
        let kept = fs::read_dir(&kept[0]).unwrap().next().unwrap().unwrap();
        let kept = kept.path().join("a");
        succeeds(Command::new("umount").arg(&second));
        if is_saved_over {
            fs::write(&first, "saved over").unwrap();
        }
        if is_edited {
            fs::write(&kept, "my edit").unwrap();
        }
        screen.press("\r");

        screen.press("u");
        screen.wait_for("Undone");
        assert_eq!(read(&second), "old b");
        screen.press("q");
        screen.wait_exit();

        let said = screen.text().contains("Kept from an operation that failed");
        let stays = is_saved_over || is_edited;
        assert_eq!(said, stays, "{}", screen.text());
        assert_eq!(recovered(&trash).len(), usize::from(stays));
        if is_edited {
            assert_eq!(read(&kept), "my edit");
        }
    }
}

#[test]
fn undoing_again_names_what_a_failed_undo_left_missing() {
    if can_mount() {
        passes_as_its_own_root("trash::a_failed_undo_with_files_gone_since");
    }
}

#[test]
#[ignore = "run by undoing_again_names_what_a_failed_undo_left_missing"]
fn a_failed_undo_with_files_gone_since() {
    let sandbox = Sandbox::new();
    sandbox.write("left/d/a", "n".repeat(2_000_000));
    sandbox.write("left/d/b", "new b");
    fs::create_dir_all(sandbox.path("right")).unwrap();
    mount_small_disk(&sandbox.path("right"));
    sandbox.write("right/d/a/k", "k");
    let missing = sandbox.write("right/d/a/sub/m", "m");
    let second = sandbox.write("right/d/b", "old b");
    let screen = sandbox.open(200, 24);
    screen.wait_for("d/");
    screen.press(">");
    screen.wait_for("Confirm (y)");
    screen.press("y");
    screen.wait_for("0 diffs");
    // Undone, the folder is back, and leaves no room to copy the file over it again.
    fs::hard_link(sandbox.path("right/d/a"), sandbox.path("right/link")).unwrap();
    sandbox.write("right/filling", vec![0; 1_000_000]);
    pin(&second);
    screen.press("u");
    screen.wait_for("What was there is in ");
    succeeds(Command::new("umount").arg(&second));
    // As a folder partly removed would leave it.
    fs::remove_file(&missing).unwrap();
    screen.press("\r");

    screen.press("u");
    screen.wait_for("Not undone. No longer there: ");
    screen.wait_for("right/d/a/sub/m");
    assert!(!screen.text().contains("Undone"));
}

#[test]
fn a_session_killed_between_two_operations_is_cleaned() {
    let mut sandbox = Sandbox::new();
    let (_elsewhere, trash) = trash_on_another_disk(&mut sandbox);
    sandbox.write("left/gone", "gone");
    sandbox.write("left/kept", "kept");
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("2 diffs");
    screen.press("d");
    screen.wait_for("Cancel (n)");
    screen.press("y");
    screen.wait_for("[1 diff]");
    assert_eq!(fs::read_dir(&trash).unwrap().count(), 1);
    kill(&mut screen);

    let screen = sandbox.open(100, 24);

    screen.wait_for("Scanned in");
    screen.wait_on("the trash to be cleaned", || {
        fs::read_dir(&trash).unwrap().count() == 0
    });
}

fn kill(screen: &mut Screen) {
    let id = screen.process_id().to_string();
    succeeds(Command::new("kill").args(["-KILL", &id]));
    screen.wait_gone(Duration::from_secs(20));
}

#[test]
fn an_undo_stopped_by_a_full_disk_can_be_tried_again() {
    if can_mount() {
        passes_as_its_own_root("trash::an_undo_stopped_by_a_full_disk");
    }
}

#[test]
#[ignore = "run by an_undo_stopped_by_a_full_disk_can_be_tried_again"]
fn an_undo_stopped_by_a_full_disk() {
    let sandbox = Sandbox::new();
    // Where its records go: copies then go straight to their place.
    sandbox.write("data/dircmp/staging", "in the way");
    let cache = sandbox.path("cache/dircmp");
    let mut desk = Desk::with_cache(sandbox, &cache);
    mount_small_disk(&desk.sandbox.path("left"));
    desk.sandbox.write("left/d/a", "a");
    desk.sandbox.write("left/d/z", "z".repeat(3_000_000));
    let before = desk.listing("left");
    desk.run(desk.delete(Side::Left, "d")).unwrap();
    let filling = desk.sandbox.write("left/filling", vec![0; 2_000_000]);

    let refused = message(desk.undo());
    assert!(refused.contains("No space left"), "{refused}");
    fs::remove_file(filling).unwrap();
    assert_eq!(desk.listing("left"), [""; 0]);

    desk.undo().unwrap();
    assert_eq!(desk.listing("left"), before);
}

pub(crate) fn can_unshare(args: &[&str]) -> bool {
    let probe = Command::new("unshare").args(args).arg("true").output();
    let can = probe.is_ok_and(|answer| answer.status.success());
    if !can {
        eprintln!("no user namespace here: nothing was checked");
    }
    can
}

const RENAMED: [&str; 3] = ["--user", "--map-root-user", "--uts"];

// Locks that stay local to a machine show it no more than the dead process here does.
fn on_another_machine(sandbox: &Sandbox) -> Screen {
    let script = r#"hostname elsewhere && exec "$0" left right"#;
    let args = [&RENAMED[..], &["sh", "-c", script, BINARY]].concat();
    sandbox.start("unshare".as_ref(), &args, 100, 24)
}

// Quitting waits for what the start cleans.
fn started_and_quit(mut screen: Screen) {
    screen.wait_for(" diff");
    screen.press("q");
    screen.wait_exit();
}

fn only_entry(folder: &Path) -> PathBuf {
    let mut items = fs::read_dir(folder).unwrap();
    let item = items.next().unwrap().unwrap().path();
    assert!(items.next().is_none());
    item
}

#[test]
fn a_session_is_cleaned_by_the_machine_that_made_it_alone() {
    if !can_unshare(&RENAMED) {
        return;
    }
    for is_busy in [false, true] {
        let mut sandbox = Sandbox::new();
        let (_elsewhere, trash) = trash_on_another_disk(&mut sandbox);
        sandbox.write("left/gone", "gone");
        sandbox.write("left/d/z", "z");
        pause_at(&mut sandbox, "/z");
        let mut screen = sandbox.open(100, 24);
        screen.wait_for("2 diffs");
        screen.press("Gd");
        screen.wait_for("Cancel (n)");
        screen.press("y");
        screen.wait_for("[1 diff]");
        if is_busy {
            screen.press("d");
            screen.wait_for("Cancel (n)");
            screen.press("y");
            wait_for_the_pause(&sandbox, &screen);
        }
        kill(&mut screen);
        sandbox.set("PAUSE_AT", "");
        let session = only_entry(&trash);

        started_and_quit(on_another_machine(&sandbox));

        assert_eq!(only_entry(&trash), session);
        assert_eq!(read(&session.join("1/gone")), "gone");

        started_and_quit(sandbox.open(100, 24));

        assert!(!session.exists());
        assert_eq!(recovered(&trash).len(), usize::from(is_busy));
    }
}

#[test]
fn a_session_that_names_no_machine_is_cleaned_by_any() {
    if !can_unshare(&RENAMED) {
        return;
    }
    let mut sandbox = Sandbox::new();
    let (_elsewhere, trash) = trash_on_another_disk(&mut sandbox);
    sandbox.write("left/gone", "gone");
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("1 diff");
    screen.press("d");
    screen.wait_for("Cancel (n)");
    screen.press("y");
    screen.wait_for("[0 diffs]");
    kill(&mut screen);
    let session = only_entry(&trash);
    // As 1.8.1 named it.
    let name = session.file_name().unwrap().to_str().unwrap();
    let (old, _) = name.rsplit_once('-').unwrap();
    fs::rename(&session, trash.join(old)).unwrap();

    started_and_quit(on_another_machine(&sandbox));

    assert_eq!(fs::read_dir(&trash).unwrap().count(), 0);
}

#[test]
fn a_copy_left_unfinished_is_removed_by_the_machine_that_made_it_alone() {
    if !can_unshare(&RENAMED) {
        return;
    }
    let mut sandbox = Sandbox::new();
    sandbox.write("left/d/z", "z");
    pause_at(&mut sandbox, "/z");
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("d/");
    screen.press(">");
    wait_for_the_pause(&sandbox, &screen);
    kill(&mut screen);
    sandbox.set("PAUSE_AT", "");
    let record = only_entry(&sandbox.path("data/dircmp/staging"));
    let staging = only_entry(&sandbox.path("right"));

    started_and_quit(on_another_machine(&sandbox));

    assert!(record.exists() && staging.exists());

    started_and_quit(sandbox.open(100, 24));

    assert!(!record.exists() && !staging.exists());
}
