use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use portable_pty::CommandBuilder;
use tempfile::TempDir;

use super::{Answer, Screen};

pub const BINARY: &str = env!("CARGO_BIN_EXE_dircmp");

const PATIENCE: Duration = Duration::from_secs(20);

pub fn finish(command: &mut Command) -> Output {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (mut out, mut errors) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let read = |pipe: &mut dyn Read| {
        let mut content = Vec::new();
        pipe.read_to_end(&mut content).unwrap();
        content
    };
    std::thread::scope(|threads| {
        let stdout = threads.spawn(move || read(&mut out));
        let stderr = threads.spawn(move || read(&mut errors));
        let deadline = Instant::now() + PATIENCE;
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() > deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("no answer within {PATIENCE:?}: {command:?}");
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        Output {
            status,
            stdout: stdout.join().unwrap(),
            stderr: stderr.join().unwrap(),
        }
    })
}

// Free to mount, in a user namespace of its own.
#[cfg(target_os = "linux")]
pub fn as_its_own_root(program: &OsStr) -> Command {
    let mut command = Command::new("unshare");
    command
        .args(["--user", "--map-root-user", "--mount"])
        .arg(program);
    command
}

#[cfg(target_os = "linux")]
pub fn passes_as_its_own_root(ignored_test: &str) {
    let answer = as_its_own_root(std::env::current_exe().unwrap().as_os_str())
        .args(["--exact", ignored_test, "--ignored"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&answer.stdout);
    assert!(
        answer.status.success() && said.contains("1 passed"),
        "{said}"
    );
}

pub struct Sandbox {
    root: PathBuf,
    env: Vec<(String, String)>,
    limit_memory: bool,
    _folder: TempDir,
}

impl Sandbox {
    pub fn new() -> Self {
        Self::within(TempDir::new().unwrap())
    }

    pub fn within(folder: TempDir) -> Self {
        // macOS puts its temp folder behind a symlink.
        let root = if cfg!(windows) {
            folder.path().to_owned()
        } else {
            folder.path().canonicalize().unwrap()
        };
        for name in ["left", "right", "home"] {
            std::fs::create_dir(root.join(name)).unwrap();
        }
        let inside = |name: &str| root.join(name).to_str().unwrap().to_owned();
        let mut env = vec![
            ("HOME".into(), inside("home")),
            ("USERPROFILE".into(), inside("home")),
            ("XDG_CONFIG_HOME".into(), inside("config")),
            ("XDG_DATA_HOME".into(), inside("data")),
            ("XDG_CACHE_HOME".into(), inside("cache")),
            ("TERM".into(), "xterm-256color".into()),
            ("COLORTERM".into(), "truecolor".into()),
            ("LANG".into(), "en_US.UTF-8".into()),
            ("TZ".into(), "UTC".into()),
        ];
        for inherited in ["PATH", "SystemRoot", "TEMP", "TMP"] {
            if let Ok(value) = std::env::var(inherited) {
                env.push((inherited.into(), value));
            }
        }
        Self {
            root,
            env,
            limit_memory: true,
            _folder: folder,
        }
    }

    pub fn set(&mut self, name: &str, value: &str) {
        self.env.retain(|(set, _)| set != name);
        self.env.push((name.into(), value.into()));
    }

    #[cfg(unix)]
    pub fn script(&self, relative: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;

        let path = self.write(relative, format!("#!/bin/sh\n{body}\n"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    pub fn write(&self, relative: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, contents).unwrap();
        path
    }

    // rclone inherits the limit, and Go reserves more than it.
    #[cfg(unix)]
    pub fn lift_memory_limit(&mut self) {
        self.limit_memory = false;
    }

    fn launcher(&self) -> (&'static str, Vec<&'static str>) {
        if self.limit_memory && cfg!(target_os = "linux") {
            // An endless scan must fail its test, not exhaust the machine.
            // Without it, glibc reserves 64 MiB more for each thread, up to the limit.
            let script = "ulimit -v 2000000; export MALLOC_ARENA_MAX=2; exec \"$0\" \"$@\"";
            ("/bin/sh", vec!["-c", script, BINARY])
        } else {
            (BINARY, Vec::new())
        }
    }

    pub fn run<A: AsRef<OsStr>>(&self, args: &[A]) -> Output {
        let (program, before) = self.launcher();
        let mut command = self.command(program);
        finish(command.args(before).args(args))
    }

    pub fn answer<A: AsRef<OsStr>>(&self, args: &[A]) -> Answer {
        self.run(args).into()
    }

    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(&self.root)
            .env_clear()
            .envs(self.env.iter().cloned());
        command
    }

    pub fn open(&self, columns: u16, rows: u16) -> Screen {
        self.open_with(&["left", "right"], columns, rows)
    }

    pub fn open_with(&self, args: &[&str], columns: u16, rows: u16) -> Screen {
        let (program, mut before) = self.launcher();
        before.extend(args);
        self.start(program.as_ref(), &before, columns, rows)
    }

    #[cfg(unix)]
    pub fn open_test(&self, name: &str) -> Screen {
        let program = std::env::current_exe().unwrap();
        let args = ["--exact", name, "--ignored", "--nocapture"];
        self.start(&program, &args, 100, 24)
    }

    pub fn start(&self, program: &Path, args: &[&str], columns: u16, rows: u16) -> Screen {
        let mut command = CommandBuilder::new(program);
        command.args(args);
        command.cwd::<&Path>(&self.root);
        command.env_clear();
        for (name, value) in &self.env {
            command.env(name, value);
        }
        Screen::start(command, columns, rows)
    }
}
