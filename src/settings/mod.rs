mod config;
mod ignore;
mod keybindings;
mod keymap;
mod shortcuts;

use std::io;
use std::path::{Path, PathBuf};

pub use config::Config;
pub use ignore::{IgnorePatterns, PairFile};
pub use keybindings::{Binding, Overrides, validate};
pub use keymap::{Keymap, Mode, Shortcut, ShortcutReader};
pub use shortcuts::{FILE_HINTS, FOLDER_HINTS};

pub const CHANGELOG: &str = include_str!("../../CHANGELOG.md");

#[derive(Clone, Debug)]
pub struct Paths {
    pub config: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
}

impl Paths {
    pub fn from_env() -> Self {
        let base = |variable: &str, fallback: &str| {
            std::env::var_os(variable)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home().join(fallback))
                .join("dircmp")
        };
        Self {
            config: base("XDG_CONFIG_HOME", ".config"),
            data: base("XDG_DATA_HOME", ".local/share"),
            cache: base("XDG_CACHE_HOME", ".cache"),
        }
    }
}

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

fn write(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, contents)
}

fn read_json(path: &Path) -> Option<serde_json::Map<String, serde_json::Value>> {
    let raw = std::fs::read(path).ok()?;
    match serde_json::from_str(&String::from_utf8_lossy(&raw)) {
        Ok(serde_json::Value::Object(object)) => Some(object),
        _ => None,
    }
}

fn is_unreadable(path: &Path) -> bool {
    path.exists() && read_json(path).is_none()
}

// A file that could not be read is copied beside before it is replaced.
fn write_json(path: &Path, object: serde_json::Map<String, serde_json::Value>) -> io::Result<()> {
    if is_unreadable(path) {
        std::fs::copy(path, path.with_extension("json.bak"))?;
    }
    let mut json = serde_json::to_string_pretty(&serde_json::Value::Object(object))?;
    json.push('\n');
    write(path, json.as_bytes())
}
