use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use dircmp::engine::{Operation, Operations};
use dircmp::model::Status;
use dircmp::side::Side;

use crate::operations::{Desk, message};
use crate::support::{Sandbox, find};

fn swap_for_a_link(desk: &Desk, folder: &str, target: &str) {
    let path = desk.sandbox.path(folder);
    fs::rename(&path, desk.sandbox.path("moved")).unwrap();
    symlink(desk.sandbox.path(target), path).unwrap();
}

fn swap_back(desk: &Desk, folder: &str) {
    let path = desk.sandbox.path(folder);
    fs::remove_file(&path).unwrap();
    fs::rename(desk.sandbox.path("moved"), path).unwrap();
}

fn set_date(path: &Path, date: SystemTime) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(date).unwrap();
}

#[track_caller]
fn refused(said: &str, start: &str, end: &str) {
    assert!(said.starts_with(start) && said.ends_with(end), "{said}");
}

#[test]
fn a_file_is_not_copied_through_a_linked_folder_and_the_link_is_named() {
    let sandbox = Sandbox::new();
    sandbox.write("left/sub/f", "new\n");
    let precious = sandbox.write("outside/f", "precious\n");
    symlink(sandbox.path("outside"), sandbox.path("right/sub")).unwrap();
    let screen = sandbox.open(160, 24);
    screen.wait_for("sub");
    screen.press("zR");
    screen.wait_for(" f ");

    screen.press("j>");

    screen.wait_for("Not copied. It goes through a link");
    let said = screen.text();
    assert!(
        said.lines().any(|line| line.contains("right/sub")),
        "{said}"
    );
    assert_eq!(fs::read_to_string(precious).unwrap(), "precious\n");
}

#[test]
fn no_copy_goes_through_a_link_on_either_side() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/sub/a/b/f", "new");
    desk.sandbox.write("outside/a/b/f", "precious");
    desk.sandbox.write("outside/a/kept", "kept");
    symlink(desk.sandbox.path("outside"), desk.sandbox.path("right/sub")).unwrap();
    let before = desk.listing("outside");

    for path in ["sub/a", "sub/a/b", "sub/a/b/f"] {
        let said = message(desk.run(desk.copy(Side::Left, path)));
        refused(&said, "Not copied. It goes through a link", "right/sub");
    }
    assert_eq!(desk.listing("outside"), before);

    let copy = desk.copy(Side::Left, "sub");
    desk.run(copy).unwrap();
    assert_eq!(desk.listing("outside"), before);
    assert_eq!(desk.listing("right"), desk.listing("left"));

    desk.sandbox.write("left/other/f", "f");
    let copy = desk.copy(Side::Left, "other/f");
    swap_for_a_link(&desk, "left/other", "outside/a/b");
    let said = message(desk.run(copy));
    refused(&said, "Not copied. It goes through a link", "left/other");
    assert!(!desk.sandbox.path("right/other").exists());
}

#[test]
fn a_folder_swapped_for_a_link_after_the_scan_is_not_gone_through() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/sub/g", "new");
    desk.sandbox.write("right/sub/g", "old");
    desk.sandbox.write("right/sub/deep/lone", "lone");
    desk.sandbox.write("outside/g", "precious");
    desk.sandbox.write("outside/deep/lone", "precious");
    let before = desk.listing("outside");
    let copies = ["sub/g", "sub"].map(|path| desk.copy(Side::Left, path));
    let deletions =
        ["sub/g", "sub/deep", "sub/deep/lone"].map(|path| desk.delete(Side::Right, path));
    let clear = desk.copy(Side::Left, "sub/g");
    let lone = desk.delete(Side::Right, "sub");

    swap_for_a_link(&desk, "right/sub", "outside");
    for operation in copies.into_iter().chain(deletions).chain([clear, lone]) {
        message(desk.run(operation));
        assert_eq!(desk.listing("outside"), before);
        assert!(desk.sandbox.path("right/sub").is_symlink());
    }
}

