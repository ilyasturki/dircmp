use std::collections::HashMap;
use std::ops::Range;

use crate::engine::{Stop, Task};

const MAX_EDITS: usize = 2000;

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
    let mut numbers = HashMap::new();
    let mut number = |lines: &[&[u8]]| -> Vec<usize> {
        lines
            .iter()
            .map(|line| {
                let next = numbers.len();
                *numbers.entry(line.to_vec()).or_insert(next)
            })
            .collect()
    };
    let (left, right) = (number(left), number(right));

    let start = left.iter().zip(&right).take_while(|(a, b)| a == b).count();
    let end = left[start..]
        .iter()
        .rev()
        .zip(right[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let left_range = start..left.len() - end;
    let right_range = start..right.len() - end;
    if left_range.is_empty() && right_range.is_empty() {
        return Ok(Vec::new());
    }

    let edits = shortest_edit(&left[left_range.clone()], &right[right_range.clone()], task)?;
    let Some(matches) = edits else {
        return Ok(vec![Block {
            left: left_range,
            right: right_range,
        }]);
    };

    let mut blocks = Vec::new();
    let (mut x, mut y) = (start, start);
    let last = (left_range.end, right_range.end);
    for (left, right) in matches
        .into_iter()
        .map(|(x, y)| (x + start, y + start))
        .chain([last])
    {
        if left > x || right > y {
            blocks.push(Block {
                left: x..left,
                right: y..right,
            });
        }
        (x, y) = (left + 1, right + 1);
    }
    Ok(blocks)
}

fn shortest_edit(
    left: &[usize],
    right: &[usize],
    task: &Task,
) -> Result<Option<Vec<(usize, usize)>>, Stop> {
    let limit = (left.len() + right.len()).min(MAX_EDITS);
    let offset = limit + 1;
    let mut reach = vec![0usize; 2 * limit + 3];
    let mut history = Vec::new();

    for edits in 0..=limit {
        task.check()?;
        history.push(reach[offset - edits..=offset + edits].to_vec());
        for step in 0..=edits {
            let diagonal = offset + 2 * step - edits;
            let down = step == 0 || (step != edits && reach[diagonal - 1] < reach[diagonal + 1]);
            let mut x = if down {
                reach[diagonal + 1]
            } else {
                reach[diagonal - 1] + 1
            };
            let mut y = (x + offset).wrapping_sub(diagonal);
            while x < left.len() && y < right.len() && left[x] == right[y] {
                x += 1;
                y += 1;
            }
            reach[diagonal] = x;
            if x >= left.len() && y >= right.len() {
                return Ok(Some(backtrack(&history, left.len(), right.len())));
            }
        }
    }
    Ok(None)
}

fn backtrack(history: &[Vec<usize>], left: usize, right: usize) -> Vec<(usize, usize)> {
    let (mut x, mut y) = (left as isize, right as isize);
    let mut matches = Vec::new();
    for (edits, reach) in history.iter().enumerate().skip(1).rev() {
        let edits = edits as isize;
        let at = |diagonal: isize| reach.get((diagonal + edits) as usize).copied().unwrap_or(0);
        let diagonal = x - y;
        let down = diagonal == -edits || (diagonal != edits && at(diagonal - 1) < at(diagonal + 1));
        let previous = if down { diagonal + 1 } else { diagonal - 1 };
        let previous_x = at(previous) as isize;
        let previous_y = previous_x - previous;
        while x > previous_x && y > previous_y {
            x -= 1;
            y -= 1;
            matches.push((x as usize, y as usize));
        }
        (x, y) = (previous_x, previous_y);
    }
    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        matches.push((x as usize, y as usize));
    }
    matches.reverse();
    matches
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
