use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::directory::{CHANGED, Details, Directory, identity_of};
use super::files::{self, Stamp};
use super::location::{At, Links, Location, enter};
use super::{Setting, location};
use crate::engine::folder::{FileType, milliseconds};
use crate::engine::reason::{failed, refused};
use crate::engine::{Stop, Task, contents};
use crate::model::{EntryId, Kind, Tree};
use crate::remote;
use crate::side::{Side, Sides};

#[derive(Debug)]
pub(super) struct Step {
    pub location: Location,
    pub source: Option<Location>,
    pub shown: Stamp,
}

// A compared folder as the screen shows it.
pub(super) struct Scanned {
    tree: Arc<Tree>,
    links: Links,
}

impl Scanned {
    pub fn new(tree: Arc<Tree>) -> Self {
        let links = tree
            .followed()
            .map(|(path, identity)| (path, identity.to_owned()))
            .collect();
        Self {
            links: Arc::new(links),
            tree,
        }
    }

    pub fn below(&self, path: &Path) -> Option<Location> {
        let relative = path.strip_prefix(&self.tree.root().path).ok()?;
        Some(self.location(relative))
    }

    pub fn location(&self, relative: &Path) -> Location {
        Location {
            root: self.tree.root().path.clone(),
            relative: relative.to_owned(),
            links: Arc::clone(&self.links),
        }
    }
}

pub(super) struct Plan<'a> {
    sides: &'a Sides<Scanned>,
    to: Side,
    setting: &'a Setting,
    task: &'a Task,
    pub steps: Vec<Step>,
    lost: u32,
    listed: HashMap<PathBuf, HashSet<OsString>>,
    reached: HashSet<PathBuf>,
}

struct Found {
    details: Details,
    is_link: bool,
}

impl Found {
    fn is_folder(&self) -> bool {
        self.details.file_type == FileType::Folder
    }

    fn is_file(&self) -> bool {
        self.details.file_type == FileType::File
    }
}

#[derive(Default)]
struct Contents {
    files: u32,
    has_ignored: bool,
}

impl<'a> Plan<'a> {
    pub fn new(sides: &'a Sides<Scanned>, to: Side, setting: &'a Setting, task: &'a Task) -> Self {
        Self {
            sides,
            to,
            setting,
            task,
            steps: Vec::new(),
            lost: 0,
            listed: HashMap::new(),
            reached: HashSet::new(),
        }
    }

    // A link above either entry is what to name, before what else it causes.
    pub fn refuse_links(&self, source: &Path, target: &Path) -> Result<(), Stop> {
        self.sides[self.to.other()].location(source).nearest()?;
        self.sides[self.to].location(target).nearest()?;
        Ok(())
    }

    pub fn copy(&mut self, source: &Path, target: &Path) -> Result<(), Stop> {
        let from = self.sides[self.to.other()].location(source);
        let opened = from.open()?;
        let opened = opened.ok_or_else(|| refused(&from.path(), "No longer there"))?;
        match self.sides[self.to].location(target).open()? {
            Some(to) => self.put(opened.at(), source, to.at(), target),
            None => {
                files::find(opened.at())?
                    .ok_or_else(|| refused(&from.path(), "No longer there"))?;
                self.create(source, target);
                Ok(())
            }
        }
    }

    pub fn delete(&mut self, target: &Path, announced: &[PathBuf]) -> Result<(), Stop> {
        let to = self.sides[self.to].location(target);
        let gone = || refused(&to.path(), "No longer there");
        let opened = to.open()?.ok_or_else(gone)?;
        let found = files::find(opened.at())?.ok_or_else(gone)?;
        self.lost += self.contents(opened.at(), target, &found)?.files;
        self.replace(opened.at(), target, None)?;
        // Read from what is about to be removed: nothing turns up in between.
        let mut ignored = Vec::new();
        if let Some(step) = self.steps.last() {
            self.ignored_in(&step.shown, target, &mut ignored);
        }
        let unnamed = ignored.iter().find(|path| {
            let below = path.strip_prefix(target).unwrap_or(path);
            !announced.iter().any(|named| below.starts_with(named))
        });
        match unnamed {
            Some(path) => Err(refused(
                &self.sides[self.to].location(path).path(),
                "It holds ignored files the question did not name",
            )),
            None => Ok(()),
        }
    }

    pub fn ignored_under(&self, target: &Path) -> Vec<PathBuf> {
        let mut ignored = Vec::new();
        if let Ok(Some(opened)) = self.sides[self.to].location(target).open()
            && let Ok(Some(found)) = files::find(opened.at())
            && found.file_type == FileType::Folder
        {
            self.search_ignored(opened.at(), target, &mut ignored);
        }
        let mut below: Vec<PathBuf> = ignored
            .iter()
            .filter_map(|path| Some(path.strip_prefix(target).ok()?.to_owned()))
            .collect();
        below.sort_by_key(|path| (path.components().count(), path.clone()));
        below
    }