#[test]
fn undo_and_redo_do_not_go_through_a_link_put_there_since() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/sub/g", "new");
    desk.sandbox.write("right/sub/g", "old");
    let copy = desk.copy(Side::Left, "sub/g");
    desk.run(copy).unwrap();
    // The same file, as a stamp would see it.
    let twin = desk.sandbox.write("outside/g", "new");
    let date = fs::metadata(desk.sandbox.path("right/sub/g")).unwrap();
    set_date(&twin, date.modified().unwrap());

    swap_for_a_link(&desk, "right/sub", "outside");
    let said = message(desk.undo());
    refused(&said, "Not undone. It goes through a link", "right/sub");
    assert_eq!(desk.listing("outside"), ["g: new"]);

    swap_back(&desk, "right/sub");
    desk.undo().unwrap();
    assert_eq!(desk.listing("right"), ["sub/", "sub/g: old"]);

    fs::remove_file(twin).unwrap();
    fs::rename(
        desk.sandbox.path("right/sub/g"),
        desk.sandbox.path("outside/g"),
    )
    .unwrap();
    swap_for_a_link(&desk, "right/sub", "outside");
    let said = message(desk.redo());
    refused(&said, "Not redone. It goes through a link", "right/sub");
    assert_eq!(desk.listing("outside"), ["g: old"]);
}

#[test]
fn the_compared_folders_may_be_links_themselves() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/sub/f", "new");
    desk.sandbox.write("right/sub/f", "old");
    for side in ["left", "right"] {
        let real = desk.sandbox.path(&format!("real-{side}"));
        fs::rename(desk.sandbox.path(side), &real).unwrap();
        symlink(real, desk.sandbox.path(side)).unwrap();
    }

    let copy = desk.copy(Side::Left, "sub/f");
    desk.run(copy).unwrap();
    assert_eq!(desk.listing("real-right"), ["sub/", "sub/f: new"]);
    desk.undo().unwrap();
    assert_eq!(desk.listing("real-right"), ["sub/", "sub/f: old"]);
}

#[test]
fn a_file_replaced_by_a_link_while_it_is_open_is_not_written_behind() {
    let sandbox = Sandbox::new();
    sandbox.write("left/f", "one\ntwo\n");
    let right = sandbox.write("right/f", "one\nold\n");
    let twin = sandbox.write("outside/f", "one\nold\n");
    let screen = sandbox.open(160, 24);
    screen.wait_for("1 diff");
    screen.press("\r");
    screen.wait_for("hunk 1 of 1");
    fs::remove_file(&right).unwrap();
    symlink(&twin, &right).unwrap();

    screen.press(">");

    screen.wait_for("Not saved. It leads elsewhere since it was opened");
    assert_eq!(fs::read_to_string(&twin).unwrap(), "one\nold\n");
    assert!(right.is_symlink());
}

#[test]
fn a_file_replaced_by_a_link_is_not_written_behind_after_another_save() {
    let sandbox = Sandbox::new();
    sandbox.write("left/f", "one\n2\n2\n2\n2\n2\n2\n2\n2\nthree\n");
    let right = sandbox.write("right/f", "1\n2\n2\n2\n2\n2\n2\n2\n2\n3\n");
    let screen = sandbox.open(160, 24);
    screen.wait_for("1 diff");
    screen.press("\r");
    screen.wait_for("hunk 1 of 2");
    screen.press(">");
    screen.wait_for("hunk 1 of 1");
    let twin = sandbox.write("outside/f", fs::read_to_string(&right).unwrap());
    fs::remove_file(&right).unwrap();
    symlink(&twin, &right).unwrap();
    let before = fs::read_to_string(&twin).unwrap();

    screen.press("u");
    screen.wait_for("Not undone");
    // Keys pressed until the files are read again do nothing.
    let save_until = |text: &str| {
        screen.wait_on(text, || {
            screen.press(">");
            screen.text().contains(text)
        });
    };
    save_until("Not saved. It leads elsewhere since it was opened");
    assert_eq!(fs::read_to_string(&twin).unwrap(), before);

    screen.press("r");
    save_until(" identical");
    assert!(right.is_symlink());
}

