use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use portable_pty::CommandBuilder;
use tempfile::TempDir;

use super::Screen;

const BINARY: &str = env!("CARGO_BIN_EXE_dircmp");

pub struct Sandbox {
    root: PathBuf,
    env: Vec<(String, String)>,
    _folder: TempDir,
}

impl Sandbox {
    pub fn new() -> Self {
        let folder = TempDir::new().unwrap();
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
            _folder: folder,
        }
    }

    pub fn set(&mut self, name: &str, value: &str) {
        self.env.push((name.into(), value.into()));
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

    pub fn run(&self, args: &[&str]) -> Output {
        Command::new(BINARY)
            .args(args)
            .current_dir(&self.root)
            .env_clear()
            .envs(self.env.iter().cloned())
            .output()
            .unwrap()
    }

    pub fn open(&self, columns: u16, rows: u16) -> Screen {
        self.open_with(&["left", "right"], columns, rows)
    }

    pub fn open_with(&self, args: &[&str], columns: u16, rows: u16) -> Screen {
        self.start(BINARY.as_ref(), args, columns, rows)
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
