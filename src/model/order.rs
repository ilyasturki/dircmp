use std::cmp::{Ordering, Reverse};
use std::ffi::OsStr;
use std::sync::OnceLock;

use icu_collator::options::{CollatorOptions, Strength};
use icu_collator::{Collator, CollatorBorrowed};

use super::{Comparison, NodeId, Status};
use crate::side::Side;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortMode {
    Name,
    Size,
    Date,
    Status,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Ascending,
    Descending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub mode: SortMode,
    pub direction: Direction,
    pub folders_first: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            mode: SortMode::Name,
            direction: Direction::Ascending,
            folders_first: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Different,
    Modified,
    Only(Side),
    Same,
}

impl Filter {
    pub const ALL: [Filter; 6] = [
        Filter::All,
        Filter::Different,
        Filter::Modified,
        Filter::Only(Side::Left),
        Filter::Only(Side::Right),
        Filter::Same,
    ];

    pub fn matches(self, status: Status) -> bool {
        match self {
            Filter::All => true,
            Filter::Different => status != Status::Identical,
            Filter::Modified => status == Status::Modified,
            Filter::Only(side) => status == Status::Only(side),
            Filter::Same => status == Status::Identical,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Filter::All => "all",
            Filter::Different => "different",
            Filter::Modified => "modified",
            Filter::Only(Side::Left) => "only-left",
            Filter::Only(Side::Right) => "only-right",
            Filter::Same => "same",
        }
    }
}

pub fn compare_names(a: &OsStr, b: &OsStr) -> Ordering {
    collator()
        .compare(&a.to_string_lossy(), &b.to_string_lossy())
        .then_with(|| a.as_encoded_bytes().cmp(b.as_encoded_bytes()))
}

fn collator() -> &'static CollatorBorrowed<'static> {
    static COLLATOR: OnceLock<CollatorBorrowed<'static>> = OnceLock::new();
    COLLATOR.get_or_init(|| {
        let mut options = CollatorOptions::default();
        options.strength = Some(Strength::Primary);
        Collator::try_new(Default::default(), options).expect("collation data is compiled in")
    })
}

impl Comparison {
    pub fn passes(&self, filter: Filter, id: NodeId) -> bool {
        match filter {
            Filter::Different | Filter::Same if self.third_differs(id) => {
                filter == Filter::Different
            }
            _ => filter.matches(self.status(id)),
        }
    }

    pub fn sorted_children(&self, folder: NodeId, sort: &Sort) -> Vec<NodeId> {
        let mut children = self.children(folder).to_vec();
        let descending = sort.direction == Direction::Descending;
        match sort.mode {
            SortMode::Name if descending => children.reverse(),
            SortMode::Name => {}
            SortMode::Size => sort_by(&mut children, descending, |id| {
                self.largest(id, |tree, entry| tree.size(entry) as i64)
            }),
            SortMode::Date => sort_by(&mut children, descending, |id| {
                self.largest(id, |tree, entry| tree.modified_ms(entry))
            }),
            SortMode::Status => {
                sort_by(&mut children, descending, |id| match self.status(id) {
                    Status::Only(Side::Left) => 0,
                    Status::Only(Side::Right) => 1,
                    Status::Modified => 2,
                    Status::Identical if self.differences(id) > 0 => 3,
                    Status::Identical => 4,
                });
            }
        }
        if sort.folders_first {
            children.sort_by_key(|&id| !self.is_folder(id));
        }
        children
    }
}

fn sort_by(children: &mut [NodeId], descending: bool, key: impl Fn(NodeId) -> i64) {
    if descending {
        children.sort_by_cached_key(|&id| Reverse(key(id)));
    } else {
        children.sort_by_cached_key(|&id| key(id));
    }
}
