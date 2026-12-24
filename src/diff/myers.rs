use std::ops::Range;

use crate::engine::{Stop, Task};

pub(super) type Change = (Range<usize>, Range<usize>);

#[derive(Clone, Copy)]
struct Path {
    old: isize,
    run: Option<usize>,
}

struct Run {
    old: usize,
    new: usize,
    len: usize,
    previous: Option<usize>,
}

// The old app's search (jsdiff's Myers): among equally short edits it picks the same one.
// None past `most_edits`: its cost is the square of the edits.
pub(super) fn changes(
    old: &[&[u8]],
    new: &[&[u8]],
    most_edits: usize,
    task: &Task,
) -> Result<Option<Vec<Change>>, Stop> {
    let (old_len, new_len) = (old.len() as isize, new.len() as isize);
    let mut runs: Vec<Run> = Vec::new();
    let mut follow = |path: &mut Path, diagonal: isize| {
        let mut at = path.old - diagonal;
        let mut len = 0;
        while at + 1 < new_len
            && path.old + 1 < old_len
            && old[(path.old + 1) as usize] == new[(at + 1) as usize]
        {
            at += 1;
            path.old += 1;
            len += 1;
        }
        if len > 0 {
            runs.push(Run {
                old: (path.old + 1) as usize - len,
                new: (at + 1) as usize - len,
                len,
                previous: path.run,
            });
            path.run = Some(runs.len() - 1);
        }
        at
    };

    let most = (old_len + new_len).min(most_edits as isize);
    let index = |diagonal: isize| (diagonal + most + 1) as usize;
    let mut best: Vec<Option<Path>> = vec![None; index(most) + 2];
    let mut end = Path { old: -1, run: None };
    let reached = follow(&mut end, 0);
    let mut done = end.old + 1 >= old_len && reached + 1 >= new_len;
    best[index(0)] = Some(end);
    let (mut low, mut high) = (-most, most);
    let mut edits = 0;
    while !done && edits < most {
        task.check()?;
        edits += 1;
        let mut diagonal = low.max(-edits);
        while !done && diagonal <= high.min(edits) {
            let remove = best[index(diagonal - 1)].take();
            let add = best[index(diagonal + 1)]
                .filter(|path| (0..new_len).contains(&(path.old - diagonal)));
            let mut step = match (remove.filter(|path| path.old + 1 < old_len), add) {
                (Some(remove), Some(add)) if remove.old < add.old => Some(add),
                (Some(remove), _) => Some(Path {
                    old: remove.old + 1,
                    ..remove
                }),
                (None, add) => add,
            };
            if let Some(path) = &mut step {
                let reached = follow(path, diagonal);
                done = path.old + 1 >= old_len && reached + 1 >= new_len;
                if done {
                    end = *path;
                }
                if path.old + 1 >= old_len {
                    high = high.min(diagonal - 1);
                }
                if reached + 1 >= new_len {
                    low = low.max(diagonal + 1);
                }
            }
            best[index(diagonal)] = step;
            diagonal += 2;
        }
    }
    Ok(done.then(|| gaps(&runs, end.run, old.len(), new.len())))
}

fn gaps(runs: &[Run], last: Option<usize>, old_len: usize, new_len: usize) -> Vec<Change> {
    let mut common = Vec::new();
    let mut next = last;
    while let Some(run) = next {
        common.push(&runs[run]);
        next = runs[run].previous;
    }
    let mut gaps = Vec::new();
    let (mut old, mut new) = (0, 0);
    let ends = common
        .iter()
        .rev()
        .map(|run| (run.old, run.new, run.len))
        .chain([(old_len, new_len, 0)]);
    for (next_old, next_new, len) in ends {
        if next_old > old || next_new > new {
            gaps.push((old..next_old, new..next_new));
        }
        (old, new) = (next_old + len, next_new + len);
    }
    gaps
}
