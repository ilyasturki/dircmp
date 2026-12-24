use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata, ReadDir};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use super::{FileType, Found};

pub(crate) type Identity = PathBuf;

pub(crate) struct Folder {
    path: PathBuf,
    opened: Option<ReadDir>,
}

impl Folder {
    pub fn open(path: &Path) -> io::Result<Self> {
        let opened = settled(|| fs::read_dir(path))?;
        Ok(Self {
            path: path.to_owned(),
            opened: Some(opened),
        })
    }

    pub fn names(&mut self) -> impl Iterator<Item = io::Result<(OsString, Option<FileType>)>> {
        let listed = match self.opened.take() {
            Some(opened) => Ok(opened),
            None => settled(|| fs::read_dir(&self.path)),
        };
        let (items, error) = match listed {
            Ok(items) => (Some(items), None),
            Err(error) => (None, Some(Err(error))),
        };
        let names = items.into_iter().flatten();
        names.map(|item| Ok((item?.file_name(), None))).chain(error)
    }

    pub fn find(&self, name: &OsStr) -> io::Result<Found> {
        let path = self.path.join(name);
        let found = settled(|| fs::symlink_metadata(&path))?;
        describe(&found, PathBuf::new())
    }

    pub fn find_target(&self, name: &OsStr) -> io::Result<Found> {
        let path = self.path.join(name);
        describe(&fs::metadata(&path)?, fs::canonicalize(&path)?)
    }

    pub fn read_link(&self, name: &OsStr) -> io::Result<PathBuf> {
        fs::read_link(self.path.join(name))
    }

    pub fn identity(&self) -> io::Result<Identity> {
        settled(|| fs::canonicalize(&self.path))
    }
}

impl Found {
    pub fn settle_identity(&mut self, folder: &Identity, name: &OsStr) {
        if self.file_type == FileType::Folder {
            self.identity = folder.join(name);
        }
    }
}

// Windows refuses access to what is being deleted until it is gone: a refusal counts once it lasts.
fn settled<T>(mut read: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for pause in [1, 4, 16] {
        match read() {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                thread::sleep(Duration::from_millis(pause));
            }
            result => return result,
        }
    }
    read()
}

fn describe(found: &Metadata, identity: PathBuf) -> io::Result<Found> {
    Ok(Found {
        file_type: if found.is_dir() {
            FileType::Folder
        } else if found.is_symlink() {
            FileType::Symlink
        } else if found.is_file() {
            FileType::File
        } else {
            FileType::Special
        },
        size: found.len(),
        modified_ms: match found.modified()?.duration_since(UNIX_EPOCH) {
            Ok(after) => after.as_millis() as i64,
            Err(before) => -(before.duration().as_nanos().div_ceil(1_000_000) as i64),
        },
        identity,
    })
}

pub(crate) fn open_file(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(windows)]
pub(crate) fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buffer, offset)
}
