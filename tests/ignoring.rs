use dircmp::settings::{Edit, PairFile, Paths};
use dircmp::side::Sides;

use crate::support::Sandbox;

fn listed(sandbox: &Sandbox, options: &[&str]) -> Vec<String> {
    let diff = ["diff", "--format=json", "left", "right"];
    let answer = sandbox.answer(&[&diff, options].concat());
    assert_eq!((answer.code, answer.errors.as_str()), (Some(0), ""));
    let entries: Vec<serde_json::Value> = serde_json::from_str(&answer.out).unwrap();
    let path = |entry: &serde_json::Value| {
        let path = entry["path"].as_str().unwrap();
        path.replace(std::path::MAIN_SEPARATOR, "/")
    };
    let mut paths: Vec<String> = entries.iter().map(path).collect();
    paths.sort();
    paths
}

fn plant(paths: &[&str]) -> Sandbox {
    let sandbox = Sandbox::new();
    for path in paths {
        sandbox.write(&format!("left/{path}"), "x");
    }
    sandbox
}

#[test]
fn no_ignore_shows_everything() {
    let mut paths = [
        ".DS_Store",
        ".git/HEAD",
        "node_modules/x",
        "seen",
        "sub/node_modules/y",
        "sub/seen",
    ];
    let sandbox = plant(&paths);
    assert_eq!(listed(&sandbox, &[]), ["seen", "sub/seen"]);

    paths.sort_unstable();
    assert_eq!(listed(&sandbox, &["--no-ignore"]), paths);
    assert_eq!(
        listed(&sandbox, &["--no-ignore", "--ignore", "seen"]),
        paths
    );
    sandbox.write("data/dircmp/ignore", "seen\n");
    assert_eq!(listed(&sandbox, &["--no-ignore"]), paths);
}

#[test]
fn patterns_hide_what_git_would() {
    let sandbox = plant(&[
        "a.log",
        "keep.log",
        "sub/a.log",
        "anchored",
        "sub/anchored",
        "only/f",
        "sub/only",
        #[cfg(unix)]
        "trail ",
        "#hash",
        "!bang",
        "deep/x/y/z.tmp",
        "deep/x/y/z",
        "kids/a",
        "kids/keep",
        "shut/keep",
        "seen",
    ]);
    sandbox.write(
        "data/dircmp/ignore",
        "# a note\n*.log\n!keep.log\n/anchored\nonly/\ntrail\\ \n\\#hash\n\\!bang\ndeep/**/*.tmp\r\n\
         kids/*\n!kids/keep\nshut/\n!shut/keep\n",
    );
    assert_eq!(
        listed(&sandbox, &[]),
        [
            "deep/x/y/z",
            "keep.log",
            "kids/keep",
            "seen",
            "sub/anchored",
            "sub/only"
        ]
    );
    assert_eq!(
        listed(
            &sandbox,
            &["--ignore", "sub", "--ignore=!keep.log", "--ignore=s*n"]
        ),
        ["deep/x/y/z", "keep.log", "kids/keep"]
    );
}

#[test]
fn braces_in_a_pattern_stand_for_themselves() {
    let sandbox = plant(&["a", "b", "x{1}", "x1", "{a,b}", "{c}"]);
    assert_eq!(
        listed(&sandbox, &["--ignore={a,b}", "--ignore=x{1}"]),
        ["a", "b", "x1", "{c}"]
    );
    sandbox.write("data/dircmp/ignore", "[{]c}\n");
    assert_eq!(
        listed(&sandbox, &["--ignore=\\{a,b}"]),
        ["a", "b", "x1", "x{1}"]
    );
}

#[test]
fn byte_order_marks_do_not_lose_the_patterns_they_precede() {
    let sandbox = plant(&["a", "b", "c", "d"]);
    sandbox.write("data/dircmp/ignore", b"\xef\xbb\xbfa\r\n\xef\xbb\xbfb\r\n");
    assert_eq!(listed(&sandbox, &[]), ["c", "d"]);
    let roots = [sandbox.path("left"), sandbox.path("right")];
    let pair = PairFile::new(
        &Paths {
            config: sandbox.path("config/dircmp"),
            data: sandbox.path("data/dircmp"),
            cache: sandbox.path("cache/dircmp"),
        },
        Sides::new(&roots[0], &roots[1]),
    );
    pair.edit(Edit::Add("c")).unwrap();
    let mut pairs = std::fs::read_dir(sandbox.path("data/dircmp/pairs")).unwrap();
    let file = pairs.next().unwrap().unwrap().path();
    std::fs::write(&file, b"\xef\xbb\xbfc\n").unwrap();
    assert_eq!(listed(&sandbox, &[]), ["d"]);
}

#[cfg(target_os = "linux")]
#[test]
fn patterns_are_case_sensitive() {
    let sandbox = plant(&["README", "Readme", "readme", "Build/out"]);
    let options = ["--ignore=readme", "--ignore=build/"];
    assert_eq!(
        listed(&sandbox, &options),
        ["Build/out", "README", "Readme"]
    );
}

#[cfg(unix)]
#[test]
fn an_ignored_folder_is_never_read() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = plant(&["node_modules/x", "seen"]);
    let folder = sandbox.path("left/node_modules");
    let set = |mode| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode));
    set(0o000).unwrap();
    assert_eq!(listed(&sandbox, &[]), ["seen"]);
    set(0o700).unwrap();
}
