use std::ops::Range;

use super::Block;
use crate::model::Standing;
use crate::side::Side;

/// A place where the third text stands somewhere, or where only it changes what the two agree on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub block: Block,
    pub standing: Standing,
    pub agreed: bool,
}

/// The blocks between two texts as they are, and between them those that only the third makes.
pub fn beside([left, right, third]: [&[&[u8]]; 3], shown: &[Block], apart: &[Block]) -> Vec<Hunk> {
    let mut explained = vec![false; apart.len()];
    let mut hunks: Vec<Hunk> = shown
        .iter()
        .map(|block| {
            let region = region(&block.left, shown, apart);
            let theirs = &third[across(apart, &region)];
            let near = near(apart, &region);
            let standing = if theirs == &left[region.clone()] {
                Standing::Equals(Side::Left)
            } else if theirs == &right[across(shown, &region)] {
                for index in near {
                    let inside = &apart[index].left;
                    explained[index] |= region.start <= inside.start && inside.end <= region.end;
                }
                Standing::Equals(Side::Right)
            } else if !block.left.is_empty()
                && !apart[near]
                    .iter()
                    .any(|other| overlaps(&other.left, &block.left))
            {
                Standing::Equals(Side::Left)
            } else if theirs.is_empty() {
                Standing::Missing
            } else {
                Standing::Differs
            };
            Hunk {
                block: block.clone(),
                standing,
                agreed: false,
            }
        })
        .collect();

    for (block, _) in apart
        .iter()
        .zip(explained)
        .filter(|(_, explained)| !explained)
    {
        let standing = if block.left.is_empty() {
            Standing::Only
        } else if block.right.is_empty() {
            Standing::Missing
        } else {
            Standing::Differs
        };
        for left in outside(&block.left, &shown[near(shown, &block.left)]) {
            let start = position(shown, left.start, true);
            hunks.push(Hunk {
                block: Block {
                    right: start..start + left.len(),
                    left,
                },
                standing,
                agreed: true,
            });
        }
    }
    hunks.sort_by_key(|hunk| (hunk.block.left.start, hunk.block.left.end));
    hunks
}

fn is_balanced(block: &Block) -> bool {
    block.left.len() == block.right.len()
}

