use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::margin::Margin;
use super::order::compare_names;
use super::{EntryId, Kind, Tree};
use crate::side::{Side, Sides};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub(super) u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    Identical,
    Modified,
    Only(Side),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contents {
    NotCompared,
    Same,
    Different,
    Unreadable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub modified: u32,
    pub only: Sides<u32>,
}

impl Counts {
    pub fn total(&self) -> u32 {
        self.modified + self.only.iter().map(|(_, count)| count).sum::<u32>()
    }

    pub(crate) fn add(&mut self, other: &Counts) {
        self.modified += other.modified;
        for side in Side::ALL {
            self.only[side] += other.only[side];
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompareOptions {
    pub dates: bool,
    pub contents: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct NewNode {
    pub entries: Sides<Option<EntryId>>,
    pub paired: bool,
}

#[derive(Clone, Copy, Debug)]
struct Node {
    parent: NodeId,
    entries: Sides<Option<EntryId>>,
    first_child: u32,
    child_count: u32,
    status: Status,
    contents: Contents,
    paired: bool,
    counts: Counts,
}

#[derive(Clone, Debug)]
pub struct Comparison {
    trees: Sides<Arc<Tree>>,
    options: CompareOptions,
    nodes: Vec<Node>,
    child_ids: Vec<NodeId>,
    nodes_by_entry: Sides<Vec<NodeId>>,
    content_errors: HashMap<NodeId, (Side, String)>,
    pub(super) margin: Option<Box<Margin>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub(super) sides: Sides<Option<PathBuf>>,
    pub(super) third: Option<PathBuf>,
}

impl Place {
    fn on_both(paths: &Sides<PathBuf>) -> Self {
        Self {
            sides: paths.clone().map(Some),
            third: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub parent: Sides<PathBuf>,
    pub names: Vec<OsString>,
}

#[derive(Clone, Debug)]
pub struct Patch {
    pub scope: Scope,
    pub comparison: Comparison,
}

impl Comparison {
    pub const ROOT: NodeId = NodeId(0);

    pub(crate) fn shared_trees(&self) -> Sides<Arc<Tree>> {
        self.trees.clone()
    }

    pub(super) fn shared_tree(&self, side: Side) -> &Arc<Tree> {
        &self.trees[side]
    }

    pub fn new(trees: Sides<Arc<Tree>>, options: CompareOptions) -> Self {
        Self {
            nodes_by_entry: Sides::from_fn(|side| vec![Self::ROOT; trees[side].len() + 1]),
            trees,
            options,
            nodes: vec![Node {
                parent: Self::ROOT,
                entries: Sides::from_fn(|_| Some(Tree::ROOT)),
                first_child: 0,
                child_count: 0,
                status: Status::Identical,
                contents: Contents::NotCompared,
                paired: false,
                counts: Counts::default(),
            }],
            child_ids: Vec::new(),
            content_errors: HashMap::new(),
            margin: None,
        }
    }

    pub fn set_children(&mut self, folder: NodeId, children: Vec<NewNode>) -> Vec<NodeId> {
        let first = self.nodes.len() as u32;
        self.nodes.extend(children.into_iter().map(|child| Node {
            parent: folder,
            entries: child.entries,
            first_child: 0,
            child_count: 0,
            status: Status::Identical,
            contents: Contents::NotCompared,
            paired: child.paired,
            counts: Counts::default(),
        }));
        let mut ids: Vec<NodeId> = (first..self.nodes.len() as u32).map(NodeId).collect();
        for &id in &ids {
            self.index_entries(id);
        }
        ids.sort_by(|&a, &b| self.name_order(a, b));
        self.link_children(folder, &ids);
        ids
    }

    pub fn set_contents(&mut self, id: NodeId, contents: Contents) {
        self.nodes[id.0 as usize].contents = contents;
    }

    pub fn set_content_error(&mut self, id: NodeId, side: Side, error: String) {
        self.set_contents(id, Contents::Unreadable);
        self.content_errors.insert(id, (side, error));
    }

    pub fn summarize(&mut self) {
        for index in (0..self.nodes.len()).rev() {
            self.resum(NodeId(index as u32));
        }
    }

    pub fn set_compare_dates(&mut self, dates: bool) {
        self.options.dates = dates;
        self.summarize();
    }

    pub fn swap_sides(&mut self) {
        self.trees.swap();
        self.nodes_by_entry.swap();
        for node in &mut self.nodes {
            node.entries.swap();
            node.counts.only.swap();
            if let Status::Only(side) = node.status {
                node.status = Status::Only(side.other());
            }
        }
        for (side, _) in self.content_errors.values_mut() {
            *side = side.other();
        }
    }

    pub fn tree(&self, side: Side) -> &Tree {
        &self.trees[side]
    }

    pub fn options(&self) -> CompareOptions {
        self.options
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.len() <= 1
    }

    pub fn status(&self, id: NodeId) -> Status {
        self.node(id).status
    }

    pub fn contents(&self, id: NodeId) -> Contents {
        self.node(id).contents
    }

    pub fn counts(&self, id: NodeId) -> &Counts {
        &self.node(id).counts
    }

    pub fn is_paired(&self, id: NodeId) -> bool {
        self.node(id).paired
    }

    pub fn entry(&self, id: NodeId, side: Side) -> Option<EntryId> {
        self.node(id).entries[side]
    }

    pub fn node_of(&self, side: Side, entry: EntryId) -> NodeId {
        self.nodes_by_entry[side][entry.index()]
    }

    pub fn entries(&self, id: NodeId) -> &Sides<Option<EntryId>> {
        &self.node(id).entries
    }

    pub fn nodes(&self) -> impl Iterator<Item = NodeId> + use<> {
        (0..self.nodes.len() as u32).map(NodeId)
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        (id != Self::ROOT).then(|| self.node(id).parent)
    }

    pub fn children(&self, id: NodeId) -> &[NodeId] {
        let node = self.node(id);
        let first = node.first_child as usize;
        &self.child_ids[first..first + node.child_count as usize]
    }

    pub fn kind(&self, id: NodeId) -> Kind {
        let mut kinds = self
            .node(id)
            .entries
            .iter()
            .filter_map(|(side, entry)| entry.map(|entry| self.trees[side].kind(entry)));
        let Some(first) = kinds.next() else {
            return self.third_kind(id);
        };
        if first == Kind::Unreadable {
            kinds.next().unwrap_or(first)
        } else {
            first
        }
    }

    pub fn is_folder(&self, id: NodeId) -> bool {
        self.kind(id) == Kind::Folder
    }

    pub fn name(&self, id: NodeId, side: Side) -> &OsStr {
        let node = self.node(id);
        match (node.entries[side], node.entries.first()) {
            (Some(entry), _) => self.trees[side].name(entry),
            (None, Some((present, &entry))) => self.trees[present].name(entry),
            (None, None) => self.third_name(id),
        }
    }

    pub fn relative_path(&self, id: NodeId, side: Side) -> PathBuf {
        let mut names = Vec::new();
        let mut current = id;
        while let Some(parent) = self.parent(current) {
            names.push(self.name(current, side));
            current = parent;
        }
        let mut path = self.trees[side].base().to_path_buf();
        path.extend(names.into_iter().rev());
        path
    }

    pub fn absolute_path(&self, id: NodeId, side: Side) -> PathBuf {
        self.trees[side]
            .root()
            .path
            .join(self.relative_path(id, side))
    }

    pub fn error(&self, id: NodeId, side: Side) -> Option<&str> {
        let own = self
            .entry(id, side)
            .and_then(|entry| self.trees[side].error(entry));
        own.or_else(|| match self.content_errors.get(&id) {
            Some((failed, error)) if *failed == side => Some(error.as_str()),
            _ => None,
        })
    }

    pub fn errors(&self) -> Vec<(PathBuf, &str)> {
        let mut found = Vec::new();
        let mut pending = vec![Self::ROOT];
        while let Some(id) = pending.pop() {
            for side in Side::ALL {
                if let Some(error) = self.error(id, side) {
                    found.push((self.absolute_path(id, side), error));
                }
            }
            pending.extend(self.children(id).iter().rev());
        }
        found
    }

    pub fn place(&self, id: NodeId) -> Place {
        Place {
            sides: Sides::from_fn(|side| {
                self.entry(id, side)
                    .map(|entry| self.trees[side].relative_path(entry))
            }),
            third: self.third_path(id),
        }
    }

    pub fn find(&self, place: &Place) -> Option<NodeId> {
        place
            .sides
            .iter()
            .find_map(|(side, path)| self.node_at(side, path.as_ref()?))
            .or_else(|| self.find_by_any_path(place))
    }

    pub(super) fn node_at(&self, side: Side, path: &Path) -> Option<NodeId> {
        self.node_showing(side, self.trees[side].find(path)?)
    }

    // What an unreadable folder holds on its other side has no node.
    pub(super) fn node_showing(&self, side: Side, entry: EntryId) -> Option<NodeId> {
        let node = self.node_of(side, entry);
        (self.entry(node, side) == Some(entry)).then_some(node)
    }

    pub fn scope(&self, id: NodeId) -> Option<Scope> {
        let mut current = id;
        let mut parent = self.parent(current)?;
        while self.entries(parent).only().is_some() {
            current = parent;
            parent = self.parent(current)?;
        }
        let mut names: Vec<OsString> = Side::ALL
            .map(|side| self.name(current, side).to_owned())
            .into();
        names.dedup();
        Some(Scope {
            parent: Sides::from_fn(|side| self.relative_path(parent, side)),
            names,
        })
    }

    pub fn scope_at(&self, side: Side, path: &Path) -> Option<Scope> {
        let tree = self.tree(side);
        let mut folder = Self::ROOT;
        let mut names = path.strip_prefix(&tree.root().path).ok()?.iter().peekable();
        loop {
            let name = names.next()?;
            let child = tree
                .child(self.entry(folder, side)?, name)
                .and_then(|entry| self.node_showing(side, entry));
            if let Some(child) = child
                && names.peek().is_some()
                && self.is_folder(child)
                && self.entries(child).only().is_none()
            {
                folder = child;
                continue;
            }
            let mut touched = vec![name.to_owned()];
            if let Some(child) = child {
                touched.extend(Side::ALL.map(|side| self.name(child, side).to_owned()));
            }
            touched.sort_unstable();
            touched.dedup();
            return Some(Scope {
                parent: Sides::from_fn(|side| self.relative_path(folder, side)),
                names: touched,
            });
        }
    }

    /// A refresh replaces whole rows, so `scope` must read both names of each row and `linked` pair.
    pub fn widen(&self, scope: &mut Scope, linked: &[Sides<OsString>]) {
        let Some(folder) = self.find(&Place::on_both(&scope.parent)) else {
            return;
        };
        let rows: Vec<Vec<&OsStr>> = self
            .children(folder)
            .iter()
            .map(|&child| {
                Side::ALL
                    .into_iter()
                    .filter_map(|side| Some(self.trees[side].name(self.entry(child, side)?)))
                    .collect()
            })
            .chain(linked.iter().map(|names| {
                let [left, right] = Side::ALL.map(|side| names[side].as_os_str());
                vec![left, right]
            }))
            .collect();
        loop {
            let before = scope.names.len();
            for row in &rows {
                if row
                    .iter()
                    .any(|&held| scope.names.iter().any(|name| name == held))
                {
                    for &held in row {
                        if !scope.names.iter().any(|name| name == held) {
                            scope.names.push(held.to_owned());
                        }
                    }
                }
            }
            if scope.names.len() == before {
                return;
            }
        }
    }

    pub fn apply(&mut self, patch: Patch) -> Option<NodeId> {
        let Patch { scope, comparison } = patch;
        let folder = self.find(&Place::on_both(&scope.parent))?;
        let folders = Sides::try_from_fn(|side| self.entry(folder, side).ok_or(())).ok()?;

        let kept: Vec<NodeId> = self
            .children(folder)
            .iter()
            .copied()
            .filter(|&child| {
                !Side::ALL.into_iter().any(|side| {
                    self.entry(child, side).is_some_and(|entry| {
                        scope
                            .names
                            .iter()
                            .any(|name| name == self.trees[side].name(entry))
                    })
                })
            })
            .collect();

        let moved_entry = Sides::from_fn(|side| {
            Arc::make_mut(&mut self.trees[side]).replace_children(
                folders[side],
                &scope.names,
                &comparison.trees[side],
            )
        });

        let offset = self.nodes.len() as u32 - 1;
        let moved = |id: NodeId| NodeId(id.0 + offset);
        let shift = self.child_ids.len() as u32;
        for node in &comparison.nodes[1..] {
            self.nodes.push(Node {
                parent: if node.parent == Self::ROOT {
                    folder
                } else {
                    moved(node.parent)
                },
                entries: Sides::from_fn(|side| node.entries[side].map(&moved_entry[side])),
                first_child: node.first_child + shift,
                ..*node
            });
        }
        for side in Side::ALL {
            let entries = self.trees[side].len() + 1;
            self.nodes_by_entry[side].resize(entries, Self::ROOT);
        }
        for index in offset + 1..self.nodes.len() as u32 {
            self.index_entries(NodeId(index));
        }
        self.child_ids
            .extend(comparison.child_ids.iter().map(|&id| moved(id)));
        self.content_errors.extend(
            comparison
                .content_errors
                .iter()
                .map(|(&id, error)| (moved(id), error.clone())),
        );

        let mut children = kept;
        children.extend(comparison.children(Self::ROOT).iter().map(|&id| moved(id)));
        children.sort_by(|&a, &b| self.name_order(a, b));
        self.link_children(folder, &children);

        let mut current = Some(folder);
        while let Some(id) = current {
            self.resum(id);
            current = self.parent(id);
        }
        Some(folder)
    }

    pub(super) fn largest(&self, id: NodeId, measure: impl Fn(&Tree, EntryId) -> i64) -> i64 {
        self.node(id)
            .entries
            .iter()
            .filter_map(|(side, entry)| entry.map(|entry| measure(&self.trees[side], entry)))
            .max()
            .or_else(|| self.third(id).map(|(tree, entry)| measure(tree, entry)))
            .unwrap_or(0)
    }

    fn index_entries(&mut self, id: NodeId) {
        for side in Side::ALL {
            if let Some(entry) = self.entry(id, side) {
                self.nodes_by_entry[side][entry.index()] = id;
            }
        }
    }

    pub(super) fn name_order(&self, a: NodeId, b: NodeId) -> Ordering {
        compare_names(self.name(a, Side::Left), self.name(b, Side::Left)).then(a.cmp(&b))
    }

    fn resum(&mut self, id: NodeId) {
        let mut counts = Counts::default();
        for &child in self.children(id) {
            counts.add(&self.node(child).counts);
        }
        let status = match self.node(id).entries.only() {
            Some(side) => {
                counts.only[side] = counts.only[side].max(1);
                Status::Only(side)
            }
            None => {
                if counts.total() == 0 && self.differs(id) {
                    counts.modified = 1;
                }
                if counts.total() == 0 {
                    Status::Identical
                } else {
                    Status::Modified
                }
            }
        };
        let node = &mut self.nodes[id.0 as usize];
        node.status = status;
        node.counts = counts;
    }

    fn differs(&self, id: NodeId) -> bool {
        let node = self.node(id);
        let (Some(left), Some(right)) = (node.entries[Side::Left], node.entries[Side::Right])
        else {
            return true;
        };
        let (left_tree, right_tree) = (self.tree(Side::Left), self.tree(Side::Right));
        if left_tree.error(left).is_some() || right_tree.error(right).is_some() {
            return true;
        }
        match (left_tree.kind(left), right_tree.kind(right)) {
            (Kind::Folder, Kind::Folder) | (Kind::Special, Kind::Special) => false,
            (Kind::Symlink, Kind::Symlink) => {
                left_tree.link(left).map(|link| &link.target)
                    != right_tree.link(right).map(|link| &link.target)
            }
            (Kind::File, Kind::File) => {
                left_tree.size(left) != right_tree.size(right)
                    || matches!(node.contents, Contents::Different | Contents::Unreadable)
                    || (self.options.dates
                        && left_tree.modified_ms(left) != right_tree.modified_ms(right))
            }
            _ => true,
        }
    }

    pub(super) fn add_empty(&mut self, parent: NodeId) -> NodeId {
        self.nodes.push(Node {
            parent,
            entries: Sides::default(),
            first_child: 0,
            child_count: 0,
            status: Status::Identical,
            contents: Contents::NotCompared,
            paired: false,
            counts: Counts::default(),
        });
        NodeId(self.nodes.len() as u32 - 1)
    }

    pub(super) fn link_children(&mut self, folder: NodeId, ids: &[NodeId]) {
        let first = self.child_ids.len() as u32;
        self.child_ids.extend_from_slice(ids);
        let node = &mut self.nodes[folder.0 as usize];
        node.first_child = first;
        node.child_count = ids.len() as u32;
    }

    fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }
}
