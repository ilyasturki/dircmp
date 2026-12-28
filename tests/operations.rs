use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

#[cfg(unix)]
use dircmp::engine::refresh;
use dircmp::engine::{
    Matcher, Operation, Operations, Outcome, Request, ScanOptions, Setting, Stop, Task, run,
};
use dircmp::model::{CompareOptions, Comparison, NodeId, Root};
use dircmp::side::{Side, Sides};

#[cfg(target_os = "linux")]
use crate::support::{BINARY, as_its_own_root, passes_as_its_own_root};
use crate::support::{Sandbox, find};

pub struct Desk {
    pub sandbox: Sandbox,
    operations: Operations,
    ignore: Arc<Matcher>,
    pub follow_links: bool,
}

impl Desk {
    pub fn new() -> Self {
        Self::on(Sandbox::new())
    }

    pub fn on(sandbox: Sandbox) -> Self {
        let cache = sandbox.path("cache/dircmp");
        Self::with_cache(sandbox, &cache)
    }

    pub fn with_cache(sandbox: Sandbox, cache: &Path) -> Self {
        Self {
            operations: Operations::start(cache.to_owned(), &sandbox.path("data/dircmp")),
            ignore: Arc::new(Matcher::new(["node_modules", ".git"])),
            follow_links: false,
            sandbox,
        }
    }

    #[cfg(target_os = "linux")]
    pub fn close(self) -> Sandbox {
        drop(self.operations);
        self.sandbox
    }

    pub fn compare(&self) -> Comparison {
        run(&self.request(), &Task::default()).unwrap()
    }

    #[cfg(unix)]
    pub fn refresh(&self, comparison: &mut Comparison, side: Side, path: &str) {
        let scope = comparison
            .scope(Self::node(comparison, side, path))
            .unwrap();
        let patch = refresh(&self.request(), scope, &Task::default()).unwrap();
        comparison.apply(patch).unwrap();
    }

    fn request(&self) -> Request {
        Request {
            roots: Sides::from_fn(|side| {
                Arc::new(Root {
                    path: self.sandbox.path(side.label()),
                    ..Root::default()
                })
            }),
            scan: ScanOptions {
                ignore: self.ignore.clone(),
                follow_links: self.follow_links,
            },
            pairs: Vec::new(),
            compare: CompareOptions {
                dates: false,
                contents: true,
            },
        }
    }

    pub fn node(comparison: &Comparison, side: Side, path: &str) -> NodeId {
        let entry = comparison.tree(side).find(Path::new(path)).unwrap();
        comparison.node_of(side, entry)
    }

    pub fn copy(&self, from: Side, path: &str) -> Operation {
        let comparison = self.compare();
        let id = Self::node(&comparison, from, path);
        Operation::copy(&comparison, id, from.other()).unwrap()
    }

    #[cfg(unix)]
    pub fn copy_of_the_empty_side(&self, present: Side, path: &str) -> Operation {
        let comparison = self.compare();
        let id = Self::node(&comparison, present, path);
        Operation::copy(&comparison, id, present).unwrap()
    }

    pub fn delete(&self, side: Side, path: &str) -> Operation {
        let comparison = self.compare();
        Operation::delete(&comparison, Self::node(&comparison, side, path), side).unwrap()
    }

    pub fn run(&mut self, operation: Operation) -> Result<(), Stop> {
        let setting = Setting {
            ignore: self.ignore.clone(),
            pairs: Vec::new(),
        };
        self.operations.run(operation, setting);
        self.outcome().result
    }

    pub fn undo(&mut self) -> Result<(), Stop> {
        self.operations.undo();
        self.outcome().result
    }

    pub fn redo(&mut self) -> Result<(), Stop> {
        self.operations.redo();
        self.outcome().result
    }

    fn outcome(&mut self) -> Outcome {
        self.operations.wait().unwrap()
    }

    pub fn listing(&self, folder: &str) -> Vec<String> {
        let root = self.sandbox.path(folder);
        let mut found = Vec::new();
        let mut pending = vec![root.clone()];
        while let Some(folder) = pending.pop() {
            for item in fs::read_dir(folder).unwrap() {
                let path = item.unwrap().path();
                let kind = path.symlink_metadata().unwrap().file_type();
                let name: Vec<_> = path
                    .strip_prefix(&root)
                    .unwrap()
                    .iter()
                    .map(|part| part.to_string_lossy())
                    .collect();
                let name = name.join("/");
                found.push(if kind.is_dir() {
                    pending.push(path);
                    format!("{name}/")
                } else if kind.is_symlink() {
                    format!("{name} -> {}", path.read_link().unwrap().display())
                } else {
                    format!("{name}: {}", fs::read_to_string(path).unwrap())
                });
            }
        }
        found.sort();
        found
    }
}