    // What cannot be read is left out: the deletion looks again before it removes anything.
    fn search_ignored(&self, at: At, target: &Path, ignored: &mut Vec<PathBuf>) {
        if self.task.check().is_err() {
            return;
        }
        let Ok(folder) = open(at) else {
            return;
        };
        for name in folder.names().unwrap_or_default() {
            let entry = At {
                folder: &folder,
                name: &name,
                path: &at.path.join(&name),
            };
            let Ok(Some(found)) = files::find(entry) else {
                continue;
            };
            let target = target.join(&name);
            let is_folder = found.file_type == FileType::Folder;
            if self.setting.ignore.is_ignored(&target, is_folder) {
                ignored.push(target);
            } else if is_folder {
                self.search_ignored(entry, &target, ignored);
            }
        }
    }

    fn ignored_in(&self, stamp: &Stamp, target: &Path, ignored: &mut Vec<PathBuf>) {
        let Stamp::Folder(children) = stamp else {
            return;
        };
        for (name, stamp) in children {
            let target = target.join(name);
            let is_folder = matches!(stamp, Stamp::Folder(_));
            if self.setting.ignore.is_ignored(&target, is_folder) {
                ignored.push(target);
            } else {
                self.ignored_in(stamp, &target, ignored);
            }
        }
    }

    pub fn clear(&mut self, target: &Path) -> Result<(), Stop> {
        let to = self.sides[self.to].location(target);
        let gone = || refused(&to.path(), "No longer there");
        let opened = to.open()?.ok_or_else(gone)?;
        files::find(opened.at())?.ok_or_else(gone)?;
        self.remove(opened.at(), target)?;
        if self.steps.is_empty() {
            return Err(refused(&to.path(), "It holds only ignored files"));
        }
        Ok(())
    }

    pub fn refuse_more_than(&self, announced: u32, path: &Path) -> Result<(), Stop> {
        if self.lost > announced {
            return Err(refused(
                path,
                "It holds more files than shown, refresh first",
            ));
        }
        Ok(())
    }

    fn put(&mut self, from: At, source: &Path, to: At, target: &Path) -> Result<(), Stop> {
        self.task.check()?;
        let found = self
            .find(self.to.other(), from, source)?
            .ok_or_else(|| refused(from.path, "No longer there"))?;
        let Some(replaced) = self.find(self.to, to, target)? else {
            self.create(source, target);
            return Ok(());
        };
        let holds_files = replaced.is_folder() && !replaced.is_link;
        if self.setting.ignore.is_ignored(target, holds_files) {
            return Ok(());
        }
        if !self.is_listed(to, target)? {
            return Err(refused(to.path, files::SPELLED_ALIKE));
        }
        if found.is_folder() && replaced.is_folder() {
            let from = self.enter(self.to.other(), from, source)?;
            let to = self.enter(self.to, to, target)?;
            return self.merge(&from, source, &to, target);
        }
        if holds_files {
            let contents = self.contents(to, target, &replaced.details)?;
            if contents.has_ignored {
                return Err(refused(
                    to.path,
                    "It holds ignored files, which are never removed",
                ));
            }
            self.lost += contents.files;
        } else if found.is_folder() && !replaced.is_link {
            self.lost += 1;
        }
        if self.same(from, &found, to, &replaced)? {
            return Ok(());
        }
        if found.is_file() && replaced.is_file() && replaced.is_link {
            return self.write_behind(to, target, source);
        }
        self.replace(to, target, Some(source))
    }

    // Each folder is read once: a merge asks for all its names.
    fn is_listed(&mut self, at: At, target: &Path) -> Result<bool, Stop> {
        let folder = target.parent().unwrap_or(Path::new(""));
        if !self.listed.contains_key(folder) {
            let names = at.folder.names().map_err(|error| {
                let path = at.path.parent().unwrap_or(at.path);
                failed(path, &error)
            })?;
            self.listed
                .insert(folder.to_owned(), names.into_iter().collect());
        }
        Ok(self.listed[folder].contains(at.name))
    }

