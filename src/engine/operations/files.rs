use std::ffi::OsString;
use std::fs::{File, FileTimes, Metadata, Permissions};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::directory::{Details, Directory};
use super::location::{At, Links, Location, enter};
use super::staging::is_staging;
use super::sync::{Syncs, sync};
use crate::engine::folder::{FileType, milliseconds};
use crate::engine::reason::{failed, refused};
use crate::engine::{Stop, Task};
use crate::remote;

const CHUNK: u64 = 16 * 1024 * 1024;

pub(super) const CHANGED_SINCE: &str = "It changed since";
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

    // The first entry at `path` or below that is not the same in both. Names are sorted.
    pub fn find_change(&self, now: &Self, path: &Path) -> Option<PathBuf> {
        let (Self::Folder(before), Self::Folder(after)) = (self, now) else {
            return (!self.is_same(now, path)).then(|| path.to_owned());
        };
        for ((name, before), (other, now)) in before.iter().zip(after) {
            if name != other {
                return Some(path.join(name.min(other)));
            }
            if let Some(changed) = before.find_change(now, &path.join(name)) {
                return Some(changed);
            }
        }
        let same = before.len().min(after.len());
        let more = before.get(same).or(after.get(same));
        more.map(|(name, _)| path.join(name))
    }

    // The first entry at `path` or below that is no longer there.
    pub fn find_missing(&self, now: &Self, path: &Path) -> Option<PathBuf> {
        if *now == Self::Absent && *self != Self::Absent {
            return Some(path.to_owned());
        }
        let (Self::Folder(before), Self::Folder(after)) = (self, now) else {
            return None;
        };
        before.iter().find_map(|(name, before)| {
            let now = after.iter().find(|(other, _)| other == name);
            let now = now.map_or(&Self::Absent, |(_, now)| now);
            before.find_missing(now, &path.join(name))
        })
    }

    fn is_same(&self, now: &Self, path: &Path) -> bool {
        let dates = match (self, now) {
            (
                Self::File { size, modified },
                Self::File {
                    size: now_size,
                    modified: now_modified,
                },
            ) if size == now_size => modified.zip(*now_modified),
            _ => None,
        };
        self == now
            || dates.is_some_and(|(shown, now)| {
                remote::same_date(path, milliseconds(shown), milliseconds(now))
            })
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

// `relative` is `from` below its compared folder. Failing leaves the folders and whole files made.
pub(super) fn copy(
    from: At,
    to: At,
    relative: &Path,
    links: &Links,
    task: &Task,
    syncs: &mut Syncs,
) -> Result<(), Stop> {
    let copy = Copy {
        links,
        task,
        syncs,
        taken: Taken::Refuse,
        keeps_owner: false,
    };
    copy.start(from, to, relative)
}

// One of the app's own, or of no link followed.
pub(super) fn copy_plain(from: At, to: At, task: &Task, syncs: &mut Syncs) -> Result<(), Stop> {
    let copy = Copy {
        links: &Links::default(),
        task,
        syncs,
        taken: Taken::Refuse,
        keeps_owner: true,
    };
    copy.start(from, to, Path::new(""))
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
    syncs: &'a mut Syncs,
    taken: Taken,
    keeps_owner: bool,
}

impl Copy<'_> {
    fn start(mut self, from: At, to: At, relative: &Path) -> Result<(), Stop> {
        if find(to)?.is_some() {
            return Err(refused(to.path, "Already exists"));
        }
        self.run(from, to, relative)
    }

    fn check(&self, result: io::Result<()>, from: At, to: At) -> Result<(), Stop> {
        match result {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(failed(to.path, &error)),
            Err(_) if self.taken == Taken::Refuse => Err(refused(from.path, SPELLED_ALIKE)),
            _ => Ok(()),
        }
    }

    fn run(&mut self, from: At, to: At, relative: &Path) -> Result<(), Stop> {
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
        &mut self,
        from: At,
        to: At,
        relative: &Path,
        inside: &Directory,
        found: Details,
    ) -> Result<(), Stop> {
        let made = to.folder.create_folder(to.name, false);
        #[cfg(unix)]
        let is_new = made.is_ok();
        self.check(made, from, to)?;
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
        let handle = copied.handle();
        // One that stayed has its own.
        #[cfg(unix)]
        if is_new
            && self.keeps_owner
            && let Some(folder) = &handle
            && let Some(old) = inside.handle().and_then(|inside| inside.metadata().ok())
        {
            give_owner(folder, &old);
        }
        copied.finish(found.modified, found.permissions);
        handle.map_or(Ok(()), |handle| self.syncs.add(handle, to.path))
    }

    fn copy_file(&mut self, from: At, to: At, source: File) -> Result<(), Stop> {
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
        if let Err(stop) = self.fill(&mut target, source, to.path) {
            drop(target);
            let _ = to.folder.remove_file(to.name);
            return Err(stop);
        }
        let permissions = take_over(&target, &found, self.keeps_owner);
        // Some file systems hold neither permissions nor times: the content is still worth copying.
        let _ = target.set_permissions(permissions);
        if let Ok(modified) = found.modified() {
            let _ = target.set_times(FileTimes::new().set_modified(modified));
        }
        self.syncs.add(target, to.path)
    }

    fn fill(&mut self, target: &mut File, mut source: File, path: &Path) -> Result<(), Stop> {
        loop {
            self.task.check()?;
            let copied = io::copy(&mut (&mut source).take(CHUNK), target)
                .map_err(|error| failed(path, &error))?;
            if copied == 0 {
                return Ok(());
            }
            self.syncs.wrote(target, path, copied)?;
        }
    }
}