#[test]
fn a_file_opened_below_a_folder_made_a_link_is_not_written() {
    for swapped in ["left", "right"] {
        let sandbox = Sandbox::new();
        sandbox.write("left/d/f", "one\ntwo\n");
        sandbox.write("right/d/f", "one\nold\n");
        let screen = sandbox.open(160, 24);
        screen.wait_for("1 diff");
        screen.press("zR");
        screen.wait_until("both files", |screen| {
            screen.contents().matches("8 B").count() == 4
        });
        let folder = sandbox.path(&format!("{swapped}/d"));
        fs::rename(&folder, sandbox.path("outside")).unwrap();
        symlink(sandbox.path("outside"), &folder).unwrap();
        let before = fs::read_to_string(sandbox.path("outside/f")).unwrap();
        screen.press("j\r");
        screen.wait_for("hunk 1 of 1");

        screen.press(">");

        screen.wait_for("Not saved. It goes through a link");
        let after = fs::read_to_string(sandbox.path("outside/f")).unwrap();
        assert_eq!(after, before);
    }
}

#[test]
fn a_file_opened_through_a_link_is_written_behind_it() {
    let sandbox = Sandbox::new();
    let left = sandbox.write("left/f", "one\ntwo\n");
    let twin = sandbox.write("outside/f", "one\nold\n");
    let right = sandbox.path("right/f");
    symlink(&twin, &right).unwrap();
    let screen = sandbox.open_with(&["left/f", "right/f"], 100, 24);
    screen.wait_for("hunk 1 of 1");

    screen.press(">");

    screen.wait_for(" identical");
    assert_eq!(fs::read(&twin).unwrap(), fs::read(left).unwrap());
    assert!(right.is_symlink());
}

#[test]
fn what_changed_since_the_comparison_is_neither_overwritten_nor_deleted() {
    type Change = fn(&Path);
    let changes: [(&str, Change); 6] = [
        ("d/f", |right| {
            let edited = right.join("d/f");
            fs::write(&edited, "OLD").unwrap();
            set_date(&edited, SystemTime::UNIX_EPOCH);
        }),
        ("d/f", |right| {
            let edited = right.join("d/f");
            let date = fs::metadata(&edited).unwrap().modified().unwrap();
            fs::write(&edited, "later work").unwrap();
            set_date(&edited, date);
        }),
        ("d/f", |right| {
            fs::write(right.join("d/f"), "later work").unwrap()
        }),
        ("d/new", |right| {
            fs::write(right.join("d/new"), "later work").unwrap()
        }),
        ("d/f", |right| {
            fs::remove_file(right.join("d/f")).unwrap();
            fs::create_dir(right.join("d/f")).unwrap();
            fs::write(right.join("d/f/inside"), "later work").unwrap();
        }),
        ("d/f", |right| {
            fs::remove_file(right.join("d/f")).unwrap();
            symlink("elsewhere", right.join("d/f")).unwrap();
        }),
    ];
    for (path, change) in changes {
        let mut desk = Desk::new();
        desk.sandbox.write("left/d/f", "new");
        desk.sandbox.write("left/d/new", "new");
        desk.sandbox.write("right/d/f", "old");
        let copies = [path, "d"].map(|path| desk.copy(Side::Left, path));
        change(&desk.sandbox.path("right"));
        let before = desk.listing("right");

        for copy in copies {
            let said = message(desk.run(copy));
            let start = "Not copied. It changed since the comparison, refresh first";
            refused(&said, start, &format!("right/{path}"));
            assert_eq!(desk.listing("right"), before);
        }
    }

    let mut desk = Desk::new();
    desk.sandbox.write("right/lone/f", "f");
    let clear = desk.copy_of_the_empty_side(Side::Right, "lone");
    desk.sandbox.write("right/lone/later", "later work");
    let before = desk.listing("right");
    let said = message(desk.run(clear));
    let start = "Not deleted. It changed since the comparison, refresh first";
    refused(&said, start, "right/lone/later");
    assert_eq!(desk.listing("right"), before);
}

