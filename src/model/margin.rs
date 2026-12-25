use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::Arc;

use super::{Comparison, EntryId, Kind, NodeId, Place, Status, Tree};
use crate::side::{Side, Sides};

/// Where a third folder stands on a row of the two shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Standing {
    #[default]
    Same,
    Equals(Side),
    Differs,
    Missing,
    Only,
    Unreadable,
}

/// What the third folder's comparisons have not read again since it changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stale {
    All,
    Paths(BTreeSet<PathBuf>),
}

impl Stale {
    pub const NONE: Stale = Stale::Paths(BTreeSet::new());
}

/// A third folder beside a comparison, from two more: the third against each side.
#[derive(Clone, Debug)]
pub struct Margin {
    plain: Arc<Comparison>,
    apart: Sides<Arc<Comparison>>,
    stale: Stale,
    rows: Vec<Row>,
    nodes_by_entry: Vec<Option<NodeId>>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Row {
    entry: Option<EntryId>,
    standing: Standing,
    pending: bool,
    apart: u32,
}

struct Visit {
    id: NodeId,
    mates: Sides<Option<NodeId>>,
    // The third's entry reached by each side's name, which a pair made by hand can tell apart.
    thirds: Sides<Option<EntryId>>,
    unreadable: bool,
}

impl Margin {
    pub fn around(
        plain: Arc<Comparison>,
        apart: Sides<Arc<Comparison>>,
        stale: Stale,
    ) -> Comparison {
        let mut shown = Comparison::clone(&plain);
        let mut margin = Margin {
            rows: vec![Row::default(); shown.len()],
            nodes_by_entry: vec![None; apart[Side::Left].tree(Side::Right).len() + 1],
            plain,
            apart,
            stale,
        };
        let mut order = Vec::new();
        let mut added = Vec::new();
        let mut pending = vec![Visit {
            id: Comparison::ROOT,
            mates: Sides::from_fn(|_| Some(Comparison::ROOT)),
            thirds: Sides::from_fn(|_| Some(Tree::ROOT)),
            unreadable: false,
        }];
        while let Some(visit) = pending.pop() {
            let row = margin.row(&visit, &shown);
            margin.rows[visit.id.0 as usize] = row;
            for entry in Side::ALL.into_iter().filter_map(|side| visit.thirds[side]) {
                margin.nodes_by_entry[entry.index()].get_or_insert(visit.id);
            }
            order.push(visit.id);

            let children = shown.children(visit.id);
            let mut claimed = HashSet::new();
            for &child in children {
                let child = margin.visit(&visit, child, &shown);
                claimed.extend(Side::ALL.into_iter().filter_map(|side| child.thirds[side]));
                pending.push(child);
            }
            let has_errors = Side::ALL.map(|side| shown.error(visit.id, side).is_some());
            let Some(folder) = row.entry.filter(|_| !has_errors.contains(&true)) else {
                continue;
            };
            let tree = margin.tree().clone();
            let unclaimed: Vec<EntryId> = tree
                .children(folder)
                .iter()
                .copied()
                .filter(|entry| !claimed.contains(entry))
                .collect();
            if unclaimed.is_empty() {
                continue;
            }
            let mut children = children.to_vec();
            for entry in unclaimed {
                let id = shown.add_empty(visit.id);
                margin.rows.push(Row::default());
                children.push(id);
                pending.push(Visit {
                    id,
                    mates: Sides::default(),
                    thirds: Sides::new(Some(entry), None),
                    unreadable: false,
                });
            }
            added.push((visit.id, children));
        }

        shown.margin = Some(Box::new(margin));
        for (folder, mut children) in added {
            children.sort_by(|&a, &b| shown.name_order(a, b));
            shown.link_children(folder, &children);
        }
        shown.count_apart(&order);
        shown.mark_pending();
        shown
    }

    pub fn plain(&self) -> &Arc<Comparison> {
        &self.plain
    }

    pub fn apart(&self) -> &Sides<Arc<Comparison>> {
        &self.apart
    }

    pub fn stale(&self) -> &Stale {
        &self.stale
    }

    fn tree(&self) -> &Arc<Tree> {
        self.apart[Side::Left].shared_tree(Side::Right)
    }

    fn visit(&self, folder: &Visit, id: NodeId, shown: &Comparison) -> Visit {
        let mates = Sides::from_fn(|side| {
            let apart = &self.apart[side];
            let name = shown.tree(side).name(shown.entry(id, side)?);
            let above = apart.entry(folder.mates[side]?, Side::Left)?;
            let entry = apart.tree(Side::Left).child(above, name)?;
            apart.node_showing(Side::Left, entry)
        });
        let thirds = Sides::from_fn(|side| {
            let apart = &self.apart[side];
            let entry = apart.entry(mates[side]?, Side::Right)?;
            let name = apart.tree(Side::Right).name(entry);
            self.tree().child(folder.thirds[side]?, name)
        });
        Visit {
            id,
            mates,
            thirds,
            unreadable: folder.unreadable || self.is_unreadable(folder.thirds),
        }
    }

    fn is_unreadable(&self, thirds: Sides<Option<EntryId>>) -> bool {
        thirds
            .iter()
            .any(|(_, entry)| entry.is_some_and(|entry| self.tree().error(entry).is_some()))
    }

