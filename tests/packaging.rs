#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::support::Sandbox;

const REPOSITORY: &str = env!("CARGO_MANIFEST_DIR");

// Node takes execve where it has it; taking it away gives the path older Node and Windows run.
const STARTERS: [&[&str]; 2] = [
    &[],
    &["--import", "data:text/javascript,delete process.execve"],
];

fn platform_binary() -> String {
    let system = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let processor = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    format!("dircmp-{system}-{processor}")
}

fn installed(sandbox: &Sandbox) -> PathBuf {
    let starter = std::fs::read(Path::new(REPOSITORY).join("bin/dircmp.js")).unwrap();
    sandbox.write("package/package.json", r#"{"type":"module"}"#);
    sandbox.write("package/bin/dircmp.js", starter)
}

fn stand_in(sandbox: &Sandbox, script: &str) {
    let path = sandbox.write(
        &format!("package/bin/{}", platform_binary()),
        format!("#!/bin/sh\n{script}\n"),
    );
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn node(starter: &Path, options: &[&str], args: &[&str]) -> Output {
    Command::new("node")
        .args(options)
        .arg(starter)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn npm_dircmp_passes_arguments_and_exit_code_through() {
    let sandbox = Sandbox::new();
    let starter = installed(&sandbox);
    stand_in(&sandbox, r#"printf '[%s]' "$@"; exit 3"#);
    for options in STARTERS {
        let output = node(&starter, options, &["a b", "", "--ignore=*.log", "é"]);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "[a b][][--ignore=*.log][é]"
        );
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    }
}

#[test]
fn npm_dircmp_ends_by_the_signal_that_ended_the_binary() {
    let sandbox = Sandbox::new();
    let starter = installed(&sandbox);
    stand_in(&sandbox, "kill -TERM $$");
    for options in STARTERS {
        assert_eq!(node(&starter, options, &[]).status.signal(), Some(15));
    }
}

#[test]
fn npm_dircmp_hands_a_signal_on_to_the_binary() {
    let sandbox = Sandbox::new();
    let starter = installed(&sandbox);
    stand_in(
        &sandbox,
        "trap 'echo stopped; exit 5' TERM\necho ready\ni=0\nwhile [ $i -lt 200 ]; do sleep 0.05; i=$((i + 1)); done",
    );
    for options in STARTERS {
        let mut child = Command::new("node")
            .args(options)
            .arg(&starter)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = BufReader::new(child.stdout.take().unwrap()).lines();
        assert_eq!(said.next().unwrap().unwrap(), "ready");
        let sent = Command::new("kill")
            .arg(child.id().to_string())
            .status()
            .unwrap();
        assert!(sent.success());
        assert_eq!(said.next().unwrap().unwrap(), "stopped");
        assert_eq!(child.wait().unwrap().code(), Some(5));
    }
}

#[test]
fn npm_dircmp_says_when_its_binary_is_missing() {
    let sandbox = Sandbox::new();
    let output = node(&installed(&sandbox), &[], &[]);
    assert_eq!(output.status.code(), Some(1));
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(
        message.contains("Reinstall @ilyasturki/dircmp"),
        "{message}"
    );
}

#[test]
fn npm_dircmp_says_when_the_platform_has_no_binary() {
    let sandbox = Sandbox::new();
    let starter = installed(&sandbox);
    let elsewhere =
        "data:text/javascript,Object.defineProperty(process,'platform',{value:'freebsd'})";
    let output = node(&starter, &["--import", elsewhere], &[]);
    assert_eq!(output.status.code(), Some(1));
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("no binary for freebsd"), "{message}");
}

#[test]
fn npm_dircmp_opens_the_app_in_the_terminal() {
    let sandbox = Sandbox::new();
    let starter = installed(&sandbox);
    symlink(
        env!("CARGO_BIN_EXE_dircmp"),
        starter.with_file_name(platform_binary()),
    )
    .unwrap();
    sandbox.write("left/only-here.txt", "x");
    for options in STARTERS {
        let mut args = options.to_vec();
        args.extend([starter.to_str().unwrap(), "left", "right"]);
        let mut screen = sandbox.start("node".as_ref(), &args, 80, 20);
        screen.wait_for("only-here");
        screen.press("q");
        assert!(screen.wait_exit().success());
    }
}

struct Repository(Sandbox);

impl Repository {
    fn new() -> Self {
        let sandbox = Sandbox::new();
        for file in [
            "Cargo.toml",
            "Cargo.lock",
            "package.json",
            "scripts/bump.sh",
            "scripts/check-version.sh",
        ] {
            let contents = std::fs::read(Path::new(REPOSITORY).join(file)).unwrap();
            let copy = sandbox.write(&format!("repository/{file}"), contents);
            if file.ends_with(".sh") {
                std::fs::set_permissions(copy, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        for target in ["src/lib.rs", "src/main.rs", "tests/main.rs"] {
            sandbox.write(&format!("repository/{target}"), "");
        }
        sandbox.write("repository/CHANGELOG.md", "# Changelog\n");
        let repository = Self(sandbox);
        for args in [
            &["init", "--quiet"][..],
            &["config", "user.name", "Someone"],
            &["config", "user.email", "someone@example.com"],
            &["config", "commit.gpgsign", "false"],
            &["config", "tag.gpgsign", "false"],
            &["add", "."],
            &["commit", "--quiet", "-m", "start"],
        ] {
            repository.git(args);
        }
        repository
    }

    fn command(&self, program: &str, args: &[&str]) -> Output {
        Command::new(program)
            .args(args)
            .current_dir(self.0.path("repository"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let output = self.command("git", args);
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }
}

#[test]
fn bump_sets_the_version_everywhere_and_tags_it() {
    let repository = Repository::new();
    repository.0.write(
        "repository/CHANGELOG.md",
        "# Changelog\n\n## [9.8.7] - 2027-01-01\n",
    );
    let output = repository.command("scripts/bump.sh", &["9.8.7"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        repository.git(&["log", "-1", "--format=%s"]),
        "chore(release): v9.8.7\n"
    );
    assert_eq!(
        repository.git(&[
            "tag",
            "-l",
            "v9.8.7",
            "--format=%(objecttype) %(contents:subject)"
        ]),
        "tag 9.8.7\n"
    );
    assert_eq!(repository.git(&["status", "--porcelain"]), "");
    let checked = repository.command("scripts/check-version.sh", &["v9.8.7"]);
    assert_eq!(String::from_utf8_lossy(&checked.stdout), "9.8.7\n");
}

#[test]
fn bump_refuses_a_version_the_changelog_does_not_describe() {
    let repository = Repository::new();
    let output = repository.command("scripts/bump.sh", &["9.8.7"]);
    assert!(!output.status.success());
    assert_eq!(repository.git(&["tag", "-l"]), "");
    assert_eq!(repository.git(&["status", "--porcelain"]), "");
}

#[test]
fn a_release_is_refused_when_tag_crate_and_package_disagree() {
    let repository = Repository::new();
    let version = env!("CARGO_PKG_VERSION");
    let check = |tag: &str| repository.command("scripts/check-version.sh", &[tag]);
    assert!(check(&format!("v{version}")).status.success());
    assert!(!check("v0.0.0").status.success());
    for (file, own) in [
        ("package.json", "\"version\": \""),
        ("Cargo.toml", "version = \""),
        ("Cargo.lock", "name = \"dircmp\"\nversion = \""),
    ] {
        let path = repository.0.path(&format!("repository/{file}"));
        let original = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            original.replace(&format!("{own}{version}"), &format!("{own}0.0.0")),
        )
        .unwrap();
        assert!(!check(&format!("v{version}")).status.success(), "{file}");
        std::fs::write(&path, original).unwrap();
    }
}