pub(super) fn read(at: At) -> Result<(Vec<u8>, Metadata), Stop> {
    let read = || {
        let mut file = at.folder.read(at.name, None)?;
        let mut content = Vec::new();
        file.read_to_end(&mut content)?;
        Ok((content, file.metadata()?))
    };
    read().map_err(|error| failed(at.path, &error))
}

// `old` is the file this one takes the place of.
pub(super) fn write(to: At, content: &[u8], old: &Metadata) -> Result<(), Stop> {
    let write = || {
        let mut target = to.folder.create(to.name)?;
        io::Write::write_all(&mut target, content)?;
        let _ = target.set_permissions(take_over(&target, old, true));
        sync(&target)
    };
    write().map_err(|error| failed(to.path, &error))
}

// Only root may give a file away: the group alone is the next best.
// Before the permissions are set: a change of owner clears setuid and setgid.
#[cfg(unix)]
fn give_owner(target: &File, old: &Metadata) {
    use std::os::unix::fs::{MetadataExt, fchown};

    if fchown(target, Some(old.uid()), Some(old.gid())).is_err() {
        let _ = fchown(target, None, Some(old.gid()));
    }
}

// The permissions of `old` that `target` may have: no setuid or setgid for another owner or group.
#[cfg_attr(not(unix), allow(unused_variables))]
fn take_over(target: &File, old: &Metadata, keeps_owner: bool) -> Permissions {
    #[allow(unused_mut)]
    let mut permissions = old.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        if keeps_owner {
            give_owner(target, old);
        }
        let new = target.metadata().ok();
        let mut mode = permissions.mode();
        if new.as_ref().is_none_or(|new| new.uid() != old.uid()) {
            mode &= !0o4000;
        }
        if new.is_none_or(|new| new.gid() != old.gid()) {
            mode &= !0o2000;
        }
        permissions.set_mode(mode);
    }
    permissions
}

// Gives back what the app holds, which goes only once it has arrived.
pub(super) fn give_back(from: At, to: At) -> Result<(), Stop> {
    match rename(from, to) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == ErrorKind::CrossesDevices => {}
        Err(error) => return Err(unmoved(to.path, &error)),
    }
    let mut syncs = Syncs::default();
    copy_plain(from, to, &Task::default(), &mut syncs)
        .and_then(|()| syncs.finish())
        .inspect_err(|_| {
            let _ = take_back(to, from);
        })?;
    let _ = remove(from);
    Ok(())
}

