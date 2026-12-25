use std::ops::Range;

use super::Block;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Header {
        skipped: usize,
    },
    Lines {
        left: Option<usize>,
        right: Option<usize>,
        changed: bool,
    },
}

#[derive(Debug)]
enum Kind {
    Header { skipped: usize },
    Context { left: usize, right: usize },
    Change { block: usize },
}

#[derive(Debug)]
struct Span {
    row: usize,
    kind: Kind,
}

#[derive(Debug, Default)]
pub struct Layout {
    spans: Vec<Span>,
    // Per block: its rows, and the changed rows before it.
    blocks: Vec<(Range<usize>, usize)>,
    rows: usize,
    changed: usize,
    last_line: usize,
}

impl Layout {
    pub fn new(blocks: &[Block], left_lines: usize, context: usize) -> Self {
        let mut layout = Layout::default();
        // Identical files have no hunk to surround: all of the text is shown.
        if blocks.is_empty() {
            layout.push(Kind::Context { left: 0, right: 0 }, left_lines);
            layout.last_line = left_lines;
        }
        let mut hunk_end = 0;
        let mut next = 0;
        while next < blocks.len() {
            let first = next;
            while next + 1 < blocks.len()
                && blocks[next + 1].left.start - blocks[next].left.end <= context.saturating_mul(2)
            {
                next += 1;
            }
            let start = blocks[first].left.start.saturating_sub(context);
            let end = blocks[next]
                .left
                .end
                .saturating_add(context)
                .min(left_lines);
            layout.push(
                Kind::Header {
                    skipped: start - hunk_end,
                },
                1,
            );
            let mut left = start;
            let mut right = blocks[first].right.start - (blocks[first].left.start - start);
            for (index, block) in blocks.iter().enumerate().take(next + 1).skip(first) {
                layout.push(Kind::Context { left, right }, block.left.start - left);
                let height = block.left.len().max(block.right.len()).max(1);
                layout
                    .blocks
                    .push((layout.rows..layout.rows + height, layout.changed));
                layout.changed += height;
                layout.push(Kind::Change { block: index }, height);
                (left, right) = (block.left.end, block.right.end);
            }
            layout.push(Kind::Context { left, right }, end - left);
            hunk_end = end;
            layout.last_line = layout.last_line.max(end).max(right + (end - left));
            next += 1;
        }
        layout
    }

    fn push(&mut self, kind: Kind, height: usize) {
        if height > 0 {
            self.spans.push(Span {
                row: self.rows,
                kind,
            });
            self.rows += height;
        }
    }

    pub fn len(&self) -> usize {
        self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    pub fn last_line(&self) -> usize {
        self.last_line
    }

    pub fn row(&self, blocks: &[Block], row: usize) -> Row {
        let span = &self.spans[self.spans.partition_point(|span| span.row <= row) - 1];
        let offset = row - span.row;
        match span.kind {
            Kind::Header { skipped } => Row::Header { skipped },
            Kind::Context { left, right } => Row::Lines {
                left: Some(left + offset),
                right: Some(right + offset),
                changed: false,
            },
            Kind::Change { block } => {
                let block = &blocks[block];
                let line =
                    |range: &Range<usize>| (offset < range.len()).then(|| range.start + offset);
                Row::Lines {
                    left: line(&block.left),
                    right: line(&block.right),
                    changed: true,
                }
            }
        }
    }

    pub fn block_at(&self, row: usize) -> Option<usize> {
        let block = self.blocks.partition_point(|(rows, _)| rows.end <= row);
        let (rows, _) = self.blocks.get(block)?;
        rows.contains(&row).then_some(block)
    }

    pub fn block_rows(&self, block: usize) -> Range<usize> {
        self.blocks[block].0.clone()
    }

    pub fn changed_rows(&self) -> usize {
        self.changed
    }

    pub fn changed_row(&self, nth: usize) -> (usize, usize) {
        let block = self.blocks.partition_point(|(_, before)| *before <= nth) - 1;
        let (rows, before) = &self.blocks[block];
        (block, rows.start + (nth - before))
    }

    pub fn changed_before(&self, block: usize) -> usize {
        self.blocks[block].1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(left: Option<usize>, right: Option<usize>, changed: bool) -> Row {
        Row::Lines {
            left,
            right,
            changed,
        }
    }

    fn rows(layout: &Layout, blocks: &[Block]) -> Vec<Row> {
        (0..layout.len())
            .map(|row| layout.row(blocks, row))
            .collect()
    }

    #[test]
    fn hunks_show_context_and_count_what_they_skip() {
        let blocks = [
            Block {
                left: 2..3,
                right: 2..4,
            },
            Block {
                left: 7..8,
                right: 8..8,
            },
        ];
        let layout = Layout::new(&blocks, 10, 1);
        assert_eq!(
            rows(&layout, &blocks),
            [
                Row::Header { skipped: 1 },
                lines(Some(1), Some(1), false),
                lines(Some(2), Some(2), true),
                lines(None, Some(3), true),
                lines(Some(3), Some(4), false),
                Row::Header { skipped: 2 },
                lines(Some(6), Some(7), false),
                lines(Some(7), None, true),
                lines(Some(8), Some(8), false),
            ]
        );
        assert_eq!(layout.block_rows(1), 7..8);
        assert_eq!(layout.changed_rows(), 3);
        assert_eq!(layout.changed_row(1), (0, 3));
        assert_eq!(layout.changed_row(2), (1, 7));
        assert_eq!(layout.last_line(), 9);
    }

    #[test]
    fn close_blocks_share_a_hunk_and_context_stops_at_the_ends() {
        let blocks = [
            Block {
                left: 0..1,
                right: 0..1,
            },
            Block {
                left: 3..3,
                right: 3..4,
            },
        ];
        let layout = Layout::new(&blocks, 4, 3);
        assert_eq!(
            rows(&layout, &blocks),
            [
                Row::Header { skipped: 0 },
                lines(Some(0), Some(0), true),
                lines(Some(1), Some(1), false),
                lines(Some(2), Some(2), false),
                lines(None, Some(3), true),
                lines(Some(3), Some(4), false),
            ]
        );
        assert_eq!(Layout::new(&blocks, 4, 0).len(), 4);
        assert_eq!(Layout::new(&blocks, 4, usize::MAX).len(), 6);
    }
}