pub fn message(result: Result<(), Stop>) -> String {
    match result {
        Err(Stop::Failed(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn an_old_date() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(1_577_934_245_678)
}

fn set_date(path: &Path, date: SystemTime) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(date).unwrap();
}

#[test]
fn a_file_is_copied_then_undone_then_redone_on_screen() {
    let sandbox = Sandbox::new();
    set_date(&sandbox.write("left/a.txt", "left\n"), an_old_date());
    let right = sandbox.write("right/a.txt", "right side\n");
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("1 diff");

    screen.press(">");
    screen.wait_until("no difference left", |shown| {
        find(shown, "1 diff").is_none()
    });
    assert_eq!(fs::read_to_string(&right).unwrap(), "left\n");
    assert_eq!(
        fs::metadata(&right).unwrap().modified().unwrap(),
        an_old_date()
    );

    screen.press("u");
    screen.wait_for("1 diff");
    assert_eq!(fs::read_to_string(&right).unwrap(), "right side\n");

    screen.press("U");
    screen.wait_until("no difference left", |shown| {
        find(shown, "1 diff").is_none()
    });
    assert_eq!(fs::read_to_string(&right).unwrap(), "left\n");

    screen.press("q");
    assert_eq!(screen.wait_exit().exit_code(), 0);
    assert_eq!(
        fs::read_dir(sandbox.path("cache/dircmp/trash"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn copying_the_empty_side_of_a_row_deletes_the_other_and_undo_brings_it_back() {
    let sandbox = Sandbox::new();
    sandbox.write("left/kept.txt", "same\n");
    sandbox.write("right/kept.txt", "same\n");
    let lone = sandbox.write("right/lone.txt", "only here\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("lone.txt");

    screen.press("G>");
    screen.wait_until("the row gone", |shown| find(shown, "lone.txt").is_none());
    assert!(!lone.exists());

    screen.press("u");
    screen.wait_for("lone.txt");
    assert_eq!(fs::read_to_string(&lone).unwrap(), "only here\n");
    screen.press("u");
    screen.wait_for("Nothing to undo");
}

#[test]
fn undo_after_a_swap_puts_the_file_back_in_the_folder_it_left() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "only left\n");
    sandbox.write("left/kept.txt", "same\n");
    sandbox.write("right/kept.txt", "same\n");
    let lone = sandbox.write("right/lone.txt", "only here\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("lone.txt");
    screen.press("G>");
    screen.wait_until("the row gone", |shown| find(shown, "lone.txt").is_none());

    screen.press("zs");
    screen.wait_until("the folders swapped", |shown| {
        find(shown, "a.txt").is_some_and(|(_, column)| column >= 50)
    });
    screen.press("u");
    screen.wait_for("lone.txt");

    assert_eq!(fs::read_to_string(&lone).unwrap(), "only here\n");
    assert!(!sandbox.path("left/lone.txt").exists());
}

#[test]
fn a_source_that_vanished_is_said_in_one_line_and_its_row_goes() {
    let sandbox = Sandbox::new();
    let gone = sandbox.write("left/gone.txt", "left\n");
    sandbox.write("left/stays.txt", "left\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("gone.txt");
    fs::remove_file(gone).unwrap();

    screen.press(">");
    screen.wait_for("Not copied. No longer there");
    screen.wait_until("the row gone", |shown| {
        !shown
            .contents()
            .lines()
            .take(20)
            .any(|line| line.contains("gone.txt"))
    });
    screen.wait_for("stays.txt");
}

#[cfg(unix)]
#[test]
fn a_copy_that_fails_leaves_the_destination_as_it_was() {
    use std::os::unix::fs::PermissionsExt;

    let mut desk = Desk::new();
    desk.sandbox.write("left/d/a.txt", "new\n");
    let locked = desk.sandbox.write("left/d/locked.txt", "secret\n");
    desk.sandbox.write("right/d/a.txt", "old\n");
    desk.sandbox.write("right/d/precious.txt", "precious\n");
    let copy = desk.copy(Side::Left, "d");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&locked).is_ok() {
        return;
    }
    let before = desk.listing("right");

    let refusal = message(desk.run(copy));

    assert!(
        refusal.contains("Permission denied") && refusal.contains("locked.txt"),
        "{refusal}"
    );
    assert_eq!(desk.listing("right"), before);
    assert_eq!(message(desk.undo()), "Nothing to undo");
}

#[cfg(unix)]
#[test]
fn a_copy_refused_halfway_puts_back_what_it_had_already_replaced() {
    use std::os::unix::fs::PermissionsExt;

    let mut desk = Desk::new();
    for side in ["left", "right"] {
        desk.sandbox.write(&format!("{side}/d/a/one.txt"), side);
        desk.sandbox.write(&format!("{side}/d/b/two.txt"), side);
    }
    let before = desk.listing("right");
    let shut = desk.sandbox.path("right/d/b");
    let copy = desk.copy(Side::Left, "d");
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::write(shut.join("probe"), "").is_ok() {
        return;
    }

    let refusal = message(desk.run(copy));

    assert!(
        refusal.starts_with("Not copied. Permission denied"),
        "{refusal}"
    );
    assert_eq!(desk.listing("right"), before);
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn copying_a_folder_says_what_goes_and_never_touches_ignored_entries() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/d/a.txt", "new\n");
    desk.sandbox.write("left/d/sub/b.txt", "b\n");
    desk.sandbox.write("right/d/a.txt", "old\n");
    desk.sandbox.write("right/d/extra.txt", "extra\n");
    desk.sandbox.write("right/d/old/deep.txt", "deep\n");
    desk.sandbox
        .write("right/d/old/mid/node_modules/kept.js", "kept\n");
    desk.sandbox.write("right/d/.git/HEAD", "main\n");
    let before = desk.listing("right");

    let copy = desk.copy(Side::Left, "d");
    let removal = copy.removes().unwrap().clone();
    assert_eq!(
        (removal.files, removal.path),
        (2, desk.sandbox.path("right/d"))
    );
    desk.run(copy).unwrap();

    let after = [
        "d/",
        "d/.git/",
        "d/.git/HEAD: main\n",
        "d/a.txt: new\n",
        "d/old/",
        "d/old/mid/",
        "d/old/mid/node_modules/",
        "d/old/mid/node_modules/kept.js: kept\n",
        "d/sub/",
        "d/sub/b.txt: b\n",
    ];
    assert_eq!(desk.listing("right"), after);
    desk.undo().unwrap();
    assert_eq!(desk.listing("right"), before);
    desk.redo().unwrap();
    assert_eq!(desk.listing("right"), after);
}

#[test]
fn files_that_appeared_since_the_confirmation_are_not_removed() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/d/a.txt", "new\n");
    desk.sandbox.write("right/d/a.txt", "old\n");
    let copy = desk.copy(Side::Left, "d");
    let delete = desk.delete(Side::Right, "d");
    assert!(copy.removes().is_none());
    desk.sandbox.write("right/d/appeared.txt", "work\n");
    let before = desk.listing("right");

    let changed = "It changed since the comparison, refresh first";
    for operation in [copy, delete] {
        let refusal = message(desk.run(operation));
        assert!(refusal.contains(changed), "{refusal}");
        assert!(refusal.ends_with("appeared.txt"), "{refusal}");
    }
    assert_eq!(desk.listing("right"), before);
}

#[test]
fn a_file_over_a_folder_of_the_same_name_asks_first_both_ways() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/x", "file\n");
    desk.sandbox.write("right/x/one.txt", "1\n");
    desk.sandbox.write("right/x/two.txt", "2\n");
    let before = Side::ALL.map(|side| desk.listing(side.label()));

    let over_folder = desk.copy(Side::Left, "x");
    assert_eq!(over_folder.removes().unwrap().files, 2);
    let over_file = desk.copy(Side::Right, "x");
    assert_eq!(over_file.removes().unwrap().files, 1);

    desk.run(over_folder).unwrap();
    assert_eq!(desk.listing("right"), ["x: file\n"]);
    desk.undo().unwrap();
    desk.run(over_file).unwrap();
    assert_eq!(desk.listing("left"), before[1]);
    desk.undo().unwrap();
    assert_eq!(Side::ALL.map(|side| desk.listing(side.label())), before);
}

#[test]
fn undo_and_redo_refuse_to_overwrite_later_work() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/a.txt", "left\n");
    let right = desk.sandbox.write("right/a.txt", "right\n");
    let copy = desk.copy(Side::Left, "a.txt");
    desk.run(copy).unwrap();
    fs::write(&right, "precious new work\n").unwrap();

    let refusal = message(desk.undo());
    assert!(
        refusal.starts_with("Not undone. It changed since"),
        "{refusal}"
    );
    assert_eq!(fs::read_to_string(&right).unwrap(), "precious new work\n");

    let mut desk = Desk::new();
    let left = desk.sandbox.write("left/a.txt", "left\n");
    let delete = desk.delete(Side::Left, "a.txt");
    desk.run(delete).unwrap();
    fs::write(&left, "recreated\n").unwrap();
    assert!(message(desk.undo()).contains("It changed since"));
    assert_eq!(fs::read_to_string(&left).unwrap(), "recreated\n");
    fs::remove_file(&left).unwrap();
    desk.undo().unwrap();
    fs::write(&left, "edited after the undo\n").unwrap();
    assert!(message(desk.redo()).starts_with("Not redone. It changed since"));
    assert_eq!(
        fs::read_to_string(&left).unwrap(),
        "edited after the undo\n"
    );
}

#[test]
fn redo_gives_back_the_copy_even_when_its_source_is_gone() {
    let mut desk = Desk::new();
    let left = desk.sandbox.write("left/a.txt", "left\n");
    desk.sandbox.write("right/a.txt", "right\n");
    let copy = desk.copy(Side::Left, "a.txt");
    desk.run(copy).unwrap();
    desk.undo().unwrap();
    fs::remove_file(left).unwrap();

    desk.redo().unwrap();

    assert_eq!(desk.listing("right"), ["a.txt: left\n"]);
}

#[cfg(unix)]
#[test]
fn links_are_copied_as_links_and_a_link_in_the_way_is_replaced_itself() {
    use std::os::unix::fs::symlink;

    let mut desk = Desk::new();
    fs::create_dir(desk.sandbox.path("outside")).unwrap();
    symlink(desk.sandbox.path("nowhere"), desk.sandbox.path("left/link")).unwrap();
    desk.sandbox.write("left/file", "inside\n");
    symlink(
        desk.sandbox.path("outside/victim"),
        desk.sandbox.path("right/file"),
    )
    .unwrap();
    symlink("old-target", desk.sandbox.path("right/link")).unwrap();
    desk.sandbox.write("left/d/real", "real\n");
    symlink("real", desk.sandbox.path("left/d/link")).unwrap();

    for name in ["link", "file", "d"] {
        let copy = desk.copy(Side::Left, name);
        desk.run(copy).unwrap();
    }

    assert_eq!(desk.listing("right"), desk.listing("left"));
    assert!(desk.listing("outside").is_empty());
}

#[cfg(unix)]
#[test]
fn a_saved_hunk_keeps_the_executable_bit_and_is_undone_like_the_rest() {
    use dircmp::diff::Splice;
    use std::os::unix::fs::{PermissionsExt, symlink};

    let mut desk = Desk::new();
    let script = desk.sandbox.write("right/run.sh", "old\n");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let link = desk.sandbox.path("right/link.sh");
    symlink("run.sh", &link).unwrap();
    let mode = || fs::metadata(&script).unwrap().permissions().mode() & 0o777;

    let source = desk.sandbox.path("source");
    let write = |expected: &str, content: &str| {
        fs::write(&source, content).unwrap();
        let splice = Splice {
            at: 0..expected.len(),
            source: Arc::new(content.into()),
            from: 0..content.len(),
        };
        let expected = Arc::new(expected.into());
        Operation::write(
            None,
            Sides::new(source.clone(), link.clone()),
            Side::Right,
            script.canonicalize().unwrap(),
            expected,
            splice,
        )
    };
    desk.run(write("old\n", "new\n")).unwrap();
    assert_eq!(
        (fs::read_to_string(&script).unwrap(), mode()),
        ("new\n".into(), 0o755)
    );
    assert!(link.is_symlink());

    assert!(message(desk.run(write("old\n", "newer\n"))).contains("It changed on disk"));
    desk.undo().unwrap();
    assert_eq!(
        (fs::read_to_string(&script).unwrap(), mode()),
        ("old\n".into(), 0o755)
    );
}

#[test]
fn undoing_a_copy_removes_the_folders_it_had_to_make() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/a/b/c.txt", "deep\n");
    let copy = desk.copy(Side::Left, "a/b/c.txt");

    desk.run(copy).unwrap();
    assert_eq!(desk.listing("right"), ["a/", "a/b/", "a/b/c.txt: deep\n"]);
    desk.undo().unwrap();
    assert!(desk.listing("right").is_empty());
}

#[test]
fn a_delete_is_redone_and_a_new_action_leaves_nothing_to_redo() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/a", "a\n");
    desk.sandbox.write("left/b", "b\n");
    assert_eq!(message(desk.redo()), "Nothing to redo");

    let delete = desk.delete(Side::Left, "a");
    desk.run(delete).unwrap();
    desk.undo().unwrap();
    desk.redo().unwrap();
    assert_eq!(desk.listing("left"), ["b: b\n"]);

    desk.undo().unwrap();
    let delete = desk.delete(Side::Left, "b");
    desk.run(delete).unwrap();
    assert_eq!(message(desk.redo()), "Nothing to redo");
    assert_eq!(desk.listing("left"), ["a: a\n"]);
}

#[test]
fn files_of_one_name_come_back_each_to_its_folder_even_once_that_folder_is_gone() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/p/x", "p\n");
    desk.sandbox.write("left/q/x", "q\n");
    for path in ["p/x", "q/x"] {
        let delete = desk.delete(Side::Left, path);
        desk.run(delete).unwrap();
    }
    fs::remove_dir(desk.sandbox.path("left/p")).unwrap();

    desk.undo().unwrap();
    desk.undo().unwrap();

    assert_eq!(desk.listing("left"), ["p/", "p/x: p\n", "q/", "q/x: q\n"]);
}

