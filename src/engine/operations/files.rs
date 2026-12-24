use std::ffi::OsString;
use std::fs::{self, File, FileTimes, Metadata, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::engine::reason::{failed, refused};
use crate::engine::{Stop, Task};

const CHUNK: u64 = 16 * 1024 * 1024;

pub(super) const SPELLED_ALIKE: &str = "Another name differs only by case there";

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

// What a disk that ignores case answers for a name it holds spelled otherwise.
pub(super) fn is_listed(path: &Path) -> bool {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return true;
    };
    names(folder).map_or(true, |names| names.iter().any(|held| held == name))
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
    copy_absent(from, to, task, Taken::Refuse).inspect_err(|_| {
        let _ = remove(to);
    })
}

// Nothing was at the destination: what a copy finds taken is another of its names, on a disk that
// ignores case. Putting a partly removed folder back, what is still there stays.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Taken {
    Refuse,
    Keep,
}

impl Taken {
    fn check(self, result: io::Result<()>, from: &Path, to: &Path) -> Result<(), Stop> {
        match result {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(failed(to, &error)),
            Err(_) if self == Self::Refuse => Err(refused(from, SPELLED_ALIKE)),
            _ => Ok(()),
        }
    }
}

fn copy_absent(from: &Path, to: &Path, task: &Task, taken: Taken) -> Result<(), Stop> {
    task.check()?;
    let found = fs::symlink_metadata(from).map_err(|error| failed(from, &error))?;
    if found.is_symlink() {
        let target = fs::read_link(from).map_err(|error| failed(from, &error))?;
        return taken.check(link(&target, to, from), from, to);
    }
    if found.is_dir() {
        taken.check(fs::create_dir(to), from, to)?;
        for name in names(from).map_err(|error| failed(from, &error))? {
            copy_absent(&from.join(&name), &to.join(&name), task, taken)?;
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
    copy_file(from, to, &found, task, taken)
}

fn copy_file(
    from: &Path,
    to: &Path,
    found: &Metadata,
    task: &Task,
    taken: Taken,
) -> Result<(), Stop> {
    let mut source = File::open(from).map_err(|error| failed(from, &error))?;
    let mut target = match create(to) {
        Ok(target) => target,
        Err(error) => return taken.check(Err(error), from, to),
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

// The first entry below `path`, or itself, that is not a file, a folder or a link.
#[cfg(unix)]
pub(super) fn find_special(path: &Path) -> Result<Option<PathBuf>, Stop> {
    let found = fs::symlink_metadata(path).map_err(|error| failed(path, &error))?;
    if found.is_dir() {
        for name in names(path).map_err(|error| failed(path, &error))? {
            if let Some(special) = find_special(&path.join(name))? {
                return Ok(Some(special));
            }
        }
        return Ok(None);
    }
    Ok((!found.is_file() && !found.is_symlink()).then(|| path.to_owned()))
}

pub(super) fn relocate(from: &Path, to: &Path) -> Result<(), Stop> {
    match rename(from, to) {
        Err(error) if error.kind() == ErrorKind::CrossesDevices => {}
        result => return result.map_err(|error| failed(from, &error)),
    }
    let task = Task::default();
    copy(from, to, &task)?;
    remove(from).map_err(|error| {
        let _ = copy_absent(to, from, &task, Taken::Keep);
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
