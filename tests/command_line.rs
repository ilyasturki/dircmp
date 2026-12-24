use crate::support::Sandbox;

#[test]
fn check_and_diff_report_what_differs() {
    let sandbox = Sandbox::new();
    sandbox.write("left/same.txt", "same\n");
    sandbox.write("right/same.txt", "same\n");

    let check = sandbox.run(&["check", "left", "right"]);
    assert_eq!(check.status.code(), Some(0), "{check:?}");

    sandbox.write("left/changed.txt", "one\n");
    sandbox.write("right/changed.txt", "two\n");
    sandbox.write("left/folder/only.txt", "left\n");

    let check = sandbox.run(&["check", "left", "right"]);
    assert_eq!(check.status.code(), Some(1), "{check:?}");

    let diff = sandbox.run(&["diff", "left", "right"]);
    let listed = String::from_utf8(diff.stdout).unwrap();
    assert!(listed.contains("changed.txt"), "{listed}");
    assert!(listed.contains("folder"), "{listed}");
    assert!(!listed.contains("same.txt"), "{listed}");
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