#[test]
fn fifty_actions_are_undone_and_no_more() {
    let mut desk = Desk::new();
    for index in 0..52 {
        desk.sandbox.write(&format!("left/{index:02}.txt"), "x\n");
    }
    for index in 0..52 {
        let delete = desk.delete(Side::Left, &format!("{index:02}.txt"));
        desk.run(delete).unwrap();
    }
    for _ in 0..50 {
        desk.undo().unwrap();
    }
    assert_eq!(message(desk.undo()), "Nothing to undo");
    assert_eq!(desk.listing("left").first().unwrap(), "02.txt: x\n");
}

#[cfg(target_os = "linux")]
#[test]
fn deleting_and_undoing_work_when_the_trash_is_on_another_disk() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    let elsewhere = tempfile::tempdir_in("/dev/shm").unwrap();
    let sandbox = Sandbox::new();
    let device = |path: &Path| fs::metadata(path).unwrap().dev();
    assert_ne!(device(elsewhere.path()), device(&sandbox.path("left")));
    let mut desk = Desk::with_cache(sandbox, elsewhere.path());
    let file = desk.sandbox.write("left/d/sub/a.sh", "a\n");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    set_date(&file, an_old_date());
    symlink("sub/a.sh", desk.sandbox.path("left/d/link")).unwrap();
    let before = desk.listing("left");

    let delete = desk.delete(Side::Left, "d");
    desk.run(delete).unwrap();
    assert!(desk.listing("left").is_empty());
    desk.undo().unwrap();

    assert_eq!(desk.listing("left"), before);
    let found = fs::metadata(&file).unwrap();
    assert_eq!(found.modified().unwrap(), an_old_date());
    assert_eq!(found.permissions().mode() & 0o777, 0o755);
}