#[test]
fn a_file_gone_from_the_source_since_the_comparison_takes_no_other_with_it() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/d/a", "new");
    let gone = desk.sandbox.write("left/d/shared", "same");
    desk.sandbox.write("right/d/a", "old");
    desk.sandbox.write("right/d/shared", "same");
    desk.sandbox.write("right/d/extra", "extra");
    let copy = desk.copy(Side::Left, "d");
    fs::remove_file(gone).unwrap();
    fs::remove_file(desk.sandbox.path("right/d/extra")).unwrap();
    let before = desk.listing("right");

    let said = message(desk.run(copy));

    let start = "Not copied. It changed since the comparison, refresh first";
    refused(&said, start, "left/d/shared");
    assert_eq!(desk.listing("right"), before);
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn the_folder_that_refuses_is_the_one_named() {
    let mut desk = Desk::new();
    desk.sandbox.write("left/shut/f", "new");
    let shut = desk.sandbox.path("right/shut");
    fs::create_dir(&shut).unwrap();
    desk.sandbox.write("right/d/a", "a");
    let locked = desk.sandbox.write("right/d/locked/b", "b");
    let locked = locked.parent().unwrap();
    chmod(&shut, 0o555);
    chmod(locked, 0o000);
    if fs::read_dir(locked).is_ok() {
        return;
    }

    let said = message(desk.run(desk.copy(Side::Left, "shut/f")));
    refused(&said, "Not copied. Permission denied", "right/shut");
    let deletions = [
        desk.delete(Side::Right, "d"),
        desk.copy_of_the_empty_side(Side::Right, "d"),
    ];
    let said = deletions.map(|operation| message(desk.run(operation)));
    chmod(locked, 0o755);
    chmod(&shut, 0o755);

    for said in said {
        refused(&said, "Not deleted. Permission denied", "right/d/locked");
    }
    assert_eq!(
        desk.listing("right"),
        ["d/", "d/a: a", "d/locked/", "d/locked/b: b", "shut/"]
    );
}

#[test]
fn followed_links_are_gone_through_and_the_rows_become_identical() {
    let mut desk = Desk::new();
    desk.follow_links = true;
    desk.sandbox.write("left/sub/f", "new");
    desk.sandbox.write("left/sub/added", "added");
    desk.sandbox.write("left/file", "new");
    desk.sandbox.write("outside/f", "old");
    desk.sandbox.write("outside/extra", "extra");
    desk.sandbox.write("behind", "old");
    desk.sandbox.write("elsewhere/x/y", "y");
    symlink("../outside", desk.sandbox.path("right/sub")).unwrap();
    symlink("../behind", desk.sandbox.path("right/file")).unwrap();
    symlink("../elsewhere", desk.sandbox.path("left/only")).unwrap();
    let before = desk.listing("outside");

    for path in ["sub/f", "sub", "file", "only"] {
        let copy = desk.copy(Side::Left, path);
        desk.run(copy).unwrap();
        let comparison = desk.compare();
        let id = Desk::node(&comparison, Side::Right, path);
        assert_eq!(comparison.status(id), Status::Identical, "{path}");
    }

    assert_eq!(desk.listing("outside"), ["added: added", "f: new"]);
    assert_eq!(
        fs::read_to_string(desk.sandbox.path("behind")).unwrap(),
        "new"
    );
    assert_eq!(
        desk.listing("right"),
        [
            "file -> ../behind",
            "only/",
            "only/x/",
            "only/x/y: y",
            "sub -> ../outside"
        ]
    );
    for _ in 0..4 {
        desk.undo().unwrap();
    }
    assert_eq!(desk.listing("outside"), before);
    assert_eq!(
        desk.listing("right"),
        ["file -> ../behind", "sub -> ../outside"]
    );
}

#[test]
fn deleting_a_followed_link_leaves_what_it_leads_to() {
    let mut desk = Desk::new();
    desk.follow_links = true;
    desk.sandbox.write("left/kept", "kept");
    desk.sandbox.write("outside/f", "precious");
    symlink("../outside", desk.sandbox.path("right/sub")).unwrap();
    symlink("../outside/f", desk.sandbox.path("right/file")).unwrap();

    let delete = desk.delete(Side::Right, "sub");
    desk.run(delete).unwrap();
    let clear = desk.copy_of_the_empty_side(Side::Right, "file");
    desk.run(clear).unwrap();

    assert!(desk.listing("right").is_empty());
    assert_eq!(desk.listing("outside"), ["f: precious"]);
}

