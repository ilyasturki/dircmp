use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::engine::Identity;
use crate::remote::Remote;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(u32);

impl EntryId {
    pub(super) fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    File,
    Folder,
    Symlink,
    Special,
    Unreadable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Root {
    pub path: PathBuf,
    pub label: Option<String>,
    pub remote: Option<Arc<Remote>>,
}

impl Root {
    pub fn lasting_name(&self) -> &Path {
        // A remote's path is a mount point made anew on every run.
        self.label.as_ref().map_or(&self.path, Path::new)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub target: PathBuf,
    pub broken: bool,
}

#[derive(Clone, Debug)]
pub struct NewEntry {
    pub name: OsString,
    pub kind: Kind,
    pub size: u64,
    pub modified_ms: i64,
    pub link: Option<Link>,
    // The same number for what several followed links lead to, read once.
    pub read: Option<u32>,
    // What it leads to, for a link shown as its target.
    pub followed: Option<Identity>,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
struct Entry {
    name: Box<OsStr>,
    parent: EntryId,
    kind: Kind,
    size: u64,
    modified_ms: i64,
    first_child: u32,
    child_count: u32,
}

#[derive(Clone, Debug)]
pub struct Tree {
    root: Arc<Root>,
    base: PathBuf,
    entries: Vec<Entry>,
    child_ids: Vec<EntryId>,
    links: HashMap<EntryId, Link>,
    followed: HashMap<EntryId, Identity>,
    errors: HashMap<EntryId, String>,
    reads: Vec<u32>,
}

impl Tree {
    pub const ROOT: EntryId = EntryId(0);

    pub fn new(root: Arc<Root>, base: PathBuf) -> Self {
        Self {
            root,
            base,
            entries: vec![Entry {
                name: OsString::new().into(),
                parent: Self::ROOT,
                kind: Kind::Folder,
                size: 0,
                modified_ms: 0,
                first_child: 0,
                child_count: 0,
            }],
            child_ids: Vec::new(),
            links: HashMap::new(),
            followed: HashMap::new(),
            errors: HashMap::new(),
            reads: vec![0],
        }
    }

    pub fn root(&self) -> &Arc<Root> {
        &self.root
    }

    pub fn base(&self) -> &Path {
        &self.base
    }

    pub fn set_children(&mut self, folder: EntryId, mut children: Vec<NewEntry>) -> Vec<EntryId> {
        children.sort_unstable_by(|a, b| a.name.as_encoded_bytes().cmp(b.name.as_encoded_bytes()));
        let ids: Vec<EntryId> = children
            .into_iter()
            .map(|child| self.push(folder, child))
            .collect();
        self.link_children(folder, &ids);
        ids
    }

    pub fn set_error(&mut self, id: EntryId, error: String) {
        self.errors.insert(id, error);
    }

    // The entry stays in the arena, where no folder lists it any more.
    pub(crate) fn remove(&mut self, id: EntryId) {
        let Entry {
            parent, kind, size, ..
        } = self.entries[id.0 as usize];
        let folder = &mut self.entries[parent.0 as usize];
        let first = folder.first_child as usize;
        let listed = &mut self.child_ids[first..first + folder.child_count as usize];
        let Some(index) = listed.iter().position(|&child| child == id) else {
            return;
        };
        listed[index..].rotate_left(1);
        folder.child_count -= 1;
        if matches!(kind, Kind::File | Kind::Folder) {
            let mut above = Some(parent);
            while let Some(folder) = above {
                self.entries[folder.0 as usize].size -= size;
                above = self.parent(folder);
            }
        }
    }

    pub fn sum_sizes(&mut self) {
        for index in (1..self.entries.len()).rev() {
            let Entry {
                kind, size, parent, ..
            } = self.entries[index];
            if matches!(kind, Kind::File | Kind::Folder) {
                self.entries[parent.0 as usize].size += size;
            }
        }
    }

    pub fn name(&self, id: EntryId) -> &OsStr {
        &self.entry(id).name
    }

    pub fn kind(&self, id: EntryId) -> Kind {
        self.entry(id).kind
    }

    pub fn size(&self, id: EntryId) -> u64 {
        self.entry(id).size
    }

    pub fn modified_ms(&self, id: EntryId) -> i64 {
        self.entry(id).modified_ms
    }

    pub fn parent(&self, id: EntryId) -> Option<EntryId> {
        (id != Self::ROOT).then(|| self.entry(id).parent)
    }

    pub fn children(&self, id: EntryId) -> &[EntryId] {
        let entry = self.entry(id);
        let first = entry.first_child as usize;
        &self.child_ids[first..first + entry.child_count as usize]
    }

    pub fn link(&self, id: EntryId) -> Option<&Link> {
        self.links.get(&id)
    }

    pub(crate) fn is_followed(&self, id: EntryId) -> bool {
        self.followed.contains_key(&id)
    }