    fn merge(
        &mut self,
        from: &Directory,
        source: &Path,
        to: &Directory,
        target: &Path,
    ) -> Result<(), Stop> {
        let paths = Sides::from_fn(|side| {
            let relative = if side == self.to { target } else { source };
            self.sides[side].location(relative).path()
        });
        let (from_path, to_path) = (&paths[self.to.other()], &paths[self.to]);
        if Side::ALL
            .into_iter()
            .any(|side| !self.sides[side].links.is_empty())
        {
            refuse_nested(from_path, to_path)?;
        }
        let list =
            |folder: &Directory, path: &Path| folder.names().map_err(|error| failed(path, &error));
        let mut kept = HashSet::new();
        for name in list(from, from_path)? {
            let source = source.join(&name);
            let target = self
                .partner(&source, self.to)
                .filter(|partner| partner.parent() == Some(target))
                .filter(|partner| from.find(partner.file_name().unwrap_or_default()).is_err())
                .map_or_else(|| target.join(&name), Path::to_owned);
            let new = target.file_name().unwrap_or_default();
            let entry = At {
                folder: from,
                name: &name,
                path: &from_path.join(&name),
            };
            let replaced = At {
                folder: to,
                name: new,
                path: &to_path.join(new),
            };
            self.put(entry, &source, replaced, &target)?;
            kept.insert(target);
        }
        for name in list(to, to_path)? {
            let target = target.join(&name);
            if kept.contains(&target) {
                continue;
            }
            let source = self
                .partner(&target, self.to.other())
                .filter(|partner| partner.parent() == Some(source))
                .map_or_else(|| source.join(&name), Path::to_owned);
            let gone = source.file_name().unwrap_or_default();
            if self.sides[self.to.other()].tree.find(&source).is_some() && from.find(gone).is_err()
            {
                return Err(refused(&from_path.join(gone), CHANGED));
            }
            let entry = At {
                folder: to,
                name: &name,
                path: &to_path.join(&name),
            };
            self.remove(entry, &target)?;
        }
        Ok(())
    }

    fn remove(&mut self, at: At, target: &Path) -> Result<(), Stop> {
        let Some(found) = files::find(at)? else {
            return Ok(());
        };
        let is_folder = found.file_type == FileType::Folder;
        if self.setting.ignore.is_ignored(target, is_folder) {
            return Ok(());
        }
        let contents = self.contents(at, target, &found)?;
        if !contents.has_ignored {
            self.lost += contents.files;
            return self.replace(at, target, None);
        }
        let folder = open(at)?;
        for name in names(&folder, at.path)? {
            let entry = At {
                folder: &folder,
                name: &name,
                path: &at.path.join(&name),
            };
            self.remove(entry, &target.join(&name))?;
        }
        Ok(())
    }

    fn contents(&self, at: At, target: &Path, found: &Details) -> Result<Contents, Stop> {
        self.task.check()?;
        if found.file_type != FileType::Folder {
            return Ok(Contents {
                files: 1,
                has_ignored: false,
            });
        }
        let folder = open(at)?;
        let mut contents = Contents::default();
        for name in names(&folder, at.path)? {
            let entry = At {
                folder: &folder,
                name: &name,
                path: &at.path.join(&name),
            };
            let Some(found) = files::find(entry)? else {
                continue;
            };
            let target = target.join(&name);
            let is_folder = found.file_type == FileType::Folder;
            if self.setting.ignore.is_ignored(&target, is_folder) {
                contents.has_ignored = true;
            } else {
                let inside = self.contents(entry, &target, &found)?;
                contents.files += inside.files;
                contents.has_ignored |= inside.has_ignored;
            }
        }
        Ok(contents)
    }

    fn partner(&self, path: &Path, side: Side) -> Option<&Path> {
        self.setting
            .pairs
            .iter()
            .find(|pair| pair[side.other()] == path)
            .map(|pair| pair[side].as_path())
    }

    fn find(&self, side: Side, at: At, relative: &Path) -> Result<Option<Found>, Stop> {
        let Some(details) = files::find(at)? else {
            return Ok(None);
        };
        let is_link = details.file_type == FileType::Symlink;
        let followed = self.sides[side].links.get(relative);
        let details = match followed.filter(|_| is_link) {
            Some(identity) => at
                .folder
                .find_target(at.name, identity)
                .map_err(|error| failed(at.path, &error))?,
            None => details,
        };
        Ok(Some(Found { details, is_link }))
    }

    fn enter(&self, side: Side, at: At, relative: &Path) -> Result<Directory, Stop> {
        let followed = self.sides[side].links.get(relative);
        enter(at.folder, at.name, followed, || at.path.to_owned())?
            .ok_or_else(|| refused(at.path, "No longer there"))
    }

    fn same(&self, from: At, found: &Found, to: At, replaced: &Found) -> Result<bool, Stop> {
        let (one, other) = (&found.details, &replaced.details);
        if one.file_type == FileType::Symlink && other.file_type == FileType::Symlink {
            return Ok(Stamp::read(from) == Stamp::read(to));
        }
        let alike = found.is_file()
            && replaced.is_file()
            && one.size == other.size
            && one.permissions == other.permissions
            && one.modified == other.modified;
        Ok(alike && contents::same_files(&Sides::new(from.path, to.path), self.task)?)
    }

    fn create(&mut self, source: &Path, target: &Path) {
        self.steps.push(Step {
            location: self.sides[self.to].location(target),
            source: Some(self.sides[self.to.other()].location(source)),
            shown: Stamp::Absent,
        });
    }

