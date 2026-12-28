use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use super::files;
use super::location::{Location, Opened};
use super::trash::{self, Trash, create_private, is_orphan};
use crate::engine::Stop;
use crate::engine::folder::FileType;
use crate::engine::reason::{failed, refused};

const PREFIX: &str = ".dircmp-";

// Left in the compared folders by sessions that died, until they are removed.
static LEFT_BEHIND: RwLock<Vec<OsString>> = RwLock::new(Vec::new());

pub(crate) fn is_staging(name: &OsStr) -> bool {
    let Some(rest) = name.to_str().and_then(|name| name.strip_prefix(PREFIX)) else {
        return false;
    };
    let is_own = rest
        .split_once('-')
        .is_some_and(|(process, _)| process == std::process::id().to_string());
    is_own
        || LEFT_BEHIND
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|left| left == name)
}

// Where copies are prepared, noted in the app's data for a later session to remove if this one dies.
pub(super) struct Stagings {
    records: PathBuf,
    left_behind: Vec<PathBuf>,
}

pub(super) struct Staging {
    location: Location,
    opened: Opened,
    record: Option<PathBuf>,
}

impl Stagings {
    pub fn open(data: &Path) -> Self {
        let records = data.join("staging");
        let mut left_behind = Vec::new();
        for name in trash::names(&records) {
            let record = records.join(&name);
            let Some((process, rest)) = name.to_str().and_then(|name| name.split_once('-')) else {
                continue;
            };
            // Made by another machine: not this one's to remove.
            if (rest.split('-').nth(2)).is_some_and(|maker| maker != trash::machine()) {
                continue;
            }
            // This session has noted nothing yet: an earlier one had the same process id.
            if process == std::process::id().to_string()
                || process
                    .parse()
                    .is_ok_and(|process| is_orphan(process, &record))
            {
                left_behind.push(record);
            }
        }
        LEFT_BEHIND
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(left_behind.iter().map(|record| folder_name(record)));
        Self {
            records,
            left_behind,
        }
    }

    pub fn remove_left_behind(&mut self) {
        for record in self.left_behind.drain(..) {
            let name = folder_name(&record);
            let folder = fs::read(&record)
                .ok()
                .and_then(decode)
                .filter(|folder| folder.file_name() == Some(&name));
            let gone = folder.is_none_or(|folder| {
                let opened = Location::real(&folder).open();
                // What cannot be reached, on a disk taken out, may come back.
                opened.is_ok_and(|opened| opened.is_some_and(|opened| remove(&opened)))
            });
            if gone {
                let _ = fs::remove_file(&record);
            }
            LEFT_BEHIND
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|left| *left != name);
        }
    }

    pub fn near(&self, target: &Location, trash: &mut Trash) -> Result<Staging, Stop> {
        if let Some(staging) = self.beside(target)? {
            return Ok(staging);
        }
        let slot = trash.slot(Path::new("staging"))?;
        fs::create_dir(&slot).map_err(|error| failed(&slot, &error))?;
        let location = Location::own(&slot);
        let opened = location
            .open()?
            .ok_or_else(|| refused(&slot, "No longer there"))?;
        Ok(Staging {
            opened,
            location,
            record: None,
        })
    }

    // None where no folder can be made.
    pub fn beside(&self, target: &Location) -> Result<Option<Staging>, Stop> {
        static COUNT: AtomicU64 = AtomicU64::new(0);

        let (folder, reached) = target.nearest()?;
        let path = target.root.join(&reached);
        let started = SystemTime::now().duration_since(UNIX_EPOCH);
        let record = self.records.join(format!(
            "{}-{}-{}-{}",
            std::process::id(),
            started.unwrap_or_default().as_millis(),
            COUNT.fetch_add(1, Ordering::Relaxed),
            trash::machine()
        ));
        let name = folder_name(&record);
        if self.note(&record, &path, &name) {
            let Err(error) = folder.create_folder(&name, true) else {
                let location = Location {
                    relative: reached.join(&name),
                    ..target.clone()
                };
                return Ok(Some(Staging {
                    opened: location.within(folder),
                    location,
                    record: Some(record),
                }));
            };
            let _ = fs::remove_file(&record);
            // Some access rules allow new files and no new folder.
            if error.kind() == ErrorKind::PermissionDenied {
                folder
                    .create(&name)
                    .and_then(|_| folder.remove_file(&name))
                    .map_err(|error| failed(&path, &error))?;
            }
        }
        Ok(None)
    }

    fn note(&self, record: &Path, folder: &Path, name: &OsStr) -> bool {
        create_private(&self.records)
            .and_then(|()| folder.canonicalize())
            .and_then(|folder| fs::write(record, encode(&folder.join(name))))
            .inspect_err(|_| {
                let _ = fs::remove_file(record);
            })
            .is_ok()
    }
}

impl Staging {
    pub fn entry(&self, index: usize) -> Location {
        Location {
            relative: self.location.relative.join(index.to_string()),
            ..self.location.clone()
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if remove(&self.opened)
            && let Some(record) = &self.record
        {
            let _ = fs::remove_file(record);
        }
    }
}

// Whether it is gone.
fn remove(staging: &Opened) -> bool {
    match files::find(staging.at()) {
        Ok(Some(found)) if found.file_type == FileType::Folder => {
            files::remove(staging.at()).is_ok()
        }
        found => found.is_ok(),
    }
}

fn folder_name(record: &Path) -> OsString {
    let mut name = OsString::from(PREFIX);
    name.push(record.file_name().unwrap_or_default());
    name
}

#[cfg(unix)]
fn encode(path: &Path) -> Vec<u8> {
    std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()).to_owned()
}

#[cfg(unix)]
fn decode(path: Vec<u8>) -> Option<PathBuf> {
    let path: OsString = std::os::unix::ffi::OsStringExt::from_vec(path);
    Some(path.into())
}

#[cfg(not(unix))]
fn encode(path: &Path) -> Vec<u8> {
    path.to_string_lossy().into_owned().into_bytes()
}

#[cfg(not(unix))]
fn decode(path: Vec<u8>) -> Option<PathBuf> {
    Some(String::from_utf8(path).ok()?.into())
}
