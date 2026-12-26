use std::collections::HashSet;
use std::ffi::OsStr;
use std::ops::Range;
use std::sync::Arc;

use crate::command::Motion;
use crate::model::{Comparison, Filter, NodeId, Sort};
use crate::side::Side;
use crate::text;
use crate::ui::{Job, Jobs};

// Past this, listing every row would cost a key press its frame.
const INLINE_ENTRIES: usize = 10_000;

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

#[derive(Clone, Debug, Default)]
struct Order {
    open: Vec<NodeId>,
    jump: Option<(NodeId, bool)>,
    focus: Option<NodeId>,
}

#[derive(Debug)]
struct Arranged {
    list: Vec<Row>,
    expanded: HashSet<NodeId>,
    focus: Option<NodeId>,
}

#[derive(Debug)]
struct Pending {
    order: Order,
    job: Job<Arranged>,
}

struct TooFar;

#[derive(Debug, Default)]
pub(super) struct Rows {
    pub height: usize,
    pub jobs: Jobs,
    pending: Option<Pending>,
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
        self.list.is_empty() && self.pending.is_none()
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

    pub fn awaits_jump(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.order.jump.is_some() || pending.order.focus.is_some())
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

    pub fn focus(&mut self, id: NodeId) -> bool {
        let Some(index) = self.list.iter().position(|row| row.id == id) else {
            return false;
        };
        self.cursor = index;
        self.show_cursor();
        true
    }

