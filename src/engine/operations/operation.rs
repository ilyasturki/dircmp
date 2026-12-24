use std::path::PathBuf;
use std::sync::Arc;

use crate::diff::Splice;
use crate::engine::Pair;
use crate::model::{Comparison, EntryId, Kind, NodeId, Status, Tree};
use crate::side::{Side, Sides};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operation {
    pub(super) work: Work,
    pub(super) files: u32,
    removes: Option<Removal>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    pub path: PathBuf,
    pub kind: Kind,
    pub files: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Work {
    Copy {
        spots: Sides<Spot>,
        to: Side,
    },
    Clear(Spot),
    Delete(Spot),
    Write {
        source: PathBuf,
        path: PathBuf,
        expected: Arc<Vec<u8>>,
        splice: Splice,
    },
    Pair(Pair),
    Unpair(Pair),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Spot {
    pub root: PathBuf,
    pub relative: PathBuf,
}

impl Spot {
    fn of(comparison: &Comparison, id: NodeId, side: Side) -> Self {
        Self {
            root: comparison.tree(side).root().path.clone(),
            relative: comparison.relative_path(id, side),
        }
    }

    pub fn path(&self) -> PathBuf {
        self.root.join(&self.relative)
    }
}

impl Operation {
    pub fn copy(comparison: &Comparison, id: NodeId, to: Side) -> Option<Self> {
        let parent = comparison.parent(id)?;
        if comparison.status(id) == Status::Identical {
            return None;
        }
        if comparison.entry(id, to.other()).is_none() {
            return Some(Self::quiet(Work::Clear(Spot::of(comparison, id, to))));
        }
        let spots = Sides::from_fn(|side| Spot::of(comparison, id, side));
        let replaced = comparison.entry(id, to).map(|_| id).or_else(|| {
            let tree = comparison.tree(to);
            let entry = tree.child(comparison.entry(parent, to)?, comparison.name(id, to))?;
            Some(comparison.node_of(to, entry))
        });
        let removes = replaced.and_then(|replaced| {
            let kind = comparison.kind(replaced);
            let files = lost_files(comparison, replaced, to);
            let asks = match (comparison.is_folder(id), kind == Kind::Folder) {
                (true, true) => files > 0,
                (merges, replaces) => merges || replaces,
            };
            asks.then(|| Removal {
                path: comparison.absolute_path(replaced, to),
                kind,
                files,
            })
        });
        Some(Self {
            files: removes.as_ref().map_or(0, |removal| removal.files),
            work: Work::Copy { spots, to },
            removes,
        })
    }

    pub fn delete(comparison: &Comparison, id: NodeId, side: Side) -> Option<Self> {
        comparison.parent(id)?;
        let entry = comparison.entry(id, side)?;
        let tree = comparison.tree(side);
        let spot = Spot::of(comparison, id, side);
        let files = count_files(tree, entry);
        Some(Self {
            files,
            removes: Some(Removal {
                path: spot.path(),
                kind: tree.kind(entry),
                files,
            }),
            work: Work::Delete(spot),
        })
    }

    pub fn write(source: PathBuf, path: PathBuf, expected: Arc<Vec<u8>>, splice: Splice) -> Self {
        Self::quiet(Work::Write {
            source,
            path,
            expected,
            splice,
        })
    }

    pub fn pair(pair: Pair) -> Self {
        Self::quiet(Work::Pair(pair))
    }

    pub fn unpair(pair: Pair) -> Self {
        Self::quiet(Work::Unpair(pair))
    }

    pub fn removes(&self) -> Option<&Removal> {
        self.removes.as_ref()
    }

    fn quiet(work: Work) -> Self {
        Self {
            work,
            files: 0,
            removes: None,
        }
    }
}

fn lost_files(comparison: &Comparison, id: NodeId, side: Side) -> u32 {
    let tree = comparison.tree(side);
    let mut files = 0;
    let mut pending = vec![id];
    while let Some(id) = pending.pop() {
        if let (Status::Only(_), Some(entry)) = (comparison.status(id), comparison.entry(id, side))
        {
            files += count_files(tree, entry);
        } else if comparison.counts(id).only[side] > 0 {
            pending.extend(comparison.children(id));
        }
    }
    files
}

fn count_files(tree: &Tree, entry: EntryId) -> u32 {
    let mut files = 0;
    let mut pending = vec![entry];
    while let Some(id) = pending.pop() {
        if tree.kind(id) == Kind::Folder {
            pending.extend(tree.children(id));
        } else {
            files += 1;
        }
    }
    files
}