#[cfg(target_os = "linux")]
#[test]
fn a_socket_or_a_pipe_stops_a_move_to_another_disk_before_anything_moves() {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::net::UnixListener;

    let elsewhere = tempfile::tempdir_in("/dev/shm").unwrap();
    let mut desk = Desk::with_cache(Sandbox::new(), elsewhere.path());
    desk.sandbox.write("left/d/a", "new");
    let kept = desk.sandbox.write("right/d/a", "old");
    desk.sandbox.write("right/d/z/b", "b");
    let pipe = desk.sandbox.path("right/d/z/pipe");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    desk.sandbox.write("left/e/a", "a");
    let _socket = UnixListener::bind(desk.sandbox.path("left/e/socket")).unwrap();
    let inode = fs::metadata(&kept).unwrap().ino();
    let refused = |result, entry: &str| {
        let refused = message(result);
        assert!(refused.contains("another disk"), "{refused}");
        assert!(refused.ends_with(entry), "{refused}");
    };

    refused(desk.run(desk.copy(Side::Left, "d")), "right/d/z/pipe");
    assert_eq!(fs::metadata(&kept).unwrap().ino(), inode);
    assert_eq!(fs::read_to_string(&kept).unwrap(), "old");
    assert!(desk.sandbox.path("right/d/z/b").is_file());

    refused(desk.run(desk.delete(Side::Left, "e")), "left/e/socket");
    assert!(desk.sandbox.path("left/e/a").is_file());
    assert_eq!(message(desk.undo()), "Nothing to undo");
}

