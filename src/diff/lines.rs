use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput};

use super::myers;
use crate::engine::{Stop, Task};

// Above this many differing lines the minimal search takes seconds on a rewritten file.
const MINIMAL_LINES: usize = 20_000;
const MOST_EDITS: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub left: Range<usize>,
    pub right: Range<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineCounts {
    pub added: usize,
    pub removed: usize,
}

pub fn split_lines(content: &[u8]) -> Vec<&[u8]> {
    content.split_inclusive(|&byte| byte == b'\n').collect()
}

pub fn count_lines(left: &[u8], right: &[u8], task: &Task) -> Result<LineCounts, Stop> {
    let blocks = diff_lines(&split_lines(left), &split_lines(right), task)?;
    Ok(blocks
        .iter()
        .fold(LineCounts::default(), |counts, block| LineCounts {
            added: counts.added + block.right.len(),
            removed: counts.removed + block.left.len(),
        }))
}

pub fn diff_lines(left: &[&[u8]], right: &[&[u8]], task: &Task) -> Result<Vec<Block>, Stop> {
    let changes = match myers::changes(left, right, MOST_EDITS, task)? {
        Some(changes) => changes,
        None => fast_changes(left, right),
    };
    task.check()?;
    Ok(changes
        .into_iter()
        .map(|(left, right)| Block { left, right })
        .collect())
}

pub(super) fn fast_changes<'a>(
    left: &[&'a [u8]],
    right: &[&'a [u8]],
) -> Vec<(Range<usize>, Range<usize>)> {
    let mut input = InternedInput::default();
    input.reserve(left.len() as u32, right.len() as u32);
    input.update_before(left.iter().copied());
    input.update_after(right.iter().copied());
    let algorithm = if left.len() + right.len() > MINIMAL_LINES {
        Algorithm::Myers
    } else {
        Algorithm::MyersMinimal
    };
    let mut diff = Diff::compute(algorithm, &input);
    diff.postprocess_no_heuristic(&input);
    let range = |range: Range<u32>| range.start as usize..range.end as usize;
    diff.hunks()
        .map(|hunk| (range(hunk.before), range(hunk.after)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(left: &str, right: &str) -> (usize, usize) {
        let counts = count_lines(left.as_bytes(), right.as_bytes(), &Task::default()).unwrap();
        (counts.added, counts.removed)
    }

    #[test]
    fn lines_are_counted_as_the_shortest_edit() {
        assert_eq!(counts("a\nb\nc\n", "a\nb\nc\n"), (0, 0));
        assert_eq!(counts("a\nb\nc\n", "a\nx\nc\n"), (1, 1));
        assert_eq!(counts("", "a\nb\n"), (2, 0));
        assert_eq!(counts("a\nb\n", ""), (0, 2));
        assert_eq!(
            counts("a\nb\nc\na\nb\nb\na\n", "c\nb\na\nb\na\nc\n"),
            (2, 3)
        );
        assert_eq!(counts("x\nsame", "x\nsame\n"), (1, 1));
        assert_eq!(counts("caf\u{e9}\r\n", "caf\u{e9}\n"), (1, 1));
    }

    #[test]
    fn scattered_edits_in_a_large_file_stay_apart() {
        let text = |edited: &str| {
            (0..8000)
                .map(|n| match n % 80 {
                    0 => format!("{n}{edited}\n"),
                    _ => format!("{n}\n"),
                })
                .collect::<String>()
        };
        assert_eq!(counts(&text(""), &text("")), (0, 0));
        let (left, right) = (text(""), text(" edited"));
        let (left, right) = (split_lines(left.as_bytes()), split_lines(right.as_bytes()));
        let blocks = diff_lines(&left, &right, &Task::default()).unwrap();
        assert_eq!(blocks.len(), 100);
    }

    #[test]
    fn a_large_rewritten_file_is_still_counted() {
        let text = |prefix: &str| {
            (0..60_000)
                .map(|n| format!("{prefix}{n}\n"))
                .collect::<String>()
        };
        assert_eq!(counts(&text("old"), &text("new")), (60_000, 60_000));
    }

    #[test]
    fn blocks_name_the_lines_that_differ() {
        let split = |text: &'static str| split_lines(text.as_bytes());
        let blocks = diff_lines(
            &split("1\n2\n3\n4\n5\n"),
            &split("1\n3\n4\nnew\n5\n"),
            &Task::default(),
        )
        .unwrap();
        assert_eq!(
            blocks,
            [
                Block {
                    left: 1..2,
                    right: 1..1
                },
                Block {
                    left: 4..4,
                    right: 3..4
                },
            ]
        );
    }
}