    // Entries a refresh replaced stay in the arena: only those still listed count.
    pub(crate) fn followed(&self) -> impl Iterator<Item = (PathBuf, &Identity)> {
        self.followed.iter().filter_map(|(&id, identity)| {
            let path = self.relative_path(id);
            (self.find(&path) == Some(id)).then_some((path, identity))
        })
    }

    pub fn error(&self, id: EntryId) -> Option<&str> {
        self.errors.get(&id).map(String::as_str)
    }

    pub(crate) fn read(&self, id: EntryId) -> Option<u32> {
        self.reads.get(id.index()).copied()
    }

    pub fn len(&self) -> usize {
        self.entries.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn relative_path(&self, id: EntryId) -> PathBuf {
        let mut names = Vec::new();
        let mut current = id;
        while let Some(parent) = self.parent(current) {
            names.push(self.name(current));
            current = parent;
        }
        let mut path = self.base.clone();
        path.extend(names.into_iter().rev());
        path
    }

    pub fn absolute_path(&self, id: EntryId) -> PathBuf {
        self.root.path.join(self.relative_path(id))
    }

    pub fn child(&self, folder: EntryId, name: &OsStr) -> Option<EntryId> {
        let children = self.children(folder);
        children
            .binary_search_by(|&id| {
                self.name(id)
                    .as_encoded_bytes()
                    .cmp(name.as_encoded_bytes())
            })
            .ok()
            .map(|index| children[index])
    }

    pub fn find(&self, relative: &Path) -> Option<EntryId> {
        let inside = relative.strip_prefix(&self.base).ok()?;
        inside
            .iter()
            .try_fold(Self::ROOT, |folder, name| self.child(folder, name))
    }

    pub(crate) fn replace_children(
        &mut self,
        folder: EntryId,
        names: &[OsString],
        update: &Tree,
    ) -> impl Fn(EntryId) -> EntryId + use<> {
        self.reads.clear();
        let offset = self.entries.len() as u32 - 1;
        let moved = move |id: EntryId| EntryId(id.0 + offset);
        let shift = self.child_ids.len() as u32;

        for entry in &update.entries[1..] {
            self.entries.push(Entry {
                parent: if entry.parent == Self::ROOT {
                    folder
                } else {
                    moved(entry.parent)
                },
                first_child: entry.first_child + shift,
                ..entry.clone()
            });
        }
        self.child_ids
            .extend(update.child_ids.iter().map(|&id| moved(id)));
        self.links.extend(
            update
                .links
                .iter()
                .map(|(&id, link)| (moved(id), link.clone())),
        );
        self.followed.extend(
            update
                .followed
                .iter()
                .map(|(&id, identity)| (moved(id), identity.to_owned())),
        );
        self.errors.extend(
            update
                .errors
                .iter()
                .filter(|(id, _)| **id != Self::ROOT)
                .map(|(&id, error)| (moved(id), error.clone())),
        );

        let mut children: Vec<EntryId> = self
            .children(folder)
            .iter()
            .copied()
            .filter(|&id| !names.iter().any(|name| name == self.name(id)))
            .chain(update.children(Self::ROOT).iter().map(|&id| moved(id)))
            .collect();
        children.sort_unstable_by(|&a, &b| {
            self.name(a)
                .as_encoded_bytes()
                .cmp(self.name(b).as_encoded_bytes())
        });
        self.link_children(folder, &children);
        self.resum(folder);
        moved
    }

    fn resum(&mut self, folder: EntryId) {
        let mut current = Some(folder);
        while let Some(id) = current {
            let size = self
                .children(id)
                .iter()
                .filter(|&&child| matches!(self.kind(child), Kind::File | Kind::Folder))
                .map(|&child| self.size(child))
                .sum();
            self.entries[id.0 as usize].size = size;
            current = self.parent(id);
        }
    }

    fn push(&mut self, parent: EntryId, new: NewEntry) -> EntryId {
        let id = EntryId(self.entries.len() as u32);
        if let Some(read) = new.read
            && self.reads.len() == self.entries.len()
        {
            self.reads.push(read);
        }
        self.entries.push(Entry {
            name: new.name.into(),
            parent,
            kind: new.kind,
            size: new.size,
            modified_ms: new.modified_ms,
            first_child: 0,
            child_count: 0,
        });
        if let Some(link) = new.link {
            self.links.insert(id, link);
        }
        if let Some(identity) = new.followed {
            self.followed.insert(id, identity);
        }
        if let Some(error) = new.error {
            self.errors.insert(id, error);
        }
        id
    }

    fn link_children(&mut self, folder: EntryId, ids: &[EntryId]) {
        let first = self.child_ids.len() as u32;
        self.child_ids.extend_from_slice(ids);
        let entry = &mut self.entries[folder.0 as usize];
        entry.first_child = first;
        entry.child_count = ids.len() as u32;
    }

    fn entry(&self, id: EntryId) -> &Entry {
        &self.entries[id.0 as usize]
    }
}