#[cfg(unix)]
#[test]
fn trash_left_by_a_dead_session_goes_and_a_living_one_stays() {
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    let sandbox = Sandbox::new();
    let parent = std::os::unix::process::parent_id();
    let orphan = sandbox.write(&format!("cache/dircmp/trash/{dead}-1700000000000/1/a"), "");
    let living = sandbox.write(
        &format!("cache/dircmp/trash/{parent}-1700000000000/1/a"),
        "",
    );
    let cache = sandbox.path("cache/dircmp");
    let mut desk = Desk::with_cache(sandbox, &cache);
    desk.sandbox.write("left/a.txt", "a\n");

    let delete = desk.delete(Side::Left, "a.txt");
    desk.run(delete).unwrap();

    assert!(!orphan.exists());
    assert!(living.exists());
}

#[test]
fn a_folder_is_never_copied_into_itself() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a/b/file.txt", "x\n");
    fs::create_dir(sandbox.path("left/a/inner")).unwrap();
    let screen = sandbox.open_with(&["left", "left/a/inner"], 100, 24);
    screen.wait_for("a/");

    screen.press(">");

    screen.wait_for("Not copied. One side is inside the other");
    assert_eq!(
        fs::read_dir(sandbox.path("left/a/inner")).unwrap().count(),
        0
    );
}

#[test]
fn quitting_during_a_copy_finishes_it_first() {
    let sandbox = Sandbox::new();
    let source = sandbox.write("left/big", "");
    fs::File::options()
        .write(true)
        .open(source)
        .unwrap()
        .set_len(200_000_000)
        .unwrap();
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("big");

    screen.press(">q");

    assert_eq!(screen.wait_exit().exit_code(), 0);
    let names: Vec<_> = fs::read_dir(sandbox.path("right"))
        .unwrap()
        .map(|item| item.unwrap().file_name())
        .collect();
    assert_eq!(names, ["big"]);
    assert_eq!(
        fs::metadata(sandbox.path("right/big")).unwrap().len(),
        200_000_000
    );
}

// macOS and Windows disks ignore case unless told otherwise.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_name_held_in_another_case_is_not_overwritten() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/a", "lower");
    desk.sandbox.write("right/A", "upper");
    let refused = message(desk.run(desk.copy(Side::Left, "a")));
    assert!(refused.contains("differs only by case"), "{refused}");
    assert_eq!(desk.listing("right"), ["A: upper"]);
}

// A tmpfs that folds case, mounted by a test run again as the root of its own user namespace.
#[cfg(target_os = "linux")]
const FOLDING: [&str; 5] = ["-t", "tmpfs", "-o", "casefold", "tmpfs"];

#[cfg(target_os = "linux")]
#[test]
fn a_disk_that_ignores_case_never_gets_one_name_for_two() {
    let probe = as_its_own_root("mount".as_ref())
        .args(FOLDING)
        .arg("/tmp")
        .output();
    if !probe.is_ok_and(|answer| answer.status.success()) {
        eprintln!("no case-folding tmpfs here: nothing was checked");
        return;
    }
    passes_as_its_own_root("operations::on_a_disk_that_ignores_case");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "run by a_disk_that_ignores_case_never_gets_one_name_for_two"]
