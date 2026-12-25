use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use super::folder::{FileType, Folder, Found, Identity};
use super::operations::is_staging;
use super::reason::{RENAMED_BACK, is_gone, reason, refused};
use super::workers::{self, Visited};
use super::{Matcher, Stop, Task};
use crate::model::{EntryId, Kind, Link, NewEntry, Root, Tree};
use crate::remote;

#[derive(Clone, Debug)]
pub struct ScanOptions {
    pub ignore: Arc<Matcher>,
    pub follow_links: bool,
}

pub fn scan(root: &Arc<Root>, options: &ScanOptions, task: &Task) -> Result<Tree, Stop> {
    remote::renew([root.path.as_path()])?;
    let scanner = Scanner::new(root, options, task);
    let Some(remote) = &root.remote else {
        return scanner.scan(Path::new(""), None);
    };
    let mut tree = Tree::new(root.clone(), PathBuf::new());
    remote.fill(&mut tree, &options.ignore, task)?;
    tree.sum_sizes();
    Ok(tree)
}

pub fn scan_names(
    root: &Arc<Root>,
    parent: &Path,
    names: &[OsString],
    options: &ScanOptions,
    task: &Task,
) -> Result<Tree, Stop> {
    remote::renew([root.path.join(parent).as_path()])?;
    let scanner = Scanner::new(root, options, task);
    scanner.scan(parent, Some(names))
}

struct Scanner<'a> {
    root: &'a Arc<Root>,
    options: &'a ScanOptions,
    task: &'a Task,
    known: Mutex<HashMap<Identity, Arc<Contents>>>,
    read: AtomicU32,
    repeated: AtomicUsize,
}

// Links between a few folders can unfold into more entries than any machine holds.
const MOST_REPEATED: usize = 1_000_000;

struct Visit {
    folder: PathBuf,
    identity: Option<Identity>,
    above: Option<Arc<Ancestor>>,
}

struct Ancestor {
    identity: Identity,
    above: Option<Arc<Ancestor>>,
}

// What a folder holds, whichever path leads to it.
#[derive(Clone, Default)]
struct Contents {
    items: Vec<Item>,
    error: Option<String>,
    missed: bool,
}

#[derive(Clone)]
struct Item {
    name: OsString,
    found: Result<Found, String>,
    link: Option<Link>,
    target: Option<Found>,
    read: Option<u32>,
}

struct Named {
    found: Vec<(OsString, Option<FileType>)>,
    error: Option<String>,
}

impl Named {
    // Names are asked of the folder: a disk that ignores case answers for one spelled otherwise.
    fn read(folder: &mut Folder, is_wanted: impl Fn(&OsString) -> bool) -> Self {
        let mut found = Vec::new();
        let mut error = None;
        for item in folder.names() {
            match item {
                Ok((name, _)) if is_staging(&name) || !is_wanted(&name) => {}
                Ok(item) => found.push(item),
                Err(stopped) => {
                    error = Some(reason(&stopped));
                    break;
                }
            }
        }
        found.sort_unstable_by(|(a, _), (b, _)| a.as_encoded_bytes().cmp(b.as_encoded_bytes()));
        Self { found, error }
    }
}

#[derive(Default)]
struct Listing {
    entries: Vec<NewEntry>,
    error: Option<String>,
    vanished: bool,
    missed: bool,
}

impl<'a> Scanner<'a> {
    fn new(root: &'a Arc<Root>, options: &'a ScanOptions, task: &'a Task) -> Self {
        Self {
            root,
            options,
            task,
            known: Mutex::default(),
            read: AtomicU32::new(0),
            repeated: AtomicUsize::new(0),
        }
    }

    fn scan(&self, base: &Path, names: Option<&[OsString]>) -> Result<Tree, Stop> {
        let (mut folder, above) = self.open(base).map_err(|error| {
            Stop::Failed(format!(
                "{}: {}",
                remote::name(&self.path(base)),
                reason(&error)
            ))
        })?;
        let named = Named::read(&mut folder, |name| {
            names.is_none_or(|names| names.contains(name))
        });
        let (mut tree, mut missed) = self.scan_from(&folder, above, base, named)?;
        for pause in RENAMED_BACK {
            if missed.is_empty() {
                break;
            }
            thread::sleep(pause);
            for folder in std::mem::take(&mut missed) {
                self.look_again(&mut tree, folder, names, &mut missed)?;
            }
        }
        Ok(tree)
    }

    fn open(&self, base: &Path) -> io::Result<(Folder, Option<Arc<Ancestor>>)> {
        let folder = Folder::open(&self.path(base))?;
        let mut above = None;
        if self.options.follow_links {
            let mut outer: Vec<&Path> = base.ancestors().skip(1).collect();
            while let Some(ancestor) = outer.pop() {
                let identity = Folder::open(&self.path(ancestor))?.identity()?;
                above = Some(Arc::new(Ancestor { identity, above }));
            }
            let identity = folder.identity()?;
            above = Some(Arc::new(Ancestor { identity, above }));
        }
        Ok((folder, above))
    }

