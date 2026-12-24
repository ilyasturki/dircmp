use std::ffi::OsString;
use std::fs::{File, FileTimes, Permissions};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::directory::{Details, Directory};
use super::location::{At, Links, Location, enter};
use super::staging::is_staging;
use crate::engine::folder::FileType;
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
    Special,
    Unknown,
}

impl Stamp {
    pub fn read(at: At) -> Self {
        let found = match at.folder.find(at.name) {
            Ok(found) => found,
            Err(error) if error.kind() == ErrorKind::NotFound => return Self::Absent,
            Err(_) => return Self::Unknown,
        };
        match found.file_type {
            FileType::Symlink => at
                .folder
                .read_link(at.name)
                .map_or(Self::Unknown, Self::Link),
            FileType::Folder => Self::read_folder(at).map_or(Self::Unknown, Self::Folder),
            FileType::File => Self::File {
                size: found.size,
                modified: found.modified,
            },
            FileType::Special => Self::Special,
        }
    }

    fn read_folder(at: At) -> io::Result<Vec<(OsString, Self)>> {
        let folder = at.folder.inside(at.name)?;
        let read = |name: OsString| {
            let stamp = Self::read(At {
                folder: &folder,
                name: &name,
                path: at.path,
            });
            (name, stamp)
        };
        Ok(folder.names()?.into_iter().map(read).collect())
    }

    // The first entry at `path` or below that is not a file, a folder or a link.
    #[cfg(unix)]
    pub fn find_special(&self, path: &Path) -> Option<PathBuf> {
        match self {
            Self::Special => Some(path.to_owned()),
            Self::Folder(children) => children
                .iter()
                .find_map(|(name, child)| child.find_special(&path.join(name))),
            _ => None,
        }
    }
}

pub(super) fn find(at: At) -> Result<Option<Details>, Stop> {
    match at.folder.find(at.name) {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed(at.path, &error)),
    }
}

// What a disk that ignores case answers for a name it holds spelled otherwise.
pub(super) fn is_listed(at: At) -> bool {
    at.folder
        .names()
        .map_or(true, |names| names.iter().any(|held| held == at.name))
}

