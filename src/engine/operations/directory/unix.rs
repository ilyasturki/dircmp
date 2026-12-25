use std::ffi::{OsStr, OsString};
use std::fs::{File, FileTimes, Permissions};
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{self, AtFlags, CWD, Dir, Mode, OFlags, Stat};
use rustix::io::Errno;
use rustix::path::Arg;

use super::{Details, changed};
use crate::engine::folder::{FileType, Identity};

// Going through a folder takes no right to list it.
#[cfg(any(target_os = "linux", target_os = "android"))]
const WALK: OFlags = OFlags::PATH;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const WALK: OFlags = OFlags::RDONLY;

pub(crate) struct Directory(OwnedFd);

impl Directory {
    pub fn open(path: &Path) -> io::Result<Self> {
        Ok(Self(walk(CWD, path, OFlags::empty())?))
    }

    // Never through a link.
    pub fn inside(&self, name: &OsStr) -> io::Result<Self> {
        Ok(Self(walk(&self.0, name, OFlags::NOFOLLOW)?))
    }

    pub fn through(&self, name: &OsStr, expected: &Identity) -> io::Result<Self> {
        let folder = walk(&self.0, name, OFlags::empty())?;
        let found = fs::fstat(&folder)?;
        if (found.st_dev, found.st_ino) != *expected {
            return Err(changed());
        }
        Ok(Self(folder))
    }

    pub fn names(&self) -> io::Result<Vec<OsString>> {
        let mut names = Vec::new();
        for item in Dir::new(self.listable()?)? {
            let item = item?;
            let name = item.file_name().to_bytes();
            if name != b"." && name != b".." {
                names.push(OsString::from_vec(name.to_vec()));
            }
        }
        names.sort_unstable();
        Ok(names)
    }

    pub fn find(&self, name: &OsStr) -> io::Result<Details> {
        Ok(describe(&fs::statat(
            &self.0,
            name,
            AtFlags::SYMLINK_NOFOLLOW,
        )?))
    }

    // Through a link that leads to what is expected.
    pub fn find_target(&self, name: &OsStr, expected: &Identity) -> io::Result<Details> {
        let stat = fs::statat(&self.0, name, AtFlags::empty())?;
        if (stat.st_dev, stat.st_ino) != *expected {
            return Err(changed());
        }
        Ok(describe(&stat))
    }

    pub fn read_link(&self, name: &OsStr) -> io::Result<PathBuf> {
        let target = fs::readlinkat(&self.0, name, Vec::new())?;
        Ok(OsString::from_vec(target.into_bytes()).into())
    }

    // Through a link only when it leads to the file expected.
    pub fn read(&self, name: &OsStr, expected: Option<&Identity>) -> io::Result<File> {
        // Without NONBLOCK, a pipe that took the place of a file would wait for a writer.
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY;
        let Some(expected) = expected else {
            return Ok(self.open_at(name, flags | OFlags::NOFOLLOW)?.into());
        };
        let file = self.open_at(name, flags)?;
        let found = fs::fstat(&file)?;
        if (found.st_dev, found.st_ino) != *expected {
            return Err(changed());
        }
        Ok(file.into())
    }

    pub fn create(&self, name: &OsStr) -> io::Result<File> {
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        Ok(fs::openat(&self.0, name, flags, Mode::from_raw_mode(0o600))?.into())
    }

    pub fn create_folder(&self, name: &OsStr, private: bool) -> io::Result<()> {
        let mode = if private { 0o700 } else { 0o777 };
        Ok(fs::mkdirat(&self.0, name, Mode::from_raw_mode(mode))?)
    }

    pub fn create_link(&self, name: &OsStr, target: &Path, _to_folder: bool) -> io::Result<()> {
        Ok(fs::symlinkat(target, &self.0, name)?)
    }

    pub fn leads_to_folder(&self, _name: &OsStr) -> bool {
        false
    }

    pub fn remove_file(&self, name: &OsStr) -> io::Result<()> {
        Ok(fs::unlinkat(&self.0, name, AtFlags::empty())?)
    }

    pub fn remove_folder(&self, name: &OsStr) -> io::Result<()> {
        Ok(fs::unlinkat(&self.0, name, AtFlags::REMOVEDIR)?)
    }

    // Never over what is there.
    pub fn rename(&self, name: &OsStr, to: &Self, new: &OsStr) -> io::Result<()> {
        match rename_to_vacant(&self.0, name, &to.0, new) {
            Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => {}
            result => return Ok(result?),
        }
        // Some file systems, rclone's among them, know only the rename that replaces.
        match fs::statat(&to.0, new, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => Err(Errno::EXIST.into()),
            Err(Errno::NOENT) => Ok(fs::renameat(&self.0, name, &to.0, new)?),
            Err(error) => Err(error.into()),
        }
    }