fn on_a_disk_that_ignores_case() {
    let succeeds = |program: &str, args: &[&str], folder: &Path| {
        let mut command = std::process::Command::new(program);
        assert!(command.args(args).arg(folder).status().unwrap().success());
    };
    let mut desk = Desk::new();
    let right = desk.sandbox.path("right");
    succeeds("mount", &FOLDING, &right);
    succeeds("chattr", &["+F"], &right);
    desk.sandbox.write("left/new/A", "upper");
    desk.sandbox.write("left/new/a", "lower");
    let refused = |result| {
        let refused = message(result);
        assert!(refused.contains("differs only by case"), "{refused}");
    };

    refused(desk.run(desk.copy(Side::Left, "new")));
    assert_eq!(desk.listing("right"), [""; 0]);

    desk.sandbox.write("right/new/kept", "kept");
    refused(desk.run(desk.copy(Side::Left, "new")));
    assert_eq!(desk.listing("right"), ["new/", "new/kept: kept"]);

    desk.sandbox.write("right/new/A", "upper");
    let held = ["new/", "new/A: upper", "new/kept: kept"];
    refused(desk.run(desk.copy(Side::Left, "new/a")));
    assert_eq!(desk.listing("right"), held);
    refused(desk.run(desk.copy(Side::Left, "new")));
    assert_eq!(desk.listing("right"), held);

    desk.sandbox.write("left/b", "lower");
    desk.sandbox.write("right/B", "upper");
    let screen = desk.sandbox.open(100, 24);
    screen.wait_for("b ");
    // The row shows its new size once it has been read again.
    desk.sandbox.write("left/b", "a longer lower");
    screen.press("G>");
    screen.wait_for("differs only by case");
    screen.wait_for("14 B");
    let shown = screen.text();
    let right_panel: Vec<&str> = shown
        .lines()
        .filter_map(|line| line.get(line.rfind("┃┃")?..))
        .collect();
    assert!(
        !right_panel.iter().any(|line| line.contains(" b ")),
        "{shown}"
    );
}

// The copy is held on its way, as long as the line takes to show.
#[cfg(target_os = "linux")]
#[test]
fn a_long_copy_says_that_it_runs() {
    let mut sandbox = Sandbox::new();
    crate::trash::pause_at(&mut sandbox, "/held");
    sandbox.write("left/folder/held", "x");
    let screen = sandbox.open(100, 24);
    screen.wait_for("folder/");

    screen.press(">");
    crate::trash::wait_for_the_pause(&sandbox, &screen);
    screen.wait_for("Copying folder/…");
    sandbox.write("pause.go", "");
    screen.wait_until("the copy done and the line gone", |shown| {
        find(shown, "[0 diffs]").is_some() && find(shown, "Copying").is_none()
    });
}

#[cfg(windows)]
#[test]
fn a_read_only_folder_is_deleted_and_leaves_the_trash_with_it() {
    let mut desk = Desk::new();
    desk.sandbox.write("right/d/sub/f", "f");
    let folder = desk.sandbox.path("right/d/sub");
    let mut permissions = std::fs::metadata(&folder).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&folder, permissions).unwrap();

    let delete = desk.delete(Side::Right, "d");
    desk.run(delete).unwrap();
    assert!(desk.listing("right").is_empty());
    desk.undo().unwrap();
    assert_eq!(desk.listing("right"), ["d/", "d/sub/", "d/sub/f: f"]);
    desk.redo().unwrap();
    let Desk {
        sandbox,
        operations,
        ..
    } = desk;
    drop(operations);
    let trash = std::fs::read_dir(sandbox.path("cache/dircmp/trash")).unwrap();
    assert_eq!(trash.count(), 0);
}

#[cfg(windows)]
#[test]
fn a_linked_folder_is_not_gone_through() {
    use std::os::windows::fs::symlink_dir;

    let mut desk = Desk::new();
    desk.sandbox.write("left/linked/f", "new");
    desk.sandbox.write("left/swapped/f", "new");
    desk.sandbox.write("right/swapped/f", "old");
    desk.sandbox.write("outside/f", "precious");
    let outside = desk.sandbox.path("outside");
    // Windows gives this right to developers and administrators only.
    if symlink_dir(&outside, desk.sandbox.path("right/linked")).is_err() {
        return;
    }
    let operations = [
        desk.copy(Side::Left, "linked/f"),
        desk.copy(Side::Left, "swapped/f"),
        desk.delete(Side::Right, "swapped/f"),
    ];
    let swapped = desk.sandbox.path("right/swapped");
    std::fs::rename(&swapped, desk.sandbox.path("aside")).unwrap();
    symlink_dir(&outside, swapped).unwrap();

    for operation in operations {
        let said = message(desk.run(operation));
        assert!(said.contains("It goes through a link"), "{said}");
    }
    assert_eq!(desk.listing("outside"), ["f: precious"]);
}