    fn scan_from(
        &self,
        folder: &Folder,
        above: Option<Arc<Ancestor>>,
        base: &Path,
        named: Named,
    ) -> Result<(Tree, Vec<EntryId>), Stop> {
        let contents = self.read(folder, base, named);
        let top = self.list(contents, base.to_owned(), above.as_ref());
        let listings = workers::walk(top, |visit| self.visit(visit))?;
        let mut tree = Tree::new(self.root.clone(), base.to_owned());
        let missed = fill(&mut tree, listings);
        Ok((tree, missed))
    }

    // Something in `folder` went away while it was read: it may be back, or under another name.
    fn look_again(
        &self,
        tree: &mut Tree,
        folder: EntryId,
        names: Option<&[OsString]>,
        missed: &mut Vec<EntryId>,
    ) -> Result<(), Stop> {
        self.task.check()?;
        let relative = tree.relative_path(folder);
        let (mut opened, above) = match self.open(&relative) {
            Ok(opened) => opened,
            Err(error) => {
                if let Some(parent) = tree.parent(folder).filter(|_| is_gone(&error)) {
                    tree.remove(folder);
                    if !missed.contains(&parent) {
                        missed.push(parent);
                    }
                }
                return Ok(());
            }
        };
        let wanted = names.filter(|_| folder == Tree::ROOT);
        let named = Named::read(&mut opened, |name| {
            wanted.is_none_or(|wanted| wanted.contains(name)) && tree.child(folder, name).is_none()
        });
        if named.found.is_empty() {
            return Ok(());
        }
        let fresh: Vec<OsString> = named.found.iter().map(|(name, _)| name.clone()).collect();
        let (update, missing) = self.scan_from(&opened, above, &relative, named)?;
        let moved = tree.replace_children(folder, &fresh, &update);
        missed.extend(missing.into_iter().map(|id| match id {
            Tree::ROOT => folder,
            id => moved(id),
        }));
        Ok(())
    }

    fn visit(&self, visit: Visit) -> Result<(Listing, Vec<Visit>), Stop> {
        self.task.check()?;
        let listed = match self.options.follow_links {
            true => self.visit_known(&visit)?,
            false => Folder::open(&self.path(&visit.folder)).map(|mut folder| {
                let contents = {
                    let named = Named::read(&mut folder, |_| true);
                    self.read(&folder, &visit.folder, named)
                };
                self.list(contents, visit.folder, None)
            }),
        };
        Ok(listed.unwrap_or_else(|error| {
            let listing = Listing {
                vanished: is_gone(&error),
                error: Some(reason(&error)),
                ..Listing::default()
            };
            (listing, Vec::new())
        }))
    }

    fn visit_known(&self, visit: &Visit) -> Result<io::Result<(Listing, Vec<Visit>)>, Stop> {
        let known = visit.identity.as_ref().and_then(|identity| {
            let contents = self.known().get(identity)?.clone();
            Some((identity.to_owned(), contents, true))
        });
        let found = known.map_or_else(|| self.read_new(&visit.folder), Ok);
        let (identity, contents, repeated) = match found {
            Ok(found) => found,
            Err(error) => return Ok(Err(error)),
        };
        let above = Arc::new(Ancestor {
            identity,
            above: visit.above.clone(),
        });
        let contents = Contents::clone(&contents);
        let listed = self.list(contents, visit.folder.clone(), Some(&above));
        if repeated {
            let count = listed.0.entries.len();
            if self.repeated.fetch_add(count, Ordering::Relaxed) + count > MOST_REPEATED {
                let path = self.path(&visit.folder);
                let path = path.canonicalize().unwrap_or(path);
                return Err(refused(&path, "Links repeat more than a million entries"));
            }
        }
        Ok(Ok(listed))
    }

    fn read_new(&self, relative: &Path) -> io::Result<(Identity, Arc<Contents>, bool)> {
        let mut folder = Folder::open(&self.path(relative))?;
        let identity = folder.identity()?;
        if let Some(contents) = self.known().get(&identity) {
            return Ok((identity, contents.clone(), true));
        }
        let mut contents = {
            let named = Named::read(&mut folder, |_| true);
            self.read(&folder, relative, named)
        };
        for item in &mut contents.items {
            if let Ok(found) = &mut item.found {
                found.settle_identity(&identity, &item.name);
            }
        }
        let contents = Arc::new(contents);
        match self.known().entry(identity.to_owned()) {
            Entry::Occupied(known) => Ok((identity, known.get().clone(), true)),
            Entry::Vacant(place) => {
                place.insert(contents.clone());
                Ok((identity, contents, false))
            }
        }
    }

