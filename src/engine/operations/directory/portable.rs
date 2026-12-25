use std::ffi::{OsStr, OsString};
use std::fs::{self, File, FileTimes, Metadata, Permissions};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::{Details, THROUGH_LINK, changed};
use crate::engine::folder::{FileType, Identity};

// Without a folder to hold open, what leads to it is checked again just before each use.
pub(crate) struct Directory {
    path: PathBuf,
    walked: Vec<Walked>,
}

#[derive(Clone)]
struct Walked {
    path: PathBuf,
    leads_to: Option<Identity>,
}

impl Walked {
    fn check(&self) -> io::Result<()> {
        match &self.leads_to {
            Some(expected) if identity_of(&self.path)? != *expected => Err(changed()),
            None if fs::symlink_metadata(&self.path)?.is_symlink() => {
                Err(io::Error::other(THROUGH_LINK))
            }
            _ => Ok(()),
        }
    }
}

impl Directory {
    pub fn open(path: &Path) -> io::Result<Self> {
        if !fs::metadata(path)?.is_dir() {
            return Err(ErrorKind::NotADirectory.into());
        }
        Ok(Self {
            path: path.to_owned(),
            walked: Vec::new(),
        })
    }

    pub fn inside(&self, name: &OsStr) -> io::Result<Self> {
        self.enter(name, None)
    }

    pub fn through(&self, name: &OsStr, expected: &Identity) -> io::Result<Self> {
        self.enter(name, Some(expected.clone()))
    }

    fn enter(&self, name: &OsStr, leads_to: Option<Identity>) -> io::Result<Self> {
        let path = self.at(name)?;
        let next = Walked {
            path: path.clone(),
            leads_to,
        };
        next.check()?;
        if !fs::metadata(&path)?.is_dir() {
            return Err(ErrorKind::NotADirectory.into());
        }
        let mut walked = self.walked.clone();
        walked.push(next);
        Ok(Self { path, walked })
    }

    fn at(&self, name: &OsStr) -> io::Result<PathBuf> {
        self.walked.iter().try_for_each(Walked::check)?;
        Ok(self.path.join(name))
    }

    pub fn names(&self) -> io::Result<Vec<OsString>> {
        self.walked.iter().try_for_each(Walked::check)?;
        let mut names = fs::read_dir(&self.path)?
            .map(|item| Ok(item?.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        names.sort_unstable();
        Ok(names)
    }

    pub fn find(&self, name: &OsStr) -> io::Result<Details> {
        Ok(describe(&fs::symlink_metadata(self.at(name)?)?))
    }

    pub fn find_target(&self, name: &OsStr, expected: &Identity) -> io::Result<Details> {
        let path = self.at(name)?;
        if identity_of(&path)? != *expected {
            return Err(changed());
        }
        Ok(describe(&fs::metadata(path)?))
    }

    pub fn read_link(&self, name: &OsStr) -> io::Result<PathBuf> {
        fs::read_link(self.at(name)?)
    }

    pub fn read(&self, name: &OsStr, expected: Option<&Identity>) -> io::Result<File> {
        let entry = Walked {
            path: self.at(name)?,
            leads_to: expected.cloned(),
        };
        entry.check()?;
        File::open(entry.path)
    }

    pub fn create(&self, name: &OsStr) -> io::Result<File> {
        File::create_new(self.at(name)?)
    }

    pub fn create_folder(&self, name: &OsStr, _private: bool) -> io::Result<()> {
        fs::create_dir(self.at(name)?)
    }

    #[cfg(windows)]
    pub fn create_link(&self, name: &OsStr, target: &Path, to_folder: bool) -> io::Result<()> {
        let path = self.at(name)?;
        if to_folder {
            std::os::windows::fs::symlink_dir(target, path)
        } else {
            std::os::windows::fs::symlink_file(target, path)
        }
    }

    // Windows has two kinds of links.
    pub fn leads_to_folder(&self, name: &OsStr) -> bool {
        self.at(name)
            .and_then(fs::metadata)
            .is_ok_and(|found| found.is_dir())
    }

    pub fn remove_file(&self, name: &OsStr) -> io::Result<()> {
        let path = self.at(name)?;
        fs::remove_file(&path).or_else(|error| {
            // A link to a folder is removed as a folder.
            match fs::symlink_metadata(&path) {
                Ok(found) if found.is_symlink() => fs::remove_dir(&path),
                _ => Err(error),
            }
        })
    }

    pub fn remove_folder(&self, name: &OsStr) -> io::Result<()> {
        fs::remove_dir(self.at(name)?)
    }

    pub fn rename(&self, name: &OsStr, to: &Self, new: &OsStr) -> io::Result<()> {
        let (from, to) = (self.at(name)?, to.at(new)?);
        if fs::symlink_metadata(&to).is_ok() {
            return Err(ErrorKind::AlreadyExists.into());
        }
        fs::rename(from, to)
    }

    pub fn handle(&self) -> Option<File> {
        None
    }

    pub fn finish(&self, modified: Option<SystemTime>, permissions: Permissions) {
        if self.walked.iter().any(|walked| walked.check().is_err()) {
            return;
        }
        if let (Some(modified), Ok(folder)) = (modified, File::open(&self.path)) {
            let _ = folder.set_times(FileTimes::new().set_modified(modified));
        }
        let _ = fs::set_permissions(&self.path, permissions);
    }

    #[allow(clippy::permissions_set_readonly_false)]
    pub fn unlock(&self, name: &OsStr) -> bool {
        self.find(name).is_ok_and(|found| {
            let mut permissions = found.permissions;
            permissions.set_readonly(false);
            self.set_permissions(name, &permissions)
        })
    }

    pub fn set_permissions(&self, name: &OsStr, permissions: &Permissions) -> bool {
        self.inside(name)
            .is_ok_and(|folder| fs::set_permissions(folder.path, permissions.clone()).is_ok())
    }
}

fn describe(found: &Metadata) -> Details {
    Details {
        file_type: if found.is_symlink() {
            FileType::Symlink
        } else if found.is_dir() {
            FileType::Folder
        } else if found.is_file() {
            FileType::File
        } else {
            FileType::Special
        },
        size: found.len(),
        modified: found.modified().ok(),
        permissions: found.permissions(),
    }
}

impl Details {
    pub fn is_locked(&self) -> bool {
        self.permissions.readonly()
    }
}

pub(crate) fn identity_of(path: &Path) -> io::Result<Identity> {
    fs::canonicalize(path)
}
