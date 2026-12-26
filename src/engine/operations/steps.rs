use std::path::PathBuf;

use super::PairChange;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Copy,
    Hunk,
    Edit,
    Delete,
}

/// Named by folders, not sides: they may have been swapped or exchanged since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub act: Act,
    pub from: Option<PathBuf>,
    pub root: PathBuf,
    // Below `root`, and empty when `root` is the file itself.
    pub path: PathBuf,
    // How many files, for a folder.
    pub files: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Files(Change),
    Pair(PairChange),
}

/// What can be undone and redone, the last of each being the next to go.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Steps {
    pub done: Vec<Step>,
    pub undone: Vec<Step>,
}

impl Steps {
    pub(super) fn swap_sides(&mut self) {
        for step in self.done.iter_mut().chain(&mut self.undone) {
            if let Step::Pair(change) = step {
                change.pair.swap();
            }
        }
    }
}

impl Change {
    pub(super) fn below(act: Act, root: PathBuf, path: PathBuf, files: Option<u32>) -> Self {
        Self {
            act,
            from: None,
            root,
            path,
            files,
        }
    }
}
