mod config;
mod ignore;
mod keybindings;
mod keymap;
mod shortcuts;

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub use config::Config;
pub use ignore::{Edit, IgnorePatterns, PairFile, trim};
pub(crate) use keybindings::held_ctrl;
pub use keybindings::{Binding, Overrides, validate};
pub use keymap::{Keymap, Mode, Shortcut, ShortcutReader};
pub use shortcuts::{FILE_HINTS, FOLDER_HINTS, THIRD_HINTS};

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

// Read just before writing: another window or an editor may have saved since.
fn update(
    path: &Path,
    change: impl FnOnce(Option<&[u8]>) -> io::Result<Option<Vec<u8>>>,
) -> io::Result<()> {
    let old = match fs::read(path) {
        Ok(old) => Some(old),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    match change(old.as_deref())? {
        Some(new) if old.as_ref() != Some(&new) => replace(path, &new),
        _ => Ok(()),
    }
}

// Whole or not at all: written beside the file the links lead to, then renamed over it.
fn replace(path: &Path, contents: &[u8]) -> io::Result<()> {
    let target = followed(path)?;
    let (Some(folder), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    fs::create_dir_all(folder)?;
    let old = match fs::metadata(&target) {
        Ok(old) => Some(old),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    // A rename would go past a file made read-only.
    if old.as_ref().is_some_and(|old| old.permissions().readonly()) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut temporary = OsString::from(".");
    temporary.push(name);
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = folder.join(temporary);
    // A crashed session of the same process id may have left it.
    let _ = fs::remove_file(&temporary);
    let written = (|| {
        let mut file = match fs::File::create_new(&temporary) {
            // A folder that takes no new file may still hold one that can be written.
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied && old.is_some() => {
                return fs::write(&target, contents);
            }
            created => created?,
        };
        if let Some(old) = &old {
            // Only root may give a file away: the group alone is the next best.
            #[cfg(unix)]
            {
                use std::os::unix::fs::{MetadataExt, fchown};
                if fchown(&file, Some(old.uid()), Some(old.gid())).is_err() {
                    let _ = fchown(&file, None, Some(old.gid()));
                }
            }
            file.set_permissions(old.permissions())?;
        }
        file.write_all(contents)?;
        match file.sync_all() {
            Err(error) if error.kind() != io::ErrorKind::Unsupported => return Err(error),
            _ => {}
        }
        drop(file);
        fs::rename(&temporary, &target)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

// `canonicalize` fails on a link to a file not yet there.
fn followed(path: &Path) -> io::Result<PathBuf> {
    let mut path = path.to_owned();
    for _ in 0..40 {
        let Ok(link) = fs::read_link(&path) else {
            return Ok(path);
        };
        path = match path.parent() {
            Some(folder) => folder.join(link),
            None => link,
        };
    }
    Err(io::Error::other("too many levels of symbolic links"))
}

fn parse_json(raw: &[u8]) -> Option<Map<String, Value>> {
    match serde_json::from_str(&String::from_utf8_lossy(raw)) {
        Ok(Value::Object(object)) => Some(object),
        _ => None,
    }
}

fn read_json(path: &Path) -> Option<Map<String, Value>> {
    parse_json(&fs::read(path).ok()?)
}

fn is_unreadable(path: &Path) -> bool {
    path.exists() && read_json(path).is_none()
}

// `None` removes its key. `whole` replaces a missing file, or an unreadable one, copied beside.
fn update_json(
    path: &Path,
    changes: Vec<(String, Option<Value>)>,
    whole: Map<String, Value>,
) -> io::Result<()> {
    update(path, |old| {
        let object = match old.map(parse_json) {
            Some(Some(mut object)) => {
                let before = object.clone();
                for (key, value) in changes {
                    match value {
                        Some(value) => object.insert(key, value),
                        None => object.shift_remove(&key),
                    };
                }
                if object == before {
                    return Ok(None);
                }
                object
            }
            Some(None) if changes.is_empty() => return Ok(None),
            Some(None) => {
                fs::copy(path, path.with_extension("json.bak"))?;
                whole
            }
            None => whole,
        };
        let mut json = serde_json::to_string_pretty(&Value::Object(object))?;
        json.push('\n');
        Ok(Some(json.into_bytes()))
    })
}
