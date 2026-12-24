#[cfg(not(unix))]
mod portable;
#[cfg(unix)]
mod unix;

#[cfg(not(unix))]
pub(crate) use portable::Identity;
#[cfg(not(unix))]
pub(super) use portable::{Folder, open_file, read_at};
#[cfg(unix)]
pub(crate) use unix::Identity;
#[cfg(unix)]
pub(super) use unix::{Folder, open_file, read_at};

use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileType {
    File,
    Folder,
    Symlink,
    Special,
}

impl FileType {
    pub fn kind(self) -> Kind {
        match self {
            FileType::File => Kind::File,
            FileType::Folder => Kind::Folder,
            FileType::Symlink => Kind::Symlink,
            FileType::Special => Kind::Special,
        }
    }
}

pub(super) fn milliseconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_millis() as i64,
        Err(before) => -(before.duration().as_nanos().div_ceil(1_000_000) as i64),
    }
}

#[derive(Clone, Debug)]
pub(super) struct Found {
    pub file_type: FileType,
    pub size: u64,
    pub modified_ms: i64,
    pub identity: Identity,
}
