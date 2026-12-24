use std::collections::HashSet;
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::folder::{FileType, Folder, Found, Identity};
use super::operations::is_staging;
use super::reason::reason;
use super::workers::{self, Visited};
use super::{Matcher, Stop, Task};
use crate::model::{EntryId, Kind, Link, NewEntry, Root, Tree};

#[derive(Clone, Debug)]
pub struct ScanOptions {
    pub ignore: Arc<Matcher>,
    pub follow_links: bool,
}

pub fn scan(root: &Arc<Root>, options: &ScanOptions, task: &Task) -> Result<Tree, Stop> {
    let scanner = Scanner {
        root,
        options,
        task,
    };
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
    let scanner = Scanner {
        root,
        options,
        task,
    };
    scanner.scan(parent, Some(names))
}

struct Scanner<'a> {
    root: &'a Arc<Root>,
    options: &'a ScanOptions,
    task: &'a Task,
}

struct Visit {
    folder: PathBuf,
    above: Option<Arc<Ancestor>>,
}

struct Ancestor {
    identity: Identity,
    above: Option<Arc<Ancestor>>,
}

#[derive(Default)]
struct Listing {
    entries: Vec<NewEntry>,
    error: Option<String>,
    vanished: bool,
}

impl Scanner<'_> {
    fn scan(&self, base: &Path, names: Option<&[OsString]>) -> Result<Tree, Stop> {
        let path = self.path(base);
        let unreadable = |error| Stop::Failed(format!("{}: {}", path.display(), reason(&error)));
        let mut folder = Folder::open(&path).map_err(unreadable)?;
        let mut above = None;
        if self.options.follow_links {
            let mut outer: Vec<&Path> = base.ancestors().skip(1).collect();
            while let Some(ancestor) = outer.pop() {
                let folder = Folder::open(&self.path(ancestor)).map_err(unreadable)?;
                above = below(above, &folder).map_err(unreadable)?;
            }
        }
        let visit = Visit {
            folder: base.to_owned(),
            above,
        };
        let top = self.list(&mut folder, visit, names).map_err(unreadable)?;
        let listings = workers::walk(top, |visit: Visit| {
            self.task.check()?;
            let listed = Folder::open(&self.path(&visit.folder))
                .and_then(|mut folder| self.list(&mut folder, visit, None));
            Ok(listed.unwrap_or_else(|error| {
                let listing = Listing {
                    vanished: is_gone(&error),
                    error: Some(reason(&error)),
                    ..Listing::default()
                };
                (listing, Vec::new())
            }))
        })?;
        let mut tree = Tree::new(self.root.clone(), base.to_owned());
        fill(&mut tree, listings);
        Ok(tree)
    }

    fn path(&self, relative: &Path) -> PathBuf {
        if relative.as_os_str().is_empty() {
            self.root.path.clone()
        } else {
            self.root.path.join(relative)
        }
    }

    fn list(
        &self,
        folder: &mut Folder,
        visit: Visit,
        names: Option<&[OsString]>,
    ) -> io::Result<(Listing, Vec<Visit>)> {
        let above = match self.options.follow_links {
            true => below(visit.above, folder)?,
            false => None,
        };
        let mut listing = Listing::default();
        let mut found = Vec::new();
        match names {
            Some(names) => {
                // A disk that ignores case answers for a name it holds spelled otherwise.
                let held: io::Result<HashSet<OsString>> = folder
                    .names()
                    .map(|item| item.map(|(name, _)| name))
                    .collect();
                let is_held =
                    |name: &&OsString| held.as_ref().map_or(true, |held| held.contains(*name));
                found.extend(
                    names
                        .iter()
                        .filter(is_held)
                        .map(|name| (name.clone(), None)),
                );
            }
            None => {
                for name in folder.names() {
                    match name {
                        Ok(name) => found.push(name),
                        Err(error) => {
                            listing.error = Some(reason(&error));
                            break;
                        }
                    }
                }
                found.retain(|(name, _)| !is_staging(name));
            }
        }
        let mut path = visit.folder;
        for (name, known) in found {
            path.push(&name);
            let entry = self.read_entry(folder, name, known, &path, above.as_deref());
            path.pop();
            listing.entries.extend(entry);
        }
        self.task.add_scanned(listing.entries.len() as u64);
        listing.entries.sort_unstable_by(|a, b| {
            let (a, b) = (a.name.as_encoded_bytes(), b.name.as_encoded_bytes());
            a.cmp(b)
        });
        let folders = listing
            .entries
            .iter()
            .filter(|entry| entry.kind == Kind::Folder)
            .map(|entry| Visit {
                folder: path.join(&entry.name),
                above: above.clone(),
            })
            .collect();
        Ok((listing, folders))
    }

    fn read_entry(
        &self,
        folder: &Folder,
        name: OsString,
        known: Option<FileType>,
        relative: &Path,
        above: Option<&Ancestor>,
    ) -> Option<NewEntry> {
        let is_ignored = |found: FileType| {
            self.options
                .ignore
                .is_ignored(relative, found == FileType::Folder)
        };
        if known.is_some_and(is_ignored) {
            return None;
        }
        let mut found = match folder.find(&name) {
            Ok(found) => found,
            Err(error) if is_gone(&error) => return None,
            Err(error) => {
                return Some(NewEntry {
                    name,
                    kind: Kind::Unreadable,
                    size: 0,
                    modified_ms: 0,
                    link: None,
                    error: Some(reason(&error)),
                });
            }
        };
        if known.is_none() && is_ignored(found.file_type) {
            return None;
        }
        let mut link = None;
        if found.file_type == FileType::Symlink {
            let target = folder.find_target(&name);
            let broken = target.is_err();
            match target {
                Ok(target) if self.options.follow_links && !closes_loop(above, &target) => {
                    found = target;
                }
                _ => {
                    link = Some(Link {
                        target: folder.read_link(&name).unwrap_or_default(),
                        broken,
                    });
                }
            }
        }
        Some(NewEntry {
            name,
            kind: found.file_type.kind(),
            size: match found.file_type {
                FileType::File | FileType::Symlink => found.size,
                FileType::Folder | FileType::Special => 0,
            },
            modified_ms: found.modified_ms,
            link,
            error: None,
        })
    }
}

fn below(above: Option<Arc<Ancestor>>, folder: &Folder) -> io::Result<Option<Arc<Ancestor>>> {
    let identity = folder.identity()?;
    Ok(Some(Arc::new(Ancestor { identity, above })))
}

fn closes_loop(above: Option<&Ancestor>, target: &Found) -> bool {
    target.file_type == FileType::Folder
        && std::iter::successors(above, |ancestor| ancestor.above.as_deref())
            .any(|ancestor| ancestor.identity == target.identity)
}

fn is_gone(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

fn fill(tree: &mut Tree, mut listings: Vec<Visited<Listing>>) {
    let mut pending: Vec<(EntryId, usize)> = vec![(Tree::ROOT, 0)];
    let mut below = Vec::new();
    while let Some((folder, index)) = pending.pop() {
        let Visited { found, first_below } = &mut listings[index];
        if let Some(error) = found.error.take() {
            tree.set_error(folder, error);
        }
        let mut entries = std::mem::take(&mut found.entries);
        let mut next = *first_below;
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
            kept
        });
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
}