#[cfg(target_os = "linux")]
#[test]
fn neither_the_editor_nor_the_diff_command_opens_while_files_are_written() {
    let mut sandbox = Sandbox::new();
    let opened = sandbox.path("opened");
    let program = sandbox.script("program", &format!("echo ran >> '{}'", opened.display()));
    sandbox.set("EDITOR", program.to_str().unwrap());
    sandbox.write(
        "config/dircmp/config.json",
        format!(r#"{{"diffCommand": "{}"}}"#, program.display()),
    );
    sandbox.write("left/d/z", "z\n");
    sandbox.write("left/f", "new\n");
    sandbox.write("right/f", "old\n");
    crate::trash::pause_at(&mut sandbox, "/z");
    let screen = sandbox.open(100, 24);
    screen.wait_for("2 diffs");
    screen.press(">");
    crate::trash::wait_for_the_pause(&sandbox, &screen);
    let refused = "Not opened: a file operation is still running";
    let ran = || {
        fs::read_to_string(&opened)
            .unwrap_or_default()
            .lines()
            .count()
    };

    // The editor, then the diff command, from the folders.
    for keys in ["Ge", "\r"] {
        screen.press(keys);
        screen.wait_for(refused);
        screen.wait_until("the message to go", |shown| find(shown, refused).is_none());
    }

    assert_eq!(ran(), 0);
    sandbox.write("pause.go", "");
    screen.wait_for("[1 diff]");
    screen.press("Ge");
    screen.wait_on("the editor to run", || ran() == 1);
}

#[cfg(target_os = "linux")]
#[test]
fn the_editor_does_not_open_from_a_file_while_files_are_written() {
    let mut sandbox = Sandbox::new();
    let opened = sandbox.path("opened");
    let program = sandbox.script("program", &format!("echo ran >> '{}'", opened.display()));
    sandbox.set("EDITOR", program.to_str().unwrap());
    sandbox.write("left/d/z", "z\n");
    sandbox.write("left/f", "new line\n");
    sandbox.write("right/f", "old line\n");
    crate::trash::pause_at(&mut sandbox, "/z");
    let screen = sandbox.open(100, 24);
    screen.wait_for("2 diffs");
    screen.press(">");
    crate::trash::wait_for_the_pause(&sandbox, &screen);
    screen.press("G\r");
    screen.wait_for("old line");

    screen.press("e");

    screen.wait_for("Not opened: a file operation is still running");
    assert!(!opened.exists());
    sandbox.write("pause.go", "");
    screen.press("q");
    screen.wait_for("[1 diff]");
    screen.press("\r");
    screen.wait_for("old line");
    screen.press("e");
    screen.wait_on("the editor to run", || opened.exists());
}

// Root of a user namespace with several owners, to give files away without sudo.
#[cfg(target_os = "linux")]
const MANY_OWNERS: [&str; 3] = ["--user", "--map-root-user", "--map-auto"];

// AppArmor can let the namespace be made and refuse its powers, as on an Ubuntu runner.
#[cfg(target_os = "linux")]
fn can_give_away() -> bool {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("given");
    fs::write(&file, "").unwrap();
    let probe = std::process::Command::new("unshare")
        .args(MANY_OWNERS)
        .args(["chown", "1000:1000"])
        .arg(file)
        .output();
    let can = probe.is_ok_and(|answer| answer.status.success());
    if !can {
        eprintln!("no user namespace with several owners here: nothing was checked");
    }
    can
}

#[cfg(target_os = "linux")]
fn as_root_of_many(program: &str, argument: &str, file: &Path) {
    let mut command = std::process::Command::new("unshare");
    command
        .args(MANY_OWNERS)
        .args([program, argument])
        .arg(file);
    assert!(command.status().unwrap().success(), "{command:?}");
}

#[cfg(target_os = "linux")]
fn given_away(file: &Path, mode: u32) {
    as_root_of_many("chown", "1000:1000", file);
    // After the owner, whose change clears setuid and setgid.
    as_root_of_many("chmod", &format!("{mode:o}"), file);
}

#[cfg(target_os = "linux")]
fn rights(file: &Path) -> Option<(u32, u32, u32)> {
    use std::os::unix::fs::MetadataExt;

    let found = fs::metadata(file).ok()?;
    Some((found.uid(), found.gid(), found.mode() & 0o7777))
}

#[cfg(target_os = "linux")]
#[test]
fn a_hunk_copied_into_a_file_keeps_its_owner_and_group() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    if !can_give_away() {
        return;
    }
    // With sudo the owner is kept, without it the group alone can be.
    let cases: [(u32, &[&str]); 2] = [
        (0o6754, &[]),
        (
            0o664,
            &["setpriv", "--bounding-set=-chown", "--groups=1000"],
        ),
    ];
    for (mode, without_sudo) in cases {
        let sandbox = Sandbox::new();
        sandbox.write("left/f", "new line\n");
        let target = sandbox.write("right/f", "old line\n");
        given_away(&target, mode);
        let before = fs::metadata(&target).unwrap();
        let args = [&MANY_OWNERS[..], without_sudo, &[BINARY, "left", "right"]].concat();
        let screen = sandbox.start("unshare".as_ref(), &args, 100, 24);
        screen.wait_for("1 diff");
        screen.press("\r");
        screen.wait_for("old line");

        screen.press(">");

        screen.wait_on("the hunk to be written", || {
            fs::read_to_string(&target).is_ok_and(|text| text == "new line\n")
        });
        let after = fs::metadata(&target).unwrap();
        let own = fs::metadata(sandbox.path("left/f")).unwrap().uid();
        let owner = if without_sudo.is_empty() {
            before.uid()
        } else {
            own
        };
        assert_eq!(
            (after.uid(), after.gid(), after.permissions().mode()),
            (owner, before.gid(), before.permissions().mode())
        );
        assert_ne!(before.uid(), own);
    }
}