    fn replace(&mut self, at: At, target: &Path, source: Option<&Path>) -> Result<(), Stop> {
        let scanned = &self.sides[self.to];
        let shown = Stamp::read(at);
        let entry = scanned.tree.find(target);
        if let Some(changed) = self.find_change(entry, &shown, target) {
            return Err(refused(&scanned.location(&changed).path(), CHANGED));
        }
        self.step(scanned.location(target), source, shown)
    }

    // The link stays, and the file it leads to is replaced.
    fn write_behind(&mut self, at: At, target: &Path, source: &Path) -> Result<(), Stop> {
        let scanned = &self.sides[self.to];
        let location = std::fs::canonicalize(at.path)
            .map(|path| Location::real(&path))
            .map_err(|error| failed(at.path, &error))?;
        let shown = location.stamp()?;
        let unchanged = scanned.tree.find(target).is_some_and(|entry| {
            let leads_there = identity_of(&location.path()).ok();
            leads_there.as_ref() == scanned.links.get(target)
                && self.is_shown(entry, &shown, &location.path())
        });
        if !unchanged {
            return Err(refused(at.path, CHANGED));
        }
        self.step(location, Some(source), shown)
    }

    fn step(
        &mut self,
        location: Location,
        source: Option<&Path>,
        shown: Stamp,
    ) -> Result<(), Stop> {
        // Through links, two rows may be one entry: the second would undo the first.
        if !self.sides[self.to].links.is_empty() {
            let path = location.path();
            let real = path
                .parent()
                .and_then(|folder| Some(folder.canonicalize().ok()?.join(path.file_name()?)));
            if real.is_some_and(|real| !self.reached.insert(real)) {
                return Err(refused(&path, "Another link leads there too"));
            }
        }
        self.steps.push(Step {
            location,
            source: source.map(|source| self.sides[self.to.other()].location(source)),
            shown,
        });
        Ok(())
    }

    // What `stamp` holds that the scan had not seen, or not as it is now.
    fn find_change(&self, entry: Option<EntryId>, stamp: &Stamp, target: &Path) -> Option<PathBuf> {
        let scanned = &self.sides[self.to];
        let Some(entry) = entry else {
            let is_folder = matches!(stamp, Stamp::Folder(_));
            let is_new =
                *stamp != Stamp::Absent && !self.setting.ignore.is_ignored(target, is_folder);
            return is_new.then(|| target.to_owned());
        };
        let was_followed = scanned.links.contains_key(target);
        let is_shown = match stamp {
            Stamp::Link(_) if was_followed => {
                let leads_to = identity_of(&scanned.location(target).path()).ok();
                leads_to.as_ref() == scanned.links.get(target)
            }
            stamp => !was_followed && self.is_shown(entry, stamp, &scanned.location(target).path()),
        };
        if !is_shown {
            return Some(target.to_owned());
        }
        let Stamp::Folder(children) = stamp else {
            return None;
        };
        children.iter().find_map(|(name, stamp)| {
            let child = scanned.tree.child(entry, name);
            self.find_change(child, stamp, &target.join(name))
        })
    }

    fn is_shown(&self, entry: EntryId, stamp: &Stamp, path: &Path) -> bool {
        let tree = &self.sides[self.to].tree;
        match stamp {
            Stamp::Absent => true,
            Stamp::File { size, modified } => {
                let same_date = modified.is_some_and(|modified| {
                    remote::same_date(path, tree.modified_ms(entry), milliseconds(modified))
                });
                tree.kind(entry) == Kind::File && tree.size(entry) == *size && same_date
            }
            Stamp::Link(target) => tree.link(entry).is_some_and(|link| link.target == *target),
            Stamp::Folder(_) => tree.kind(entry) == Kind::Folder,
            Stamp::Special => tree.kind(entry) == Kind::Special,
            Stamp::Unknown => tree.kind(entry) == Kind::Unreadable,
        }
    }
}

// A followed link may lead into the folder being merged: what is removed there would be its own.
fn refuse_nested(from: &Path, to: &Path) -> Result<(), Stop> {
    let (Ok(real_from), Ok(real_to)) = (from.canonicalize(), to.canonicalize()) else {
        return Ok(());
    };
    if real_from != real_to && (real_from.starts_with(&real_to) || real_to.starts_with(&real_from))
    {
        return Err(refused(from, "One side is inside the other"));
    }
    Ok(())
}

fn open(at: At) -> Result<Directory, Stop> {
    location::enter(at.folder, at.name, None, || at.path.to_owned())?
        .ok_or_else(|| refused(at.path, "No longer there"))
}

fn names(folder: &Directory, path: &Path) -> Result<Vec<OsString>, Stop> {
    folder.names().map_err(|error| failed(path, &error))
}