const LINKED: [(&str, &[(&str, &str)]); 6] = [
    ("an empty folder", &[("ln", "outside/empty")]),
    ("a folder of empty folders", &[("ln", "outside/hollow")]),
    ("a folder with files", &[("ln", "outside/full")]),
    (
        "one folder several times",
        &[
            ("ln", "outside/full"),
            ("two", "outside/full"),
            ("three", "outside/empty"),
            ("four", "outside/empty"),
        ],
    ),
    ("a file", &[("ln", "outside/full/f")]),
    ("nothing", &[("ln", "outside/missing")]),
];

fn desk_with_links(side: Side, links: &[(&str, &str)], follow_links: bool) -> Desk {
    let mut desk = Desk::new();
    desk.follow_links = follow_links;
    for folder in ["outside/empty", "outside/hollow/one/deep"] {
        fs::create_dir_all(desk.sandbox.path(folder)).unwrap();
    }
    desk.sandbox.write("outside/full/f", "precious");
    desk.sandbox.write("outside/full/sub/g", "precious");
    desk.sandbox.write(&format!("{}/d/a", side.label()), "a");
    for (name, target) in links {
        let link = desk.sandbox.path(&format!("{}/d/{name}", side.label()));
        symlink(desk.sandbox.path(target), link).unwrap();
    }
    let other = side.other().label();
    desk.sandbox.write(&format!("{other}/d/b"), "b");
    desk
}

#[test]
fn removing_a_link_or_the_folder_holding_it_takes_only_the_link_and_can_be_undone() {
    let sides = Side::ALL.into_iter().flat_map(|side| {
        [true, false]
            .into_iter()
            .flat_map(move |follow| LINKED.map(|(what, links)| (side, follow, what, links)))
    });
    for (side, follow, what, links) in sides {
        for doing in ["deleting it", "deleting its folder", "copying over it"] {
            let case = format!("{doing}, to {what}, on the {}, {follow}", side.label());
            let mut desk = desk_with_links(side, links, follow);
            let listing = |desk: &Desk| (desk.listing(side.label()), desk.listing("outside"));
            let (before, outside) = listing(&desk);
            let (operation, gone, after) = match doing {
                "deleting it" => {
                    let kept = |line: &&String| !line.starts_with("d/ln ");
                    let after = before.iter().filter(kept).cloned().collect();
                    (desk.delete(side, "d/ln"), 1, after)
                }
                "deleting its folder" => (desk.delete(side, "d"), links.len() + 1, Vec::new()),
                _ => {
                    let after = ["d/", "d/b: b"].map(str::to_owned).to_vec();
                    (desk.copy(side.other(), "d"), links.len() + 1, after)
                }
            };

            let announced = operation.removes().unwrap().files as usize;
            assert_eq!(announced, gone, "{case}");
            assert_eq!(desk.run(operation), Ok(()), "{case}");
            assert_eq!(listing(&desk), (after.clone(), outside.clone()), "{case}");
            assert_eq!(desk.undo(), Ok(()), "{case}");
            assert_eq!(listing(&desk), (before, outside.clone()), "{case}");
            assert_eq!(desk.redo(), Ok(()), "{case}");
            assert_eq!(listing(&desk), (after, outside), "{case}");
        }
    }
}

