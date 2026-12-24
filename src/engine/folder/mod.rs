#[cfg(not(unix))]
mod portable;
#[cfg(unix)]
mod unix;

#[cfg(not(unix))]
pub(super) use portable::{Folder, Identity, open_file, read_at};
#[cfg(unix)]
pub(super) use unix::{Folder, Identity, open_file, read_at};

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

#[derive(Clone, Debug)]
pub(super) struct Found {
    pub file_type: FileType,
    pub size: u64,
    pub modified_ms: i64,
    pub identity: Identity,
}
