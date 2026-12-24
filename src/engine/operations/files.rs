use std::ffi::OsString;
use std::fs::{self, File, FileTimes, Metadata, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::engine::reason::{failed, refused};
use crate::engine::{Stop, Task};

const CHUNK: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Stamp {
    Absent,
    File {
        size: u64,
        modified: Option<SystemTime>,
    },
    Link(PathBuf),
    Folder(Vec<(OsString, Stamp)>),
    Unknown,
}

impl Stamp {
    pub fn read(path: &Path) -> Self {
        let found = match fs::symlink_metadata(path) {
            Ok(found) => found,
            Err(error) if error.kind() == ErrorKind::NotFound => return Self::Absent,
            Err(_) => return Self::Unknown,
        };
        if found.is_symlink() {
            fs::read_link(path).map_or(Self::Unknown, Self::Link)
        } else if found.is_dir() {
            names(path).map_or(Self::Unknown, |names| {
                let read = |name: OsString| {
                    let stamp = Self::read(&path.join(&name));
                    (name, stamp)
                };
                Self::Folder(names.into_iter().map(read).collect())
            })
        } else if found.is_file() {
            Self::File {
                size: found.len(),
                modified: found.modified().ok(),
            }
        } else {
            Self::Unknown
        }
    }
}

pub(super) fn names(folder: &Path) -> io::Result<Vec<OsString>> {
    let mut names = fs::read_dir(folder)?
        .map(|item| Ok(item?.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort_unstable();
    Ok(names)
}

pub(super) fn metadata(path: &Path) -> Result<Option<Metadata>, Stop> {
    match fs::symlink_metadata(path) {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed(path, &error)),
    }
}

pub(super) fn copy(from: &Path, to: &Path, task: &Task) -> Result<(), Stop> {
    if metadata(to)?.is_some() {
        return Err(refused(to, "Already exists"));
    }
    copy_absent(from, to, task).inspect_err(|_| {
        let _ = remove(to);
    })
}

fn copy_absent(from: &Path, to: &Path, task: &Task) -> Result<(), Stop> {
    task.check()?;
    let found = fs::symlink_metadata(from).map_err(|error| failed(from, &error))?;
    if found.is_symlink() {
        let target = fs::read_link(from).map_err(|error| failed(from, &error))?;
        return match link(&target, to, from) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(failed(to, &error)),
            _ => Ok(()),
        };
    }
    if found.is_dir() {
        match fs::create_dir(to) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                return Err(failed(to, &error));
            }
            _ => {}
        }
        for name in names(from).map_err(|error| failed(from, &error))? {
            copy_absent(&from.join(&name), &to.join(&name), task)?;
        }
        if let Ok(folder) = File::open(to) {
            keep_times(&folder, &found);
        }
        let _ = fs::set_permissions(to, found.permissions());
        return Ok(());
    }
    if !found.is_file() {
        return Err(refused(from, "Not a file, a folder or a link"));
    }
    copy_file(from, to, &found, task)
}

fn copy_file(from: &Path, to: &Path, found: &Metadata, task: &Task) -> Result<(), Stop> {
    let mut source = File::open(from).map_err(|error| failed(from, &error))?;
    let mut target = match create(to) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => return Ok(()),
        target => target.map_err(|error| failed(to, &error))?,
    };
    loop {
        task.check()?;
        let copied = io::copy(&mut (&mut source).take(CHUNK), &mut target)
            .map_err(|error| failed(to, &error))?;
        if copied == 0 {
            break;
        }
    }
    finish(&target, found.permissions());
    keep_times(&target, found);
    Ok(())
}

pub(super) fn write(to: &Path, content: &[u8], permissions: Permissions) -> Result<(), Stop> {
    let write = || {
        let mut target = create(to)?;
        io::Write::write_all(&mut target, content)?;
        finish(&target, permissions);
        Ok(())
    };
    write().map_err(|error| failed(to, &error))
}

fn create(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

// Some file systems hold neither permissions nor times: the content is still worth copying.
fn finish(file: &File, permissions: Permissions) {
    let _ = file.set_permissions(permissions);
}

fn keep_times(file: &File, found: &Metadata) {
    if let Ok(modified) = found.modified() {
        let _ = file.set_times(FileTimes::new().set_modified(modified));
    }
}

#[cfg(unix)]
fn link(target: &Path, to: &Path, _from: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, to)
}

#[cfg(windows)]
fn link(target: &Path, to: &Path, from: &Path) -> io::Result<()> {
    if fs::metadata(from).is_ok_and(|found| found.is_dir()) {
        std::os::windows::fs::symlink_dir(target, to)
    } else {
        std::os::windows::fs::symlink_file(target, to)
    }
}

pub(super) fn relocate(from: &Path, to: &Path) -> Result<(), Stop> {
    match rename(from, to) {
        Err(error) if error.kind() == ErrorKind::CrossesDevices => {}
        result => return result.map_err(|error| failed(from, &error)),
    }
    let task = Task::default();
    copy(from, to, &task)?;
    remove(from).map_err(|error| {
        let _ = copy_absent(to, from, &task);
        let _ = remove(to);
        failed(from, &error)
    })
}

// Moving a folder writes its `..`, which a read-only folder refuses.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let refused = match fs::rename(from, to) {
        Err(error) if error.kind() == ErrorKind::PermissionDenied => error,
        result => return result,
    };
    let found = fs::symlink_metadata(from)?;
    if !found.is_dir() || !unlock(from) {
        return Err(refused);
    }
    let result = fs::rename(from, to);
    let moved = if result.is_ok() { to } else { from };
    let _ = fs::set_permissions(moved, found.permissions());
    result
}

pub(super) fn remove(path: &Path) -> io::Result<()> {
    let result = match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => fs::remove_dir_all(path).or_else(|_| {
            unlock_all(path);
            fs::remove_dir_all(path)
        }),
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    };
    match result {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn unlock_all(folder: &Path) {
    unlock(folder);
    for name in names(folder).unwrap_or_default() {
        let path = folder.join(name);
        if fs::symlink_metadata(&path).is_ok_and(|found| found.is_dir()) {
            unlock_all(&path);
        }
    }
}

#[cfg(unix)]
fn unlock(folder: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(folder, Permissions::from_mode(0o700)).is_ok()
}

#[cfg(not(unix))]
fn unlock(_folder: &Path) -> bool {
    false
}
