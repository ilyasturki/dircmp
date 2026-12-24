use std::collections::HashSet;
use std::ffi::OsStr;
use std::ops::Range;

use crate::command::Motion;
use crate::model::{Comparison, Filter, NodeId, Sort, Status};
use crate::side::Side;
use crate::text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub id: NodeId,
    pub depth: usize,
}

/// What decides which rows are listed and in which order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Listing {
    pub filter: Filter,
    pub sort: Sort,
    pub query: String,
}

#[derive(Debug, Default)]
pub(super) struct Rows {
    pub height: usize,
    listing: Listing,
    expanded: HashSet<NodeId>,
    list: Vec<Row>,
    cursor: usize,
    offset: usize,
}

impl Rows {
    pub fn focused(&self) -> Option<NodeId> {
        self.list.get(self.cursor).map(|row| row.id)
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn row(&self) -> Option<Row> {
        self.list.get(self.cursor).copied()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn listing(&self) -> &Listing {
        &self.listing
    }

    pub fn is_expanded(&self, id: NodeId) -> bool {
        !self.listing.query.is_empty() || self.expanded.contains(&id)
    }

    pub fn visible(&self) -> impl Iterator<Item = (usize, Row)> {
        self.list
            .iter()
            .copied()
            .enumerate()
            .skip(self.offset)
            .take(self.height)
    }

    pub fn resize(&mut self, height: usize) {
        let grown = height > self.height;
        self.height = height;
        self.show_cursor();
        if grown {
            self.offset = self.offset.min(self.last_offset());
        }
    }

    pub fn move_cursor(&mut self, motion: Motion, count: usize) {
        let last = self.list.len().saturating_sub(1);
        self.cursor = match motion {
            Motion::Up => self.cursor.saturating_sub(count),
            Motion::Down => (self.cursor + count).min(last),
            Motion::Top => 0,
            Motion::Bottom => last,
        };
        self.show_cursor();
    }

    pub fn scroll(&mut self, down: bool) {
        self.offset = if down {
            (self.offset + 1).min(self.last_offset())
        } else {
            self.offset.saturating_sub(1)
        };
        let bottom = self.offset + self.height.saturating_sub(1);
        self.cursor = self
            .cursor
            .clamp(self.offset, bottom)
            .min(self.list.len().saturating_sub(1));
    }

    pub fn place_cursor(&mut self, line: usize) {
        self.offset = self.cursor.saturating_sub(line);
    }

    pub fn show(&mut self, listing: Listing, comparison: &Comparison) {
        if self.listing == listing {
            return;
        }
        // A filter opens every folder, so that what it keeps is in sight.
        if self.listing.filter == Filter::All && listing.filter != Filter::All {
            self.expand(Comparison::ROOT, comparison);
        }
        self.listing = listing;
        self.rebuild(comparison);
    }

    pub fn toggle(&mut self, id: NodeId, comparison: &Comparison) {
        if self.expanded.contains(&id) {
            self.collapse(id, comparison);
        } else {
            self.expanded.insert(id);
            self.rebuild(comparison);
        }
    }

    pub fn expand_under(&mut self, id: NodeId, comparison: &Comparison) {
        self.expand(id, comparison);
        self.rebuild(comparison);
    }

    pub fn expand_all(&mut self, comparison: &Comparison) {
        self.expand_under(Comparison::ROOT, comparison);
    }

    pub fn collapse_all(&mut self, comparison: &Comparison) {
        self.expanded.clear();
        self.rebuild(comparison);
    }

    pub fn collapse_parent(&mut self, comparison: &Comparison) {
        let Some(id) = self.focused() else {
            return;
        };
        if self.expanded.contains(&id) {
            self.collapse(id, comparison);
        } else if let Some(parent) = comparison
            .parent(id)
            .filter(|&parent| parent != Comparison::ROOT)
        {
            self.collapse(parent, comparison);
        }
    }

    pub fn jump_to_change(&mut self, down: bool, comparison: &Comparison) {
        let every = self.matching(comparison);
        let Some(current) = self
            .focused()
            .and_then(|id| every.iter().position(|row| row.id == id))
        else {
            return;
        };
        let changed = |row: &&Row| {
            !comparison.is_folder(row.id) && comparison.status(row.id) != Status::Identical
        };
        let target = if down {
            every[current + 1..].iter().find(changed)
        } else {
            every[..current].iter().rev().find(changed)
        };
        let Some(&Row { id, .. }) = target else {
            return;
        };
        let ancestors = std::iter::successors(comparison.parent(id), |&id| comparison.parent(id));
        self.expanded.extend(ancestors);
        self.rebuild_on(Some(id), comparison);
    }

    pub fn follow(&mut self, moved: &dyn Fn(NodeId) -> Option<NodeId>, comparison: &Comparison) {
        self.expanded = self.expanded.iter().filter_map(|&id| moved(id)).collect();
        let focused = self.focused().and_then(moved);
        if self.listing.filter != Filter::All {
            self.expand(Comparison::ROOT, comparison);
        }
        self.rebuild_on(focused, comparison);
    }

    fn expand(&mut self, id: NodeId, comparison: &Comparison) {
        let mut pending = vec![id];
        while let Some(id) = pending.pop() {
            if comparison.is_folder(id) {
                self.expanded.insert(id);
                pending.extend(comparison.children(id));
            }
        }
    }

    fn collapse(&mut self, folder: NodeId, comparison: &Comparison) {
        self.expanded.retain(|&id| {
            !std::iter::successors(Some(id), |&id| comparison.parent(id)).any(|id| id == folder)
        });
        self.rebuild(comparison);
    }

    fn rebuild(&mut self, comparison: &Comparison) {
        self.rebuild_on(self.focused(), comparison);
    }

    fn rebuild_on(&mut self, focused: Option<NodeId>, comparison: &Comparison) {
        if !self.listing.query.is_empty() {
            self.list = self.matching(comparison);
        } else if self.listing.filter != Filter::All {
            let mut hidden_below = usize::MAX;
            self.list = self.matching(comparison);
            self.list.retain(|row| {
                if row.depth > hidden_below {
                    return false;
                }
                hidden_below = if self.expanded.contains(&row.id) {
                    usize::MAX
                } else {
                    row.depth
                };
                true
            });
        } else {
            self.list = walk(comparison, &self.listing.sort, |id| {
                self.expanded.contains(&id)
            });
        }

        let cursor = std::iter::successors(focused, |&id| comparison.parent(id))
            .find_map(|id| self.list.iter().position(|row| row.id == id));
        self.cursor = cursor
            .unwrap_or(self.cursor)
            .min(self.list.len().saturating_sub(1));
        self.offset = self.offset.min(self.last_offset());
        self.show_cursor();
    }

    /// Every row the filter and the search keep, as if all folders were open.
    fn matching(&self, comparison: &Comparison) -> Vec<Row> {
        let Listing {
            filter,
            sort,
            query,
        } = &self.listing;
        let every = walk(comparison, sort, |_| true);
        if *filter == Filter::All && query.is_empty() {
            return every;
        }

        let query = fold(query);
        let mut under = Vec::new();
        let named: Vec<bool> = every
            .iter()
            .map(|row| {
                under.truncate(row.depth);
                let named = under.last() == Some(&true) || query.is_empty() || {
                    let [left, right] = Side::ALL.map(|side| comparison.name(row.id, side));
                    is_named(left, &query) || (right != left && is_named(right, &query))
                };
                under.push(named);
                named
            })
            .collect();

        // Read backwards, a folder comes after everything it holds.
        let mut inside: Vec<(bool, bool)> = Vec::new();
        let mut kept = vec![false; every.len()];
        for (index, row) in every.iter().enumerate().rev() {
            inside.resize((row.depth + 2).max(inside.len()), (false, false));
            let (holds_match, holds_kept) = std::mem::take(&mut inside[row.depth + 1]);
            let filtered = holds_match || filter.matches(comparison.status(row.id));
            kept[index] = holds_kept || (filtered && named[index]);
            inside[row.depth].0 |= filtered;
            inside[row.depth].1 |= kept[index];
        }
        every
            .into_iter()
            .zip(kept)
            .filter_map(|(row, kept)| kept.then_some(row))
            .collect()
    }

    fn show_cursor(&mut self) {
        let first = (self.cursor + 1).saturating_sub(self.height.max(1));
        self.offset = self.offset.clamp(first, self.cursor);
    }

    fn last_offset(&self) -> usize {
        self.list.len().saturating_sub(self.height)
    }
}

fn walk(comparison: &Comparison, sort: &Sort, open: impl Fn(NodeId) -> bool) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut pending = vec![Row {
        id: Comparison::ROOT,
        depth: 0,
    }];
    while let Some(row) = pending.pop() {
        let is_root = row.id == Comparison::ROOT;
        if !is_root {
            rows.push(row);
        }
        if is_root || (comparison.is_folder(row.id) && open(row.id)) {
            let depth = row.depth + usize::from(!is_root);
            pending.extend(
                comparison
                    .sorted_children(row.id, sort)
                    .into_iter()
                    .rev()
                    .map(|id| Row { id, depth }),
            );
        }
    }
    rows
}

fn is_named(name: &OsStr, query: &[char]) -> bool {
    let bytes = name.as_encoded_bytes();
    // Printable ASCII is shown as it is: searched in place, it costs a frame nothing.
    if bytes.iter().all(|byte| matches!(byte, b' '..=b'~')) && query.iter().all(char::is_ascii) {
        return bytes.windows(query.len()).any(|at| {
            let mut pairs = at.iter().zip(query);
            pairs.all(|(byte, &wanted)| char::from(byte.to_ascii_lowercase()) == wanted)
        });
    }
    !matches(&text::name(name), query).is_empty()
}

pub(super) fn fold(text: &str) -> Vec<char> {
    text.chars().flat_map(char::to_lowercase).collect()
}

/// Where `query`, already folded, occurs in `name`, whatever the case.
pub(super) fn matches(name: &str, query: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    if query.is_empty() {
        return found;
    }
    let mut end_of_last = 0;
    for (start, _) in name.char_indices() {
        if start < end_of_last {
            continue;
        }
        let mut wanted = query.iter().copied().peekable();
        for (at, char) in name[start..].char_indices() {
            if !char.to_lowercase().all(|low| wanted.next() == Some(low)) {
                break;
            }
            if wanted.peek().is_none() {
                end_of_last = start + at + char.len_utf8();
                found.push(start..end_of_last);
                break;
            }
        }
    }
    found
}