#[test]
fn what_is_added_beside_a_followed_link_or_behind_a_merged_one_is_not_removed() {
    for (_, links) in LINKED {
        let mut desk = desk_with_links(Side::Right, links, true);
        let operations = [desk.delete(Side::Right, "d"), desk.copy(Side::Left, "d")];
        desk.sandbox.write("right/d/added", "work");
        let before = desk.listing("right");
        for operation in operations {
            let said = message(desk.run(operation));
            assert!(said.contains("It changed since the comparison"), "{said}");
            assert!(said.ends_with("added"), "{said}");
        }
        assert_eq!(desk.listing("right"), before);
    }

    for folder in ["empty", "hollow", "full"] {
        let target = format!("outside/{folder}");
        let mut desk = desk_with_links(Side::Right, &[("ln", &target)], true);
        desk.sandbox.write("left/d/ln/new", "new");
        let copy = desk.copy(Side::Left, "d");
        desk.sandbox.write(&format!("{target}/added"), "work");
        let before = desk.listing("outside");
        let said = message(desk.run(copy));
        assert!(said.contains("It changed since the comparison"), "{said}");
        assert_eq!(desk.listing("outside"), before);
    }
}

#[test]
fn a_followed_link_to_an_empty_folder_goes_with_the_folder_deleted_on_screen() {
    let sandbox = Sandbox::new();
    sandbox.write("right/d/a", "a");
    fs::create_dir(sandbox.path("outside")).unwrap();
    symlink(sandbox.path("outside"), sandbox.path("right/d/ln")).unwrap();
    let screen = sandbox.open_with(&["--follow-symlinks", "left", "right"], 100, 24);
    screen.wait_for("d/");

    screen.press("Ld");
    screen.wait_for("2 files will go with it");
    screen.press("y");

    screen.wait_on("the folder to go", || !sandbox.path("right/d").exists());
    assert!(sandbox.path("outside").is_dir());
}

#[test]
fn a_followed_link_that_leads_elsewhere_since_is_not_gone_through() {
    let mut desk = Desk::new();
    desk.follow_links = true;
    desk.sandbox.write("left/sub/f", "new");
    desk.sandbox.write("left/file", "new");
    desk.sandbox.write("outside/f", "old");
    desk.sandbox.write("other/f", "old");
    let links = [
        ("right/sub", "outside", "other"),
        ("right/file", "outside/f", "other/f"),
    ];
    for (link, target, _) in links {
        symlink(desk.sandbox.path(target), desk.sandbox.path(link)).unwrap();
    }
    let copies = ["sub/f", "sub", "file"].map(|path| desk.copy(Side::Left, path));
    let deletions = ["sub", "file"].map(|path| desk.delete(Side::Right, path));
    for (link, _, target) in links {
        fs::remove_file(desk.sandbox.path(link)).unwrap();
        symlink(desk.sandbox.path(target), desk.sandbox.path(link)).unwrap();
    }

    for operation in copies.into_iter().chain(deletions) {
        let said = message(desk.run(operation));
        assert!(said.contains("It changed since the comparison"), "{said}");
    }
    for (link, _, _) in links {
        assert!(desk.sandbox.path(link).is_symlink());
    }
    assert_eq!(desk.listing("other"), ["f: old"]);
    assert_eq!(desk.listing("outside"), ["f: old"]);
}

#[test]
fn a_file_behind_a_followed_link_edited_since_is_not_overwritten() {
    let mut desk = Desk::new();
    desk.follow_links = true;
    desk.sandbox.write("left/file", "new");
    let behind = desk.sandbox.write("behind", "old");
    symlink(&behind, desk.sandbox.path("right/file")).unwrap();
    let copy = desk.copy(Side::Left, "file");
    fs::write(&behind, "later work").unwrap();

    let said = message(desk.run(copy));

    let start = "Not copied. It changed since the comparison, refresh first";
    refused(&said, start, "right/file");
    assert_eq!(fs::read_to_string(behind).unwrap(), "later work");
}

