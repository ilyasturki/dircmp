use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::{FileType, Found};

pub(crate) type Identity = PathBuf;

pub(crate) struct Folder(PathBuf);

impl Folder {
    pub fn open(path: &Path) -> io::Result<Self> {
        fs::read_dir(path)?;
        Ok(Self(path.to_owned()))
    }

    pub fn names(&mut self) -> impl Iterator<Item = io::Result<(OsString, Option<FileType>)>> {
        let (items, error) = match fs::read_dir(&self.0) {
            Ok(items) => (Some(items), None),
            Err(error) => (None, Some(Err(error))),
        };
        let names = items.into_iter().flatten();
        names.map(|item| Ok((item?.file_name(), None))).chain(error)
    }

    pub fn find(&self, name: &OsStr) -> io::Result<Found> {
        describe(&fs::symlink_metadata(self.0.join(name))?, PathBuf::new())
    }

    pub fn find_target(&self, name: &OsStr) -> io::Result<Found> {
        let path = self.0.join(name);
        describe(&fs::metadata(&path)?, fs::canonicalize(&path)?)
    }

    pub fn read_link(&self, name: &OsStr) -> io::Result<PathBuf> {
        fs::read_link(self.0.join(name))
    }

    pub fn identity(&self) -> io::Result<Identity> {
        fs::canonicalize(&self.0)
    }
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
