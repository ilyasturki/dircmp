use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use super::Setting;
use super::plan::{Plan, Scanned};
use super::steps::{Act, Change};
use crate::diff::Splice;
use crate::engine::{Pair, Task};
use crate::model::{Comparison, EntryId, Kind, NodeId, Status, Tree};
use crate::side::{Side, Sides};

#[derive(Clone, Debug)]
pub struct Operation {
    pub(super) work: Work,
    pub(super) files: u32,
    // How many files a folder's copy or deletion is about.
    pub(super) within: Option<u32>,
    // Both sides as they are on screen, for what a refresh had not shown yet to be left alone.
    pub(super) shown: Option<Sides<Arc<Tree>>>,
    removes: Option<Removal>,
    // The ignored entries the question named, below the folder deleted.
    pub(super) ignored: Vec<PathBuf>,
}

impl PartialEq for Operation {
    fn eq(&self, other: &Self) -> bool {
        (&self.work, self.files, &self.removes) == (&other.work, other.files, &other.removes)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    pub path: PathBuf,
    pub kind: Kind,
    pub files: u32,
    // What is written over is not the line copied from, and may be paired under another name.
    pub other_line: bool,
    pub paired: Option<OsString>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Work {
    Copy {
        spots: Sides<Spot>,
        to: Side,
    },
    Clear(Spot, Side),
    Delete(Spot, Side),
    Write {
        paths: Sides<PathBuf>,
        to: Side,
        real: PathBuf,
        expected: Arc<Vec<u8>>,
        splice: Splice,
    },
    Send {
        path: PathBuf,
        real: PathBuf,
        copy: PathBuf,
        expected: Arc<Vec<u8>>,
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

    pub fn change(&self, act: Act, files: Option<u32>) -> Change {
        Change::below(act, self.root.clone(), self.relative.clone(), files)
    }
}

impl Operation {
    pub fn copy(comparison: &Comparison, id: NodeId, to: Side) -> Option<Self> {
        let parent = comparison.parent(id)?;
        if comparison.status(id) == Status::Identical {
            return None;
        }
        if comparison.entry(id, to.other()).is_none() {
            return Some(Self {
                within: files_within(comparison, id, to),
                shown: Some(comparison.shared_trees()),
                ..Self::quiet(Work::Clear(Spot::of(comparison, id, to), to))
            });
        }
        let spots = Sides::from_fn(|side| Spot::of(comparison, id, side));
        let replaced = comparison.entry(id, to).map(|_| id).or_else(|| {
            let tree = comparison.tree(to);
            let entry = tree.child(comparison.entry(parent, to)?, comparison.name(id, to))?;
            Some(comparison.node_of(to, entry))
        });
        let removes = replaced.and_then(|replaced| {
            let kind = comparison.kind(replaced);
            let other_line = replaced != id;
            let files = match comparison.entry(id, to.other()) {
                // The comparison matched what is replaced with another line's entries.
                Some(source) if other_line => written_over(
                    (comparison.tree(to.other()), source),
                    (comparison.tree(to), comparison.entry(replaced, to)?),
                ),
                _ => lost_files(comparison, replaced, to),
            };
            let asks = match (comparison.is_folder(id), kind == Kind::Folder) {
                (true, true) => files > 0,
                (merges, replaces) => merges || replaces,
            } || other_line;
            asks.then(|| Removal {
                path: comparison.absolute_path(replaced, to),
                kind: match comparison.entry(replaced, to) {
                    Some(entry) if !comparison.is_folder(id) => {
                        removed_kind(comparison.tree(to), entry)
                    }
                    _ => kind,
                },
                files,
                other_line,
                paired: (other_line && comparison.is_paired(replaced))
                    .then(|| comparison.name(replaced, to.other()).to_owned()),
            })
        });
        Some(Self {
            files: removes.as_ref().map_or(0, |removal| removal.files),
            within: files_within(comparison, id, to.other()),
            shown: Some(comparison.shared_trees()),
            work: Work::Copy { spots, to },
            removes,
            ignored: Vec::new(),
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
            within: (tree.kind(entry) == Kind::Folder).then_some(files),
            removes: Some(Removal {
                path: spot.path(),
                kind: removed_kind(tree, entry),
                files,
                other_line: false,
                paired: None,
            }),
            work: Work::Delete(spot, side),
            shown: Some(comparison.shared_trees()),
            ignored: Vec::new(),
        })
    }

    // `real` is where the file written led when it was opened, links followed.
    pub fn write(
        comparison: Option<&Comparison>,
        paths: Sides<PathBuf>,
        to: Side,
        real: PathBuf,
        expected: Arc<Vec<u8>>,
        splice: Splice,
    ) -> Self {
        Self {
            shown: comparison.map(Comparison::shared_trees),
            ..Self::quiet(Work::Write {
                paths,
                to,
                real,
                expected,
                splice,
            })
        }
    }

    /// Replaces a remote file by the copy of it that was edited, alone in its folder, which then goes.
    pub fn send(path: PathBuf, real: PathBuf, copy: PathBuf, expected: Arc<Vec<u8>>) -> Self {
        Self::quiet(Work::Send {
            path,
            real,
            copy,
            expected,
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

    /// What is ignored in the folder this deletes, as the disk has it now: reads the disk.
    pub fn find_ignored(&self, setting: &Setting, task: &Task) -> Vec<PathBuf> {
        let (Work::Delete(spot, side), Some(shown)) = (&self.work, &self.shown) else {
            return Vec::new();
        };
        let sides = shown.clone().map(Scanned::new);
        Plan::new(&sides, *side, setting, task).ignored_under(&spot.relative)
    }

    /// The deletion is refused if it finds ignored entries other than these.
    pub fn announce_ignored(&mut self, ignored: Vec<PathBuf>) {
        self.ignored = ignored;
    }

    // Enough to recognise it by, without holding on to the trees.
    pub fn outline(&self) -> Self {
        Self {
            work: self.work.clone(),
            files: self.files,
            within: self.within,
            shown: None,
            removes: self.removes.clone(),
            ignored: Vec::new(),
        }
    }

    fn quiet(work: Work) -> Self {
        Self {
            work,
            files: 0,
            within: None,
            shown: None,
            removes: None,
            ignored: Vec::new(),
        }
    }
}

// The files of a folder that differ from the other side's, taking what `side` has.
fn files_within(comparison: &Comparison, id: NodeId, side: Side) -> Option<u32> {
    let entry = comparison.entry(id, side)?;
    let tree = comparison.tree(side);
    (tree.kind(entry) == Kind::Folder).then(|| match comparison.kind(id) {
        Kind::Folder => differing_files(comparison, id, side),
        _ => count_files(tree, entry),
    })
}

// Unlike `Comparison::counts`, an empty folder is not one.
fn differing_files(comparison: &Comparison, folder: NodeId, side: Side) -> u32 {
    let tree = comparison.tree(side);
    let mut files = 0;
    let mut pending = vec![folder];
    while let Some(id) = pending.pop() {
        pending.extend(comparison.children(id));
        let is_file = comparison
            .entry(id, side)
            .is_some_and(|entry| tree.kind(entry) != Kind::Folder);
        files += u32::from(is_file && comparison.status(id) != Status::Identical);
    }
    files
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

// The files writing `source` over `target` removes, names matched as `Plan::put` does.
fn written_over((from, source): (&Tree, EntryId), (to, target): (&Tree, EntryId)) -> u32 {
    let replaces_folder = to.kind(target) == Kind::Folder;
    if from.kind(source) == Kind::Folder && replaces_folder {
        let lost = |&child| match from.child(source, to.name(child)) {
            Some(twin) => written_over((from, twin), (to, child)),
            None => count_files(to, child),
        };
        to.children(target).iter().map(lost).sum()
    } else if replaces_folder && !to.is_followed(target) {
        count_files(to, target)
    } else {
        let folder_over_file = from.kind(source) == Kind::Folder
            && to.kind(target) != Kind::Symlink
            && !to.is_followed(target);
        u32::from(folder_over_file)
    }
}

fn removed_kind(tree: &Tree, entry: EntryId) -> Kind {
    if tree.is_followed(entry) {
        Kind::Symlink
    } else {
        tree.kind(entry)
    }
}

// What removing `entry` takes away: of a followed link, the link alone, as in `Plan::contents`.
fn count_files(tree: &Tree, entry: EntryId) -> u32 {
    let mut files = 0;
    let mut pending = vec![entry];
    while let Some(id) = pending.pop() {
        if tree.kind(id) == Kind::Folder && !tree.is_followed(id) {
            pending.extend(tree.children(id));
        } else {
            files += 1;
        }
    }
    files
}