    fn row(&self, visit: &Visit, shown: &Comparison) -> Row {
        let entry = visit.thirds.first().map(|(_, &entry)| entry);
        let present = shown.entries(visit.id).map(|entry| entry.is_some());
        let equals = Sides::from_fn(|side| {
            present[side]
                && visit.mates[side]
                    .is_some_and(|mate| self.apart[side].status(mate) == Status::Identical)
        });
        let failed = visit.mates.iter().any(|(side, mate)| {
            mate.is_some_and(|mate| self.apart[side].error(mate, Side::Right).is_some())
        });
        let unknown = Side::ALL
            .iter()
            .any(|&side| present[side] && visit.mates[side].is_none());
        let standing = match (entry, present.into_array()) {
            _ if visit.unreadable || failed || self.is_unreadable(visit.thirds) => {
                Standing::Unreadable
            }
            (None, _) => Standing::Missing,
            (Some(_), [false, false]) => Standing::Only,
            (Some(_), [true, true]) if equals == Sides::new(true, true) => Standing::Same,
            _ if equals[Side::Left] => Standing::Equals(Side::Left),
            _ if equals[Side::Right] => Standing::Equals(Side::Right),
            _ => Standing::Differs,
        };
        Row {
            entry,
            standing,
            pending: unknown && !visit.unreadable,
            apart: 0,
        }
    }
}

impl Comparison {
    pub fn margin(&self) -> Option<&Margin> {
        self.margin.as_deref()
    }

    /// None: being read again.
    pub fn standing(&self, id: NodeId) -> Option<Standing> {
        let row = self.margin()?.rows[id.0 as usize];
        (!row.pending).then_some(row.standing)
    }

    pub fn third(&self, id: NodeId) -> Option<(&Tree, EntryId)> {
        let margin = self.margin()?;
        Some((margin.tree(), margin.rows[id.0 as usize].entry?))
    }

    pub fn is_only_third(&self, id: NodeId) -> bool {
        self.entries(id).first().is_none()
    }

    /// The differences between the two sides, and those that only the third makes.
    pub fn differences(&self, id: NodeId) -> u32 {
        let apart = self
            .margin()
            .map_or(0, |margin| margin.rows[id.0 as usize].apart);
        self.counts(id).total() + apart
    }

    pub(super) fn third_differs(&self, id: NodeId) -> bool {
        self.margin()
            .is_some_and(|margin| margin.rows[id.0 as usize].apart > 0)
    }

    pub(super) fn third_kind(&self, id: NodeId) -> Kind {
        self.third(id)
            .map_or(Kind::Unreadable, |(tree, entry)| tree.kind(entry))
    }

    pub(super) fn third_name(&self, id: NodeId) -> &OsStr {
        self.third(id)
            .map_or(OsStr::new(""), |(tree, entry)| tree.name(entry))
    }

    pub fn third_path(&self, id: NodeId) -> Option<PathBuf> {
        self.third(id)
            .map(|(tree, entry)| tree.relative_path(entry))
    }

    fn third_node_at(&self, path: &std::path::Path) -> Option<NodeId> {
        let margin = self.margin()?;
        margin.nodes_by_entry[margin.tree().find(path)?.index()]
    }

    // The folder in the margin and the one it takes the place of keep their paths, not their sides.
    pub(super) fn find_by_any_path(&self, place: &Place) -> Option<NodeId> {
        self.margin()?;
        let paths = place.sides.iter().filter_map(|(_, path)| path.as_ref());
        paths.chain(&place.third).find_map(|path| {
            Side::ALL
                .into_iter()
                .find_map(|side| self.node_at(side, path))
                .or_else(|| self.third_node_at(path))
        })
    }

    // Children come before their folder in the reverse of `order`.
    fn count_apart(&mut self, order: &[NodeId]) {
        for &id in order.iter().rev() {
            let below: u32 = self
                .children(id)
                .iter()
                .map(|&child| {
                    self.margin
                        .as_ref()
                        .map_or(0, |margin| margin.rows[child.0 as usize].apart)
                })
                .sum();
            let settled = below > 0 || self.counts(id).total() > 0;
            if let Some(margin) = &mut self.margin {
                let row = &mut margin.rows[id.0 as usize];
                row.apart = match row.standing {
                    Standing::Same => below,
                    _ if settled => below,
                    _ => 1,
                };
            }
        }
    }

    fn mark_pending(&mut self) {
        let Some(margin) = self.margin() else {
            return;
        };
        let mut found = Vec::new();
        match &margin.stale {
            Stale::All => {
                if let Some(margin) = &mut self.margin {
                    margin.rows.iter_mut().for_each(|row| row.pending = true);
                }
                return;
            }
            Stale::Paths(paths) => {
                for path in paths {
                    for above in path.ancestors().skip(1) {
                        found.extend(self.nodes_at(above));
                    }
                    let mut below = self.nodes_at(path);
                    while let Some(id) = below.pop() {
                        found.push(id);
                        below.extend(self.children(id));
                    }
                }
            }
        }
        if let Some(margin) = &mut self.margin {
            for id in found {
                margin.rows[id.0 as usize].pending = true;
            }
        }
    }

    fn nodes_at(&self, path: &std::path::Path) -> Vec<NodeId> {
        let mut nodes: Vec<NodeId> = Side::ALL
            .into_iter()
            .filter_map(|side| self.node_at(side, path))
            .chain(self.third_node_at(path))
            .collect();
        nodes.dedup();
        nodes
    }
}