// Removes of `copy` what `source` holds too, byte for byte: a disk may not keep dates as given.
fn take_back(copy: At, source: At) -> io::Result<()> {
    let made = copy.folder.find(copy.name)?;
    if made.file_type != source.folder.find(source.name)?.file_type {
        return Ok(());
    }
    match made.file_type {
        FileType::Folder => {
            if made.is_locked() {
                copy.folder.unlock(copy.name);
            }
            let inside = copy.folder.inside(copy.name)?;
            let held = source.folder.inside(source.name)?;
            for name in inside.names()? {
                let paths = (copy.path.join(&name), source.path.join(&name));
                let child = At {
                    folder: &inside,
                    name: &name,
                    path: &paths.0,
                };
                let from = At {
                    folder: &held,
                    name: &name,
                    path: &paths.1,
                };
                // What stays keeps its folders, and the rest still goes.
                let _ = take_back(child, from);
            }
            copy.folder.remove_folder(copy.name)
        }
        FileType::File => {
            let one = copy.folder.read(copy.name, None)?;
            let other = source.folder.read(source.name, None)?;
            match same_bytes(one, other)? {
                true => copy.folder.remove_file(copy.name),
                false => Ok(()),
            }
        }
        FileType::Symlink => {
            match copy.folder.read_link(copy.name)? == source.folder.read_link(source.name)? {
                true => copy.folder.remove_file(copy.name),
                false => Ok(()),
            }
        }
        FileType::Special => Ok(()),
    }
}

fn same_bytes(mut one: File, mut other: File) -> io::Result<bool> {
    let (mut mine, mut theirs) = (Vec::new(), Vec::new());
    loop {
        mine.clear();
        theirs.clear();
        (&mut one).take(CHUNK).read_to_end(&mut mine)?;
        (&mut other).take(CHUNK).read_to_end(&mut theirs)?;
        if mine != theirs || mine.is_empty() {
            return Ok(mine == theirs);
        }
    }
}

// Puts back what `remove_known` had time to remove of `to`: what is still there stays.
pub(super) fn complete(from: At, to: At) -> Result<(), Stop> {
    let mut syncs = Syncs::default();
    let mut copy = Copy {
        links: &Links::default(),
        task: &Task::default(),
        syncs: &mut syncs,
        taken: Taken::Keep,
        keeps_owner: true,
    };
    copy.run(from, to, Path::new(""))?;
    syncs.finish()
}

// It is the folder that refuses to have an entry taken or added.
pub(super) fn unmoved(path: &Path, error: &io::Error) -> Stop {
    let folder = path
        .parent()
        .filter(|_| error.kind() == ErrorKind::PermissionDenied);
    failed(folder.unwrap_or(path), error)
}

// Moving a folder writes its `..`, which a read-only folder refuses.
pub(super) fn rename(from: At, to: At) -> io::Result<()> {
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

// Removes nothing but what `known` tells: it stops at an entry that changed or appeared since.
pub(super) fn remove_known(at: At, known: &Stamp) -> Result<(), Stop> {
    let unremoved = |error| unmoved(at.path, &error);
    let Stamp::Folder(children) = known else {
        return match Stamp::read(at) {
            Stamp::Absent => Ok(()),
            now if known.is_same(&now, at.path) => {
                at.folder.remove_file(at.name).map_err(unremoved)
            }
            _ => Err(refused(at.path, CHANGED_SINCE)),
        };
    };
    let Some(found) = find(at)? else {
        return Ok(());
    };
    if found.file_type != FileType::Folder {
        return Err(refused(at.path, CHANGED_SINCE));
    }
    if found.is_locked() {
        at.folder.unlock(at.name);
    }
    let inside = at.folder.inside(at.name).map_err(unremoved)?;
    for (name, known) in children {
        let child = At {
            folder: &inside,
            name,
            path: &at.path.join(name),
        };
        remove_known(child, known)?;
    }
    at.folder.remove_folder(at.name).map_err(|error| {
        match inside
            .names()
            .ok()
            .and_then(|names| names.into_iter().next())
        {
            Some(name) => refused(&at.path.join(name), CHANGED_SINCE),
            None => unremoved(error),
        }
    })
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