// The blocks that `lines` overlaps or touches.
fn near(blocks: &[Block], lines: &Range<usize>) -> Range<usize> {
    let first = blocks.partition_point(|block| block.left.end < lines.start);
    let end = blocks.partition_point(|block| block.left.start <= lines.end);
    first..end.max(first)
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

// `lines`, widened until both texts have a definite counterpart of it.
fn region(lines: &Range<usize>, shown: &[Block], apart: &[Block]) -> Range<usize> {
    let mut region = lines.clone();
    loop {
        let before = region.clone();
        for block in apart[near(apart, &region)]
            .iter()
            .filter(|b| !is_balanced(b))
        {
            region = region.start.min(block.left.start)..region.end.max(block.left.end);
        }
        for block in shown[near(shown, &region)]
            .iter()
            .filter(|b| !is_balanced(b))
        {
            if overlaps(&block.left, &region) {
                region = region.start.min(block.left.start)..region.end.max(block.left.end);
            }
        }
        if region == before {
            return region;
        }
    }
}

fn across(blocks: &[Block], lines: &Range<usize>) -> Range<usize> {
    position(blocks, lines.start, false)..position(blocks, lines.end, true)
}

// Where the line `at` of the left text is in the right one, after what is inserted there or before.
fn position(blocks: &[Block], at: usize, after: bool) -> usize {
    let passed = blocks.partition_point(|block| {
        block.left.start < at || (after && block.left.is_empty() && block.left.start == at)
    });
    let Some(block) = passed.checked_sub(1).map(|index| &blocks[index]) else {
        return at;
    };
    if at < block.left.end {
        block.right.start + (at - block.left.start)
    } else {
        block.right.end + (at - block.left.end)
    }
}

// What of `lines` no block covers, cut where one inserts.
fn outside(lines: &Range<usize>, blocks: &[Block]) -> Vec<Range<usize>> {
    if lines.is_empty() {
        let at = lines.start;
        let taken = blocks
            .iter()
            .any(|block| block.left == *lines || (block.left.start < at && at < block.left.end));
        return if taken {
            Vec::new()
        } else {
            vec![lines.clone()]
        };
    }
    let mut pieces = Vec::new();
    let mut start = lines.start;
    for block in blocks {
        if start < block.left.start.min(lines.end) {
            pieces.push(start..block.left.start.min(lines.end));
        }
        start = start.max(block.left.end);
    }
    if start < lines.end {
        pieces.push(start..lines.end);
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{diff_lines, split_lines};
    use crate::engine::Task;

    fn said(left: &str, right: &str, third: &str) -> Vec<(Range<usize>, Range<usize>, Standing)> {
        let task = Task::default();
        let [left, right, third] = [left, right, third].map(|text| split_lines(text.as_bytes()));
        let shown = diff_lines(&left, &right, &task).unwrap();
        let apart = diff_lines(&left, &third, &task).unwrap();
        beside([&left, &right, &third], &shown, &apart)
            .into_iter()
            .map(|hunk| (hunk.block.left, hunk.block.right, hunk.standing))
            .collect()
    }

    const LEFT: Standing = Standing::Equals(Side::Left);
    const RIGHT: Standing = Standing::Equals(Side::Right);

    #[test]
    fn a_changed_line_says_which_side_the_third_has() {
        assert_eq!(
            said("a\nb\nc\n", "a\nx\nc\n", "a\nb\nc\n"),
            [(1..2, 1..2, LEFT)]
        );
        assert_eq!(
            said("a\nb\nc\n", "a\nx\nc\n", "a\nx\nc\n"),
            [(1..2, 1..2, RIGHT)]
        );
        assert_eq!(
            said("a\nb\nc\n", "a\nx\nc\n", "a\ny\nc\n"),
            [(1..2, 1..2, Standing::Differs)]
        );
        assert_eq!(
            said("a\nb\nc\n", "a\nx\nc\n", "a\nc\n"),
            [(1..2, 1..2, Standing::Missing)]
        );
    }

    #[test]
    fn a_line_on_one_side_says_whether_the_third_has_it() {
        assert_eq!(said("a\nc\n", "a\nb\nc\n", "a\nc\n"), [(1..1, 1..2, LEFT)]);
        assert_eq!(
            said("a\nc\n", "a\nb\nc\n", "a\nb\nc\n"),
            [(1..1, 1..2, RIGHT)]
        );
        assert_eq!(
            said("a\nb\nc\n", "a\nc\n", "a\nb\nc\n"),
            [(1..2, 1..1, LEFT)]
        );
        assert_eq!(said("a\nb\nc\n", "a\nc\n", "a\nc\n"), [(1..2, 1..1, RIGHT)]);
    }

    #[test]
    fn a_line_only_the_third_changes_is_a_hunk() {
        assert_eq!(
            said("n\na\nb\nc\n", "n\nn\na\nb\nc\n", "n\na\ny\nc\n"),
            [(1..1, 1..2, LEFT), (2..3, 3..4, Standing::Differs)]
        );
        assert_eq!(
            said("a\nb\nc\n", "a\nb\nc\n", "a\nc\n"),
            [(1..2, 1..2, Standing::Missing)]
        );
        assert_eq!(
            said("a\nc\n", "a\nc\n", "a\nb\nc\n"),
            [(1..1, 1..1, Standing::Only)]
        );
    }

    #[test]
    fn neighbouring_lines_are_told_apart() {
        assert_eq!(
            said("a\nb\nc\nd\n", "a\nx\nc\nd\n", "a\nb\ny\nd\n"),
            [(1..2, 1..2, LEFT), (2..3, 2..3, Standing::Differs)]
        );
        assert_eq!(
            said("a\nb\nc\n", "a\nx\nc\n", "a\nb\nnew\nc\n"),
            [(1..2, 1..2, LEFT), (2..2, 2..2, Standing::Only)]
        );
        assert_eq!(
            said("a\nb\nc\nd\n", "a\nb\nx\nd\n", "a\n1\n2\n3\nd\n"),
            [
                (1..2, 1..2, Standing::Differs),
                (2..3, 2..3, Standing::Differs)
            ]
        );
    }

    #[test]
    fn every_hunk_follows_the_one_before_on_both_sides() {
        let mut state = 7_u32;
        let mut text = || {
            (0..12)
                .map(|_| {
                    state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    ["a\n", "b\n", "c\n", ""][(state >> 16) as usize % 4]
                })
                .collect::<String>()
        };
        for _ in 0..3000 {
            let texts = [text(), text(), text()];
            let hunks = said(&texts[0], &texts[1], &texts[2]);
            for pair in hunks.windows(2) {
                assert!(
                    pair[0].0.end <= pair[1].0.start && pair[0].1.end <= pair[1].1.start,
                    "{texts:?}: {hunks:?}"
                );
            }
            let same = texts[2] == texts[0] && texts[1] == texts[0];
            assert_eq!(hunks.is_empty(), same, "{texts:?}");
            if texts[2] == texts[1] {
                assert!(
                    hunks.iter().all(|hunk| hunk.2 == RIGHT),
                    "{texts:?}: {hunks:?}"
                );
            }
        }
    }
}
