use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{self, AtFlags, CWD, Dir, Mode, OFlags, Stat};

use super::{FileType, Found};

// Below PATH_MAX, which is 1024 on macOS.
const LONGEST_PATH: usize = 1000;

pub(crate) type Identity = (fs::Dev, u64);

pub(crate) struct Folder(Dir);

impl Folder {
    pub fn open(path: &Path) -> io::Result<Self> {
        let folder = open(path, OFlags::RDONLY | OFlags::DIRECTORY)?;
        Ok(Self(Dir::new(folder)?))
    }

    pub fn names(&mut self) -> impl Iterator<Item = io::Result<(OsString, Option<FileType>)>> {
        self.0.by_ref().filter_map(|item| match item {
            Ok(item) => {
                let name = item.file_name().to_bytes();
                (name != b"." && name != b"..").then(|| {
                    Ok((
                        OsString::from_vec(name.to_vec()),
                        file_type(item.file_type()),
                    ))
                })
            }
            Err(error) => Some(Err(error.into())),
        })
    }

    pub fn find(&self, name: &OsStr) -> io::Result<Found> {
        self.stat(name, AtFlags::SYMLINK_NOFOLLOW)
    }

    pub fn find_target(&self, name: &OsStr) -> io::Result<Found> {
        self.stat(name, AtFlags::empty())
    }

    pub fn read_link(&self, name: &OsStr) -> io::Result<PathBuf> {
        let target = fs::readlinkat(self.0.fd()?, name, Vec::new())?;
        Ok(OsString::from_vec(target.into_bytes()).into())
    }

    pub fn identity(&self) -> io::Result<Identity> {
        Ok(identity(&fs::fstat(self.0.fd()?)?))
    }

    fn stat(&self, name: &OsStr, flags: AtFlags) -> io::Result<Found> {
        let stat = fs::statat(self.0.fd()?, name, flags)?;
        let file_type =
            file_type(fs::FileType::from_raw_mode(stat.st_mode)).unwrap_or(FileType::Special);
        Ok(Found {
            file_type,
            size: u64::try_from(stat.st_size).unwrap_or_default(),
            modified_ms: stat.st_mtime * 1000 + (stat.st_mtime_nsec / 1_000_000) as i64,
            identity: identity(&stat),
        })
    }
}

impl Found {
    pub fn settle_identity(&mut self, _folder: &Identity, _name: &OsStr) {}
}

fn identity(stat: &Stat) -> Identity {
    (stat.st_dev, stat.st_ino)
}

fn file_type(found: fs::FileType) -> Option<FileType> {
    match found {
        fs::FileType::RegularFile => Some(FileType::File),
        fs::FileType::Directory => Some(FileType::Folder),
        fs::FileType::Symlink => Some(FileType::Symlink),
        fs::FileType::Unknown => None,
        _ => Some(FileType::Special),
    }
}

// Without NONBLOCK, a pipe that took the place of a file would wait for a writer.
pub(crate) fn open_file(path: &Path) -> io::Result<File> {
    open(path, OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY).map(File::from)
}

pub(crate) fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    file.read_at(buffer, offset)
}

fn open(path: &Path, flags: OFlags) -> io::Result<OwnedFd> {
    let flags = flags | OFlags::CLOEXEC;
    if path.as_os_str().len() < LONGEST_PATH {
        return Ok(fs::openat(CWD, path, flags, Mode::empty())?);
    }
    let mut base: Option<OwnedFd> = None;
    let mut rest = path.as_os_str().as_bytes();
    while rest.len() >= LONGEST_PATH {
        let Some(cut) = rest[..LONGEST_PATH].iter().rposition(|&byte| byte == b'/') else {
            break;
        };
        let step = OsStr::from_bytes(&rest[..cut.max(1)]);
        let through = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        base = Some(open_in(base.as_ref(), step, through)?);
        rest = &rest[cut + 1..];
    }
    open_in(base.as_ref(), OsStr::from_bytes(rest), flags)
}

fn open_in(base: Option<&OwnedFd>, path: &OsStr, flags: OFlags) -> io::Result<OwnedFd> {
    let base = base.map_or(CWD, AsFd::as_fd);
    Ok(fs::openat(base, path, flags, Mode::empty())?)
}