    fn known(&self) -> MutexGuard<'_, HashMap<Identity, Arc<Contents>>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn path(&self, relative: &Path) -> PathBuf {
        if relative.as_os_str().is_empty() {
            self.root.path.clone()
        } else {
            self.root.path.join(relative)
        }
    }

    fn read(&self, folder: &Folder, relative: &Path, named: Named) -> Contents {
        let Named { found, error } = named;
        let mut contents = Contents {
            error,
            ..Contents::default()
        };
        contents.items.reserve_exact(found.len());
        let mut path = relative.to_owned();
        for (name, known) in found {
            path.push(&name);
            // Followed, a folder may be reached by another path, which is not ignored.
            let is_ignored = |found| !self.options.follow_links && self.is_ignored(&path, found);
            if !known.is_some_and(is_ignored) {
                match self.read_item(folder, name) {
                    Some(item) => {
                        let found = item.found.as_ref();
                        if known.is_some() || !found.is_ok_and(|found| is_ignored(found.file_type))
                        {
                            contents.items.push(item);
                        }
                    }
                    None => contents.missed = true,
                }
            }
            path.pop();
        }
        contents
    }

    fn read_item(&self, folder: &Folder, name: OsString) -> Option<Item> {
        let found = match folder.find(&name) {
            Err(error) if is_gone(&error) => return None,
            found => found.map_err(|error| reason(&error)),
        };
        let mut link = None;
        let mut target = None;
        if found
            .as_ref()
            .is_ok_and(|found| found.file_type == FileType::Symlink)
        {
            target = folder.find_target(&name).ok();
            link = Some(Link {
                target: folder.read_link(&name).unwrap_or_default(),
                broken: target.is_none(),
            });
        }
        Some(Item {
            name,
            found,
            link,
            target,
            read: (self.options.follow_links).then(|| self.read.fetch_add(1, Ordering::Relaxed)),
        })
    }

    fn list(
        &self,
        contents: Contents,
        mut path: PathBuf,
        above: Option<&Arc<Ancestor>>,
    ) -> (Listing, Vec<Visit>) {
        let mut folders = Vec::new();
        let mut entries = Vec::new();
        for item in contents.items {
            let Item {
                name,
                found,
                mut link,
                target,
                read,
            } = item;
            path.push(&name);
            if self.options.follow_links
                && let Ok(found) = &found
                && self.is_ignored(&path, found.file_type)
            {
                path.pop();
                continue;
            }
            let followed = target.filter(|target| {
                self.options.follow_links && !closes_loop(above.map(Arc::as_ref), target)
            });
            let leads_to = followed.as_ref().map(|target| target.identity.to_owned());
            if leads_to.is_some() {
                link = None;
            }
            let mut entry = NewEntry {
                name,
                kind: Kind::Unreadable,
                size: 0,
                modified_ms: 0,
                link,
                followed: leads_to,
                read,
                error: None,
            };
            match followed.map_or(found, Ok) {
                Ok(found) => {
                    entry.kind = found.file_type.kind();
                    entry.modified_ms = found.modified_ms;
                    if matches!(found.file_type, FileType::File | FileType::Symlink) {
                        entry.size = found.size;
                    }
                    if found.file_type == FileType::Folder {
                        folders.push(Visit {
                            folder: path.clone(),
                            identity: self.options.follow_links.then_some(found.identity),
                            above: above.cloned(),
                        });
                    }
                }
                Err(error) => entry.error = Some(error),
            }
            path.pop();
            entries.push(entry);
        }
        self.task.add_scanned(entries.len() as u64);
        let listing = Listing {
            entries,
            error: contents.error,
            vanished: false,
            missed: contents.missed,
        };
        (listing, folders)
    }

    fn is_ignored(&self, relative: &Path, found: FileType) -> bool {
        (self.options.ignore).is_ignored(relative, found == FileType::Folder)
    }
}

fn closes_loop(above: Option<&Ancestor>, target: &Found) -> bool {
    target.file_type == FileType::Folder
        && std::iter::successors(above, |ancestor| ancestor.above.as_deref())
            .any(|ancestor| ancestor.identity == target.identity)
}

// Answers with the folders something vanished from.
fn fill(tree: &mut Tree, mut listings: Vec<Visited<Listing>>) -> Vec<EntryId> {
    let mut missed = Vec::new();
    let mut pending: Vec<(EntryId, usize)> = vec![(Tree::ROOT, 0)];
    let mut below = Vec::new();
    while let Some((folder, index)) = pending.pop() {
        let Visited { found, first_below } = &mut listings[index];
        if let Some(error) = found.error.take() {
            tree.set_error(folder, error);
        }
        let mut entries = std::mem::take(&mut found.entries);
        let mut next = *first_below;
        let mut is_missed = found.missed;
        below.clear();
        entries.retain(|entry| {
            if entry.kind != Kind::Folder {
                return true;
            }
            next += 1;
            let kept = !listings[next - 1].found.vanished;
            if kept {
                below.push(next - 1);
            }
            is_missed |= !kept;
            kept
        });
        if is_missed {
            missed.push(folder);
        }
        let mut below = below.iter();
        for id in tree.set_children(folder, entries) {
            if tree.kind(id) == Kind::Folder
                && let Some(&index) = below.next()
            {
                pending.push((id, index));
            }
        }
    }
    tree.sum_sizes();
    missed
}