    /// Puts the cursor on `id` once the rows are listed.
    pub fn focus_listed(&mut self, id: NodeId, comparison: &Arc<Comparison>) {
        let order = Order {
            focus: Some(id),
            ..Order::default()
        };
        self.rebuild_on(order, comparison);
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

    pub fn show(&mut self, listing: Listing, comparison: &Arc<Comparison>) {
        if self.listing == listing {
            return;
        }
        // A filter opens every folder, so that what it keeps is in sight.
        let opens = self.listing.filter == Filter::All && listing.filter != Filter::All;
        self.listing = listing;
        let open = if opens {
            vec![Comparison::ROOT]
        } else {
            Vec::new()
        };
        let order = Order {
            open,
            ..Order::default()
        };
        self.rebuild_on(order, comparison);
    }

    pub fn poll(&mut self, comparison: &Comparison) -> bool {
        let Some(arranged) = self.pending.as_ref().and_then(|pending| pending.job.poll()) else {
            return false;
        };
        self.pending = None;
        self.install(arranged, comparison);
        true
    }

    pub fn toggle(&mut self, id: NodeId, comparison: &Arc<Comparison>) {
        if self.expanded.contains(&id) {
            self.collapse(id, comparison);
        } else {
            self.expanded.insert(id);
            self.rebuild(comparison);
        }
    }

    pub fn expand_under(&mut self, id: NodeId, comparison: &Arc<Comparison>) {
        let order = Order {
            open: vec![id],
            ..Order::default()
        };
        self.rebuild_on(order, comparison);
    }

    pub fn expand_all(&mut self, comparison: &Arc<Comparison>) {
        self.expand_under(Comparison::ROOT, comparison);
    }

    pub fn collapse_all(&mut self, comparison: &Arc<Comparison>) {
        self.pending = None;
        self.expanded.clear();
        self.rebuild(comparison);
    }

    pub fn collapse_parent(&mut self, comparison: &Arc<Comparison>) {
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

    pub fn jump_to_change(&mut self, down: bool, comparison: &Arc<Comparison>) {
        let Some(from) = self.focused() else {
            return;
        };
        match next_change(comparison, &self.listing, from, down, INLINE_ENTRIES) {
            Ok(None) => {}
            Ok(Some(target)) => {
                let opened = reveal(&mut self.expanded, target, comparison);
                let hidden = opened && self.listing.query.is_empty();
                match self.list.iter().position(|row| row.id == target) {
                    Some(index) if !hidden && self.pending.is_none() => {
                        self.cursor = index;
                        self.show_cursor();
                    }
                    _ => self.focus_listed(target, comparison),
                }
            }
            Err(TooFar) => {
                let order = Order {
                    jump: Some((from, down)),
                    ..Order::default()
                };
                self.rebuild_on(order, comparison);
            }
        }
    }

    pub fn follow(
        &mut self,
        moved: &dyn Fn(NodeId) -> Option<NodeId>,
        comparison: &Arc<Comparison>,
    ) {
        self.expanded = self.expanded.iter().filter_map(|&id| moved(id)).collect();
        let focused = self.focused().and_then(moved);
        // The rows listed until now name entries of the previous scan: they can't stay.
        let awaited = self.pending.take().map(|pending| pending.order);
        let left = std::mem::take(&mut self.list);
        let open = if self.listing.filter == Filter::All {
            Vec::new()
        } else {
            vec![Comparison::ROOT]
        };
        // A jump still awaited is made again: the keys behind it are held for where it lands.
        let jump = awaited.as_ref().and_then(|order| {
            let (from, down) = order.jump?;
            let from = moved(from).or_else(|| {
                let survivor = |row: &Row| moved(row.id);
                let (before, after) = left.split_at(self.cursor.min(left.len()));
                if down {
                    before.iter().rev().find_map(survivor)
                } else {
                    after.iter().find_map(survivor)
                }
            })?;
            Some((from, down))
        });
        let order = Order {
            open,
            jump,
            focus: awaited.and_then(|order| order.focus).and_then(moved),
        };
        let expanded = std::mem::take(&mut self.expanded);
        let mut arranged = arrange(comparison, &self.listing, expanded, &order);
        arranged.focus = arranged.focus.or(focused.and_then(|focused| {
            let listed: HashSet<NodeId> = arranged.list.iter().map(|row| row.id).collect();
            let folded = self.listing.query.is_empty()
                && std::iter::successors(comparison.parent(focused), |&id| comparison.parent(id))
                    .any(|id| id != Comparison::ROOT && !arranged.expanded.contains(&id));
            if folded || listed.contains(&focused) {
                return Some(focused);
            }
            left.iter()
                .skip(self.cursor + 1)
                .filter_map(|row| moved(row.id))
                .find(|id| listed.contains(id))
        }));
        self.install(arranged, comparison);
    }

    fn collapse(&mut self, folder: NodeId, comparison: &Arc<Comparison>) {
        self.expanded.retain(|&id| {
            !std::iter::successors(Some(id), |&id| comparison.parent(id)).any(|id| id == folder)
        });
        self.pending = None;
        self.rebuild(comparison);
    }

    fn rebuild(&mut self, comparison: &Arc<Comparison>) {
        self.rebuild_on(Order::default(), comparison);
    }

    fn rebuild_on(&mut self, mut order: Order, comparison: &Arc<Comparison>) {
        if let Some(Pending { order: left, .. }) = self.pending.take() {
            order.open.extend(left.open);
            if order.focus.is_none() {
                order.jump = order.jump.or(left.jump);
                order.focus = left.focus;
            }
        }
        if comparison.len() <= INLINE_ENTRIES {
            let expanded = std::mem::take(&mut self.expanded);
            let arranged = arrange(comparison, &self.listing, expanded, &order);
            self.install(arranged, comparison);
            return;
        }
        let as_shown = order.open.is_empty()
            && order.jump.is_none()
            && self.listing.filter == Filter::All
            && self.listing.query.is_empty();
        let open = |id| self.expanded.contains(&id);
        if as_shown && let Some(list) = walk(comparison, &self.listing.sort, open, INLINE_ENTRIES) {
            let expanded = std::mem::take(&mut self.expanded);
            let arranged = Arranged {
                list,
                expanded,
                focus: order.focus,
            };
            self.install(arranged, comparison);
            return;
        }
        let (comparison, listing) = (comparison.clone(), self.listing.clone());
        let (expanded, wanted) = (self.expanded.clone(), order.clone());
        let job = self
            .jobs
            .start(move |_| arrange(&comparison, &listing, expanded, &wanted));
        self.pending = Some(Pending { order, job });
    }

    fn install(&mut self, arranged: Arranged, comparison: &Comparison) {
        let focused = arranged.focus.or_else(|| self.focused());
        self.list = arranged.list;
        self.expanded = arranged.expanded;
        let cursor = std::iter::successors(focused, |&id| comparison.parent(id))
            .find_map(|id| self.list.iter().position(|row| row.id == id));
        self.cursor = cursor
            .unwrap_or(self.cursor)
            .min(self.list.len().saturating_sub(1));
        self.offset = self.offset.min(self.last_offset());
        self.show_cursor();
    }

    fn show_cursor(&mut self) {
        let first = (self.cursor + 1).saturating_sub(self.height.max(1));
        self.offset = self.offset.clamp(first, self.cursor);
    }

    fn last_offset(&self) -> usize {
        self.list.len().saturating_sub(self.height)
    }
}

fn expand(expanded: &mut HashSet<NodeId>, id: NodeId, comparison: &Comparison) {
    let mut pending = vec![id];
    while let Some(id) = pending.pop() {
        if comparison.is_folder(id) {
            expanded.insert(id);
            pending.extend(comparison.children(id));
        }
    }
}

/// Opens the folders holding `id`, and says whether one was closed.
fn reveal(expanded: &mut HashSet<NodeId>, id: NodeId, comparison: &Comparison) -> bool {
    let mut opened = false;
    let mut above = comparison.parent(id);
    while let Some(folder) = above {
        opened |= expanded.insert(folder);
        above = comparison.parent(folder);
    }
    opened
}

fn arrange(
    comparison: &Comparison,
    listing: &Listing,
    mut expanded: HashSet<NodeId>,
    order: &Order,
) -> Arranged {
    for &folder in &order.open {
        expand(&mut expanded, folder, comparison);
    }
    let mut focus = order.focus;
    if let Some((from, down)) = order.jump
        && let Ok(Some(target)) = next_change(comparison, listing, from, down, usize::MAX)
    {
        reveal(&mut expanded, target, comparison);
        focus = Some(target);
    }
    let list = if !listing.query.is_empty() {
        matching(comparison, listing)
    } else if listing.filter != Filter::All {
        let mut hidden_below = usize::MAX;
        let mut list = matching(comparison, listing);
        list.retain(|row| {
            if row.depth > hidden_below {
                return false;
            }
            hidden_below = if expanded.contains(&row.id) {
                usize::MAX
            } else {
                row.depth
            };
            true
        });
        list
    } else {
        let open = |id| expanded.contains(&id);
        walk(comparison, &listing.sort, open, usize::MAX).unwrap_or_default()
    };
    Arranged {
        list,
        expanded,
        focus,
    }
}

/// The next changed file after `from` in the order shown, whatever is folded, as long as
/// finding it takes no more than `budget` entries.
fn next_change(
    comparison: &Comparison,
    listing: &Listing,
    from: NodeId,
    down: bool,
    mut budget: usize,
) -> Result<Option<NodeId>, TooFar> {
    let query = fold(&listing.query);
    let kept = |id| {
        comparison.passes(listing.filter, id)
            && (query.is_empty()
                || std::iter::successors(Some(id), |&id| comparison.parent(id))
                    .filter(|&id| id != Comparison::ROOT)
                    .any(|id| named(id, comparison, &query)))
    };
    let mut children = |folder| {
        budget = budget
            .checked_sub(comparison.children(folder).len())
            .ok_or(TooFar)?;
        Ok(comparison.sorted_children(folder, &listing.sort))
    };
    // A stack: the last one is looked at first.
    let in_turn = |mut ids: Vec<NodeId>| {
        if down {
            ids.reverse();
        }
        ids
    };

    let mut stack = if down && comparison.is_folder(from) {
        in_turn(children(from)?)
    } else {
        Vec::new()
    };
    let mut child = from;
    loop {
        while let Some(id) = stack.pop() {
            if comparison.is_folder(id) {
                if comparison.differences(id) > 0 {
                    stack.extend(in_turn(children(id)?));
                }
            } else if comparison.differences(id) > 0 && kept(id) {
                return Ok(Some(id));
            }
        }
        let Some(parent) = comparison.parent(child) else {
            return Ok(None);
        };
        let mut siblings = children(parent)?;
        let Some(at) = siblings.iter().position(|&id| id == child) else {
            return Ok(None);
        };
        stack = in_turn(if down {
            siblings.split_off(at + 1)
        } else {
            siblings.truncate(at);
            siblings
        });
        child = parent;
    }
}

/// Every row the filter and the search keep, as if all folders were open.
fn matching(comparison: &Comparison, listing: &Listing) -> Vec<Row> {
    let Listing {
        filter,
        sort,
        query,
    } = listing;
    let every = walk(comparison, sort, |_| true, usize::MAX).unwrap_or_default();
    if *filter == Filter::All && query.is_empty() {
        return every;
    }

    let query = fold(query);
    let mut under = Vec::new();
    let named: Vec<bool> = every
        .iter()
        .map(|row| {
            under.truncate(row.depth);
            let named = under.last() == Some(&true)
                || query.is_empty()
                || named(row.id, comparison, &query);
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
        let filtered = holds_match || comparison.passes(*filter, row.id);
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

fn named(id: NodeId, comparison: &Comparison, query: &[char]) -> bool {
    let [left, right] = Side::ALL.map(|side| comparison.name(id, side));
    is_named(left, query) || (right != left && is_named(right, query))
}

/// The rows of the open folders, unless there are more than `limit`.
fn walk(
    comparison: &Comparison,
    sort: &Sort,
    open: impl Fn(NodeId) -> bool,
    limit: usize,
) -> Option<Vec<Row>> {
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
            if rows.len() + pending.len() + comparison.children(row.id).len() > limit {
                return None;
            }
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
    Some(rows)
}

fn is_named(name: &OsStr, query: &[char]) -> bool {
    let bytes = name.as_encoded_bytes();
    // Printable ASCII is shown as it is: searched in place, it costs a frame nothing.
    if bytes.iter().all(|byte| matches!(byte, b' '..=b'~')) {
        if query.len() > bytes.len() || !query.iter().all(char::is_ascii) {
            return false;
        }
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