// `relative` is where `from` is below its compared folder, to know the links that were followed.
pub(super) fn copy(
    from: At,
    to: At,
    relative: &Path,
    links: &Links,
    task: &Task,
) -> Result<(), Stop> {
    if find(to)?.is_some() {
        return Err(refused(to.path, "Already exists"));
    }
    let copy = Copy {
        links,
        task,
        taken: Taken::Refuse,
    };
    copy.run(from, to, relative).inspect_err(|_| {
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

struct Copy<'a> {
    links: &'a Links,
    task: &'a Task,
    taken: Taken,
}

impl Copy<'_> {
    fn check(&self, result: io::Result<()>, from: At, to: At) -> Result<(), Stop> {
        match result {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(failed(to.path, &error)),
            Err(_) if self.taken == Taken::Refuse => Err(refused(from.path, SPELLED_ALIKE)),
            _ => Ok(()),
        }
    }

    fn run(&self, from: At, to: At, relative: &Path) -> Result<(), Stop> {
        self.task.check()?;
        let unread = |error| failed(from.path, &error);
        let followed = self.links.get(relative);
        let found = match followed {
            Some(identity) => from.folder.find_target(from.name, identity),
            None => from.folder.find(from.name),
        }
        .map_err(unread)?;
        match found.file_type {
            FileType::Symlink => {
                let target = from.folder.read_link(from.name).map_err(unread)?;
                let to_folder = from.folder.leads_to_folder(from.name);
                let linked = to.folder.create_link(to.name, &target, to_folder);
                self.check(linked, from, to)
            }
            FileType::Folder => {
                let inside = enter(from.folder, from.name, followed, || from.path.to_owned())?
                    .ok_or_else(|| refused(from.path, "No longer there"))?;
                self.copy_folder(from, to, relative, &inside, found)
            }
            FileType::File => {
                let source = from.folder.read(from.name, followed).map_err(unread)?;
                self.copy_file(from, to, source)
            }
            FileType::Special => Err(refused(from.path, "Not a file, a folder or a link")),
        }
    }

    fn copy_folder(
        &self,
        from: At,
        to: At,
        relative: &Path,
        inside: &Directory,
        found: Details,
    ) -> Result<(), Stop> {
        self.check(to.folder.create_folder(to.name, false), from, to)?;
        let copied = to
            .folder
            .inside(to.name)
            .map_err(|error| failed(to.path, &error))?;
        for name in inside.names().map_err(|error| failed(from.path, &error))? {
            // Through a link, the folder being copied may hold the copy itself.
            if !self.links.is_empty() && is_staging(&name) {
                continue;
            }
            let paths = (from.path.join(&name), to.path.join(&name));
            let child = At {
                folder: inside,
                name: &name,
                path: &paths.0,
            };
            let copied = At {
                folder: &copied,
                name: &name,
                path: &paths.1,
            };
            self.run(child, copied, &relative.join(&name))?;
        }
        copied.finish(found.modified, found.permissions);
        Ok(())
    }

    fn copy_file(&self, from: At, to: At, mut source: File) -> Result<(), Stop> {
        let found = source
            .metadata()
            .map_err(|error| failed(from.path, &error))?;
        if !found.is_file() {
            return Err(refused(from.path, "Not a file, a folder or a link"));
        }
        let mut target = match to.folder.create(to.name) {
            Ok(target) => target,
            Err(error) => return self.check(Err(error), from, to),
        };
        loop {
            self.task.check()?;
            let copied = io::copy(&mut (&mut source).take(CHUNK), &mut target)
                .map_err(|error| failed(to.path, &error))?;
            if copied == 0 {
                break;
            }
        }
        // Some file systems hold neither permissions nor times: the content is still worth copying.
        let _ = target.set_permissions(found.permissions());
        if let Ok(modified) = found.modified() {
            let _ = target.set_times(FileTimes::new().set_modified(modified));
        }
        Ok(())
    }
}

pub(super) fn read(at: At) -> Result<(Vec<u8>, Permissions), Stop> {
    let read = || {
        let mut file = at.folder.read(at.name, None)?;
        let mut content = Vec::new();
        file.read_to_end(&mut content)?;
        Ok((content, file.metadata()?.permissions()))
    };
    read().map_err(|error| failed(at.path, &error))
}

pub(super) fn write(to: At, content: &[u8], permissions: Permissions) -> Result<(), Stop> {
    let write = || {
        let mut target = to.folder.create(to.name)?;
        io::Write::write_all(&mut target, content)?;
        let _ = target.set_permissions(permissions);
        Ok(())
    };
    write().map_err(|error| failed(to.path, &error))
}

// `path` is the one of the two that is the user's. The answer is whether it moved without a copy.
pub(super) fn relocate(from: At, to: At, path: &Path) -> Result<bool, Stop> {
    match rename(from, to) {
        Ok(()) => return Ok(true),
        Err(error) if error.kind() == ErrorKind::CrossesDevices => {}
        Err(error) => return Err(unmoved(path, &error)),
    }
    let task = Task::default();
    let links = Links::default();
    copy(from, to, Path::new(""), &links, &task)?;
    remove(from).map_err(|error| {
        let back = Copy {
            links: &links,
            task: &task,
            taken: Taken::Keep,
        };
        let _ = back.run(to, from, Path::new(""));
        let _ = remove(to);
        unmoved(path, &error)
    })?;
    Ok(false)
}

// It is the folder that refuses to have an entry taken or added.
fn unmoved(path: &Path, error: &io::Error) -> Stop {
    let folder = path
        .parent()
        .filter(|_| error.kind() == ErrorKind::PermissionDenied);
    failed(folder.unwrap_or(path), error)
}

// Moving a folder writes its `..`, which a read-only folder refuses.
fn rename(from: At, to: At) -> io::Result<()> {
    let refused = match from.folder.rename(from.name, to.folder, to.name) {
        Err(error) if error.kind() == ErrorKind::PermissionDenied => error,
        result => return result,
    };
    let found = from.folder.find(from.name)?;
    if found.file_type != FileType::Folder || !from.folder.unlock(from.name) {
        return Err(refused);
    }
    let result = from.folder.rename(from.name, to.folder, to.name);
    let moved = if result.is_ok() { to } else { from };
    moved.folder.set_permissions(moved.name, &found.permissions);
    result
}

pub(super) fn remove(at: At) -> io::Result<()> {
    remove_from(at.folder, at.name)
}

fn remove_from(folder: &Directory, name: &std::ffi::OsStr) -> io::Result<()> {
    let removed = folder.find(name).and_then(|found| {
        if found.file_type != FileType::Folder {
            return folder.remove_file(name);
        }
        if found.is_locked() {
            folder.unlock(name);
        }
        let inside = folder.inside(name)?;
        for name in inside.names()? {
            remove_from(&inside, &name)?;
        }
        folder.remove_folder(name)
    });
    match removed {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

// One of the app's own, whose path is trusted.
pub(super) fn remove_own(path: &Path) {
    if let Ok(Some(opened)) = Location::own(path).open() {
        let _ = remove(opened.at());
    }
}
