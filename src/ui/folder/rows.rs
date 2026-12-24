use std::collections::HashSet;

use crate::command::Motion;
use crate::model::{Comparison, NodeId, Sort};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub id: NodeId,
    pub depth: usize,
}

#[derive(Debug, Default)]
pub(super) struct Rows {
    pub sort: Sort,
    pub height: usize,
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

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn is_expanded(&self, id: NodeId) -> bool {
        self.expanded.contains(&id)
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

    pub fn toggle(&mut self, id: NodeId, comparison: &Comparison) {
        if self.expanded.contains(&id) {
            self.collapse(id, comparison);
        } else {
            self.expanded.insert(id);
            self.rebuild(comparison);
        }
    }

    pub fn expand_under(&mut self, id: NodeId, comparison: &Comparison) {
        let mut pending = vec![id];
        while let Some(id) = pending.pop() {
            if comparison.is_folder(id) {
                self.expanded.insert(id);
                pending.extend(comparison.children(id));
            }
        }
        self.rebuild(comparison);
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

    pub fn follow(&mut self, moved: &dyn Fn(NodeId) -> Option<NodeId>, comparison: &Comparison) {
        self.expanded = self.expanded.iter().filter_map(|&id| moved(id)).collect();
        let focused = self.focused().and_then(moved);
        self.rebuild_on(focused, comparison);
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
        self.list.clear();
        let mut pending = vec![Row {
            id: Comparison::ROOT,
            depth: 0,
        }];
        while let Some(row) = pending.pop() {
            let is_root = row.id == Comparison::ROOT;
            if !is_root {
                self.list.push(row);
            }
            if is_root || self.expanded.contains(&row.id) {
                let depth = row.depth + usize::from(!is_root);
                pending.extend(
                    comparison
                        .sorted_children(row.id, &self.sort)
                        .into_iter()
                        .rev()
                        .map(|id| Row { id, depth }),
                );
            }
        }

        let cursor = std::iter::successors(focused, |&id| comparison.parent(id))
            .find_map(|id| self.list.iter().position(|row| row.id == id));
        self.cursor = cursor
            .unwrap_or(self.cursor)
            .min(self.list.len().saturating_sub(1));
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