#[test]
fn two_followed_links_to_one_folder_are_not_both_written_through() {
    let mut desk = Desk::new();
    desk.follow_links = true;
    desk.sandbox.write("left/d/one/f", "one");
    desk.sandbox.write("left/d/two/f", "two");
    desk.sandbox.write("outside/f", "old");
    fs::create_dir(desk.sandbox.path("right/d")).unwrap();
    for link in ["right/d/one", "right/d/two"] {
        symlink(desk.sandbox.path("outside"), desk.sandbox.path(link)).unwrap();
    }

    let copy = desk.copy(Side::Left, "d");
    let said = message(desk.run(copy));

    refused(&said, "Not copied. Another link leads there too", "two/f");
    assert_eq!(desk.listing("outside"), ["f: old"]);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_folder_swapped_for_a_link_during_the_copies_never_lets_them_out() {
    use std::sync::atomic::{AtomicBool, Ordering};

    use rustix::fs::{CWD, RenameFlags, renameat_with};

    // In memory on Linux: a disk that syncs each copy holds the renames back too.
    let folder = match cfg!(target_os = "linux") {
        true => tempfile::tempdir_in("/dev/shm"),
        false => tempfile::tempdir(),
    };
    let mut desk = Desk::on(Sandbox::within(folder.unwrap()));
    desk.sandbox.write("left/sub/g", "new");
    desk.sandbox.write("right/sub/g", "old");
    let precious = desk.sandbox.write("outside/g", "old");
    let date = fs::metadata(desk.sandbox.path("right/sub/g")).unwrap();
    set_date(&precious, date.modified().unwrap());
    let link = desk.sandbox.path("link");
    symlink(desk.sandbox.path("outside"), &link).unwrap();
    let copy = desk.copy(Side::Left, "sub/g");
    let sub = desk.sandbox.path("right/sub");
    let over = AtomicBool::new(false);
    let (mut copied, mut refused, mut said) = (0, 0, String::new());

    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !over.load(Ordering::Relaxed) {
                for _ in 0..2 {
                    renameat_with(CWD, &sub, CWD, &link, RenameFlags::EXCHANGE).unwrap();
                }
            }
        });
        let deadline = Instant::now() + Duration::from_secs(120);
        while Instant::now() < deadline {
            let ran = desk.run(copy.clone());
            if ran.is_err() {
                said = message(ran);
                refused += 1;
                std::thread::yield_now();
            } else if (0..10_000).any(|_| desk.undo().is_ok()) {
                copied += 1;
            } else {
                break;
            }
            if copied >= 20 && refused >= 200 {
                break;
            }
        }
        over.store(true, Ordering::Relaxed);
    });

    assert!(
        copied >= 20 && refused >= 200,
        "{copied}, {refused}, {said}"
    );
    assert_eq!(desk.listing("outside"), ["g: old"]);
    assert_eq!(desk.listing("right"), ["sub/", "sub/g: old"]);
}

fn a_dead_process() -> u32 {
    let mut child = std::process::Command::new("true").spawn().unwrap();
    child.wait().unwrap();
    child.id()
}

#[test]
fn only_what_a_dead_session_noted_is_removed_from_the_folders() {
    let sandbox = Sandbox::new();
    let (dead, living) = (a_dead_process(), std::os::unix::process::parent_id());
    let note = |name: &str, folder: &Path| {
        let above = folder.parent().unwrap().canonicalize().unwrap();
        let folder = above.join(folder.file_name().unwrap());
        sandbox.write(
            &format!("data/dircmp/staging/{name}"),
            folder.to_str().unwrap(),
        )
    };
    let left = |name: &str| {
        let file = sandbox.write(&format!("right/.dircmp-{name}/0/f"), "f");
        chmod(file.parent().unwrap(), 0o555);
        sandbox.path(&format!("right/.dircmp-{name}"))
    };
    let noted = left(&format!("{dead}-1-0"));
    let record = note(&format!("{dead}-1-0"), &noted);
    let unnoted = left(&format!("{dead}-1-1"));
    let in_use = left(&format!("{living}-1-0"));
    note(&format!("{living}-1-0"), &in_use);
    let precious = sandbox.write("outside/f", "precious");
    note(&format!("{dead}-1-2"), precious.parent().unwrap());
    let swapped = sandbox.path(&format!("right/.dircmp-{dead}-1-3"));
    symlink(precious.parent().unwrap(), &swapped).unwrap();
    note(&format!("{dead}-1-3"), &swapped);

    let mut screen = sandbox.open(100, 24);
    screen.wait_for(&format!("-{dead}-1-1"));
    screen.wait_on("the note gone", || !record.exists());
    let shown = screen.text();
    assert!(!shown.contains(&format!("-{dead}-1-0")), "{shown}");
    screen.press("q");
    screen.wait_exit();

    assert!(!noted.exists());
    assert!(unnoted.join("0/f").exists() && in_use.join("0/f").exists());
    assert!(precious.exists() && swapped.is_symlink());
}