// Undo and redo copy back from the trash, on another disk.
#[cfg(target_os = "linux")]
#[test]
fn a_hunk_copied_into_a_file_leaves_no_setuid_or_setgid_to_another_owner_or_group() {
    if !can_give_away() {
        return;
    }
    // With sudo the owner is kept, without it the group alone can be, when it is one's own.
    let sudo: &[&str] = &[];
    let member: &[&str] = &["setpriv", "--bounding-set=-chown", "--groups=1000"];
    let stranger: &[&str] = &["setpriv", "--bounding-set=-chown", "--clear-groups"];
    for (mode, run_as, left_mode) in [
        (0o6754, sudo, 0o6754),
        (0o6754, member, 0o2754),
        (0o4664, member, 0o664),
        (0o2664, stranger, 0o664),
    ] {
        let elsewhere = tempfile::tempdir_in("/dev/shm").unwrap();
        let mut sandbox = Sandbox::new();
        sandbox.set("XDG_CACHE_HOME", elsewhere.path().to_str().unwrap());
        let source = sandbox.write("left/f", "new line\n");
        let target = sandbox.write("right/f", "old line\n");
        given_away(&target, mode);
        let (own, own_group, _) = rights(&source).unwrap();
        let (other, other_group, _) = rights(&target).unwrap();
        assert_ne!(own, other);
        let expected = if run_as == sudo {
            (other, other_group, left_mode)
        } else if run_as == member {
            (own, other_group, left_mode)
        } else {
            (own, own_group, left_mode)
        };
        let args = [&MANY_OWNERS[..], run_as, &[BINARY, "left", "right"]].concat();
        let screen = sandbox.start("unshare".as_ref(), &args, 100, 24);
        screen.wait_for("1 diff");
        screen.press("\r");
        screen.wait_for("old line");

        for (key, content) in [
            (">", "new line\n"),
            ("u", "old line\n"),
            ("U", "new line\n"),
        ] {
            screen.press(key);

            screen.wait_on("the file to be written", || {
                fs::read_to_string(&target).is_ok_and(|text| text == content)
            });
            assert_eq!(rights(&target), Some(expected), "{mode:o} {run_as:?} {key}");
            if key == ">" {
                screen.press("q");
                screen.wait_for("identical");
            }
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_folder_deleted_to_another_disk_comes_back_with_its_owner_and_group() {
    if !can_give_away() {
        return;
    }
    let elsewhere = tempfile::tempdir_in("/dev/shm").unwrap();
    let mut sandbox = Sandbox::new();
    sandbox.set("XDG_CACHE_HOME", elsewhere.path().to_str().unwrap());
    sandbox.write("left/same", "same");
    sandbox.write("right/same", "same");
    let file = sandbox.write("left/d/tool", "tool");
    let folder = sandbox.path("left/d");
    given_away(&file, 0o6754);
    given_away(&folder, 0o2775);
    let before = (rights(&folder), rights(&file));
    let args = [&MANY_OWNERS[..], &[BINARY, "left", "right"]].concat();
    let screen = sandbox.start("unshare".as_ref(), &args, 100, 24);
    screen.wait_for("1 diff");
    screen.press("d");
    screen.wait_for("Cancel (n)");
    screen.press("y");
    screen.wait_on("the folder to go", || !folder.exists());

    screen.press("u");

    screen.wait_on("the folder to come back as it was", || {
        (rights(&folder), rights(&file)) == before
    });
    // Or the sandbox could not be removed.
    as_root_of_many("chown", "0:0", &folder);
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_copied_whole_never_becomes_setuid_to_another_than_its_owner() {
    if !can_give_away() {
        return;
    }
    let sandbox = Sandbox::new();
    sandbox.write("right/same", "same");
    sandbox.write("left/same", "same");
    let theirs = sandbox.write("left/theirs", "theirs");
    given_away(&theirs, 0o6754);
    let mine = sandbox.write("left/mine", "mine");
    as_root_of_many("chmod", "6754", &mine);
    let (own, group, _) = rights(&mine).unwrap();
    let args = [&MANY_OWNERS[..], &[BINARY, "left", "right"]].concat();
    let screen = sandbox.start("unshare".as_ref(), &args, 100, 24);
    screen.wait_for("2 diffs");

    for (keys, name, mode) in [("", "mine", 0o6754), ("G", "theirs", 0o754)] {
        screen.press(keys);
        screen.press(">");

        let copy = sandbox.path(&format!("right/{name}"));
        screen.wait_on("the copy, with its permissions", || {
            rights(&copy) == Some((own, group, mode))
        });
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_delete_cut_halfway_leaves_the_folder_that_stayed_its_group() {
    const MOUNTING: [&str; 4] = ["--user", "--map-root-user", "--map-auto", "--mount"];
    if !crate::trash::can_unshare(&MOUNTING) {
        return;
    }
    let elsewhere = tempfile::tempdir_in("/dev/shm").unwrap();
    let mut sandbox = Sandbox::new();
    sandbox.set("XDG_CACHE_HOME", elsewhere.path().to_str().unwrap());
    sandbox.write("left/same", "same");
    sandbox.write("right/same", "same");
    let gone = sandbox.write("left/d/a", "a");
    let pinned = sandbox.write("left/d/m", "m");
    let folder = sandbox.path("left/d");
    as_root_of_many("chgrp", "1000", &folder);
    as_root_of_many("chmod", "2775", &folder);
    let before = rights(&folder);
    // A mount of its own: the file can be read, not removed.
    let pinning = r#"mount --bind "$0" "$0" && exec "$@""#;
    let without_sudo = ["setpriv", "--bounding-set=-chown", "--clear-groups"];
    let args = [
        &MOUNTING[..],
        &["sh", "-c", pinning, pinned.to_str().unwrap()],
        &without_sudo,
        &[BINARY, "left", "right"],
    ]
    .concat();
    let screen = sandbox.start("unshare".as_ref(), &args, 100, 24);
    screen.wait_for("2 diffs");
    screen.press("d");
    screen.wait_for("Cancel (n)");

    screen.press("y");

    screen.wait_for("Not deleted");
    assert_eq!((rights(&folder), gone.exists()), (before, true));
}