    // To sync it.
    pub fn handle(&self) -> Option<File> {
        self.listable().ok().map(File::from)
    }

    pub fn finish(&self, modified: Option<SystemTime>, permissions: Permissions) {
        if let Some(folder) = self.handle() {
            if let Some(modified) = modified {
                let _ = folder.set_times(FileTimes::new().set_modified(modified));
            }
            let _ = folder.set_permissions(permissions);
        }
    }

    pub fn unlock(&self, name: &OsStr) -> bool {
        self.set_permissions(name, &Permissions::from_mode(0o700))
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub fn set_permissions(&self, name: &OsStr, permissions: &Permissions) -> bool {
        use rustix::fd::AsRawFd;

        // Linux before 6.6 cannot change the mode of a name without following it.
        let Ok(Self(folder)) = self.inside(name) else {
            return false;
        };
        let itself = format!("/proc/self/fd/{}", folder.as_raw_fd());
        std::fs::set_permissions(itself, permissions.clone()).is_ok()
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    pub fn set_permissions(&self, name: &OsStr, permissions: &Permissions) -> bool {
        let mode = Mode::from_raw_mode(permissions.mode() as fs::RawMode);
        fs::chmodat(&self.0, name, mode, AtFlags::SYMLINK_NOFOLLOW).is_ok()
    }

    fn listable(&self) -> io::Result<OwnedFd> {
        self.open_at(OsStr::new("."), OFlags::RDONLY | OFlags::DIRECTORY)
    }

    fn open_at(&self, name: &OsStr, flags: OFlags) -> io::Result<OwnedFd> {
        Ok(fs::openat(
            &self.0,
            name,
            flags | OFlags::CLOEXEC,
            Mode::empty(),
        )?)
    }
}

fn walk(from: impl AsFd, path: impl Arg + Copy, flags: OFlags) -> Result<OwnedFd, Errno> {
    let flags = flags | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let opened = fs::openat(&from, path, flags | WALK, Mode::empty());
    #[cfg(target_vendor = "apple")]
    if opened.as_ref().err() == Some(&Errno::ACCESS) {
        // O_SEARCH, which rustix does not name.
        let search = OFlags::from_bits_retain(0x4000_0000);
        return fs::openat(from, path, flags | search, Mode::empty());
    }
    opened
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn rename_to_vacant(from: &OwnedFd, name: &OsStr, to: &OwnedFd, new: &OsStr) -> Result<(), Errno> {
    fs::renameat_with(from, name, to, new, fs::RenameFlags::NOREPLACE)
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
fn rename_to_vacant(_: &OwnedFd, _: &OsStr, _: &OwnedFd, _: &OsStr) -> Result<(), Errno> {
    Err(Errno::NOSYS)
}

#[allow(clippy::unnecessary_cast, clippy::useless_conversion)]
fn describe(stat: &Stat) -> Details {
    let mode = Mode::from_raw_mode(stat.st_mode);
    Details {
        file_type: match fs::FileType::from_raw_mode(stat.st_mode) {
            fs::FileType::RegularFile => FileType::File,
            fs::FileType::Directory => FileType::Folder,
            fs::FileType::Symlink => FileType::Symlink,
            _ => FileType::Special,
        },
        size: u64::try_from(stat.st_size).unwrap_or_default(),
        modified: time(stat.st_mtime, stat.st_mtime_nsec as u64),
        permissions: Permissions::from_mode(u32::from(mode.as_raw_mode())),
    }
}

// What a path leads to, links followed.
pub(crate) fn identity_of(path: &Path) -> io::Result<Identity> {
    let found = std::fs::metadata(path)?;
    Ok((found.dev() as fs::Dev, found.ino()))
}

impl Details {
    // A folder its owner cannot empty as it is.
    pub fn is_locked(&self) -> bool {
        self.permissions.mode() & 0o700 != 0o700
    }
}

fn time(seconds: i64, nanoseconds: u64) -> Option<SystemTime> {
    let whole = Duration::from_secs(seconds.unsigned_abs());
    let second = match seconds {
        0.. => SystemTime::UNIX_EPOCH.checked_add(whole),
        _ => SystemTime::UNIX_EPOCH.checked_sub(whole),
    };
    second?.checked_add(Duration::from_nanos(nanoseconds))
}