#[test]
fn a_copy_killed_halfway_is_cleaned_up_by_the_next_start() {
    let sandbox = Sandbox::new();
    let huge = sandbox.write("left/d/huge", "");
    let file = fs::File::options().write(true).open(huge).unwrap();
    file.set_len(200_000_000_000).unwrap();
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("d/");
    let left_behind = || {
        let mut names = fs::read_dir(sandbox.path("right")).unwrap();
        names.next().is_some()
    };

    screen.press(">");
    screen.wait_on("the copy to start", left_behind);
    let process = screen.process_id().to_string();
    let killed = std::process::Command::new("kill")
        .args(["-9", &process])
        .status();
    assert!(killed.unwrap().success());
    screen.wait_exit();
    assert!(left_behind());
    file.set_len(0).unwrap();

    let screen = sandbox.open(100, 24);
    screen.wait_until("the folder on its own", |shown| find(shown, "d/").is_some());
    screen.wait_on("the leftover gone", || !left_behind());
    let notes = fs::read_dir(sandbox.path("data/dircmp/staging")).unwrap();
    assert_eq!(notes.count(), 0);
}

#[test]
fn a_followed_link_made_a_folder_and_refreshed_is_copied_into() {
    let mut desk = Desk::new();
    desk.follow_links = true;
    desk.sandbox.write("left/sub/f", "new");
    desk.sandbox.write("outside/f", "old");
    symlink("../outside", desk.sandbox.path("right/sub")).unwrap();
    let mut comparison = desk.compare();
    fs::remove_file(desk.sandbox.path("right/sub")).unwrap();
    desk.sandbox.write("right/sub/f", "older");
    desk.refresh(&mut comparison, Side::Left, "sub");

    let id = Desk::node(&comparison, Side::Left, "sub/f");
    let copy = Operation::copy(&comparison, id, Side::Right).unwrap();
    desk.run(copy).unwrap();

    assert_eq!(desk.listing("right"), ["sub/", "sub/f: new"]);
}

#[test]
fn a_followed_link_into_the_copied_side_is_not_written_through() {
    for target in ["left", "left/d/inner"] {
        let mut desk = Desk::new();
        desk.follow_links = true;
        desk.sandbox.write("left/d/a", "a");
        desk.sandbox.write("left/d/inner/b", "b");
        desk.sandbox.write("left/kept", "precious");
        symlink(desk.sandbox.path(target), desk.sandbox.path("right/d")).unwrap();
        let before = desk.listing("left");

        let said = message(desk.run(desk.copy(Side::Left, "d")));

        assert!(said.contains("inside the other"), "{said}");
        assert_eq!(desk.listing("left"), before);
    }
}

#[test]
fn a_followed_link_to_where_the_copy_is_prepared_does_not_copy_the_copy() {
    let mut desk = Desk::new();
    desk.follow_links = true;
    desk.sandbox.write("left/d/a", "a");
    desk.sandbox.write("right/kept", "kept");
    symlink(desk.sandbox.path("right"), desk.sandbox.path("left/d/x")).unwrap();

    let copy = desk.copy(Side::Left, "d");
    desk.run(copy).unwrap();

    assert_eq!(
        desk.listing("right"),
        ["d/", "d/a: a", "d/x/", "d/x/kept: kept", "kept: kept"]
    );
}

#[test]
fn what_an_earlier_session_with_the_same_process_id_left_is_removed() {
    let sandbox = Sandbox::new();
    let name = format!("{}-1-0", std::process::id());
    let left = sandbox.path(&format!("right/.dircmp-{name}"));
    sandbox.write(&format!("right/.dircmp-{name}/0/f"), "f");
    sandbox.write(&format!("data/staging/{name}"), left.to_str().unwrap());

    drop(Operations::start(
        sandbox.path("cache"),
        &sandbox.path("data"),
    ));

    assert!(!left.exists());
}
