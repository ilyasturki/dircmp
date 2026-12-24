#[cfg(not(unix))]
mod portable;
#[cfg(unix)]
mod unix;

#[cfg(not(unix))]
pub(super) use portable::{Directory, identity_of};
#[cfg(unix)]
pub(super) use unix::{Directory, identity_of};

use std::fs::Permissions;
use std::io;
use std::time::SystemTime;

use crate::engine::folder::FileType;

pub(super) const CHANGED: &str = "It changed since the comparison, refresh first";
#[cfg(not(unix))]
pub(super) const THROUGH_LINK: &str = "It goes through a link";

pub(super) struct Details {
    pub file_type: FileType,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub permissions: Permissions,
}

fn changed() -> io::Error {
    io::Error::other(CHANGED)
}
