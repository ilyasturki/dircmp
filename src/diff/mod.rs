mod apply;
mod beside;
mod layout;
mod lines;
mod myers;
mod words;

use std::path::Path;

pub use apply::Splice;
pub use beside::{Hunk, beside};
pub use layout::{Layout, Row};
pub use lines::{Block, LineCounts, count_lines, diff_lines, split_lines};
pub use words::{Words, words};

use crate::engine::{Stop, Task, failed};
use crate::side::Sides;

const BINARY_PROBE: usize = 8000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileDifference {
    None,
    Binary,
    Lines(LineCounts),
}

pub fn is_binary(content: &[u8]) -> bool {
    content[..content.len().min(BINARY_PROBE)].contains(&0)
}

pub fn compare_files<P: AsRef<Path>>(
    paths: &Sides<P>,
    task: &Task,
) -> Result<FileDifference, Stop> {
    let contents = Sides::try_from_fn(|side| read(paths[side].as_ref()))?;
    let [left, right] = contents.as_ref().into_array();
    if left == right {
        return Ok(FileDifference::None);
    }
    if is_binary(left) || is_binary(right) {
        return Ok(FileDifference::Binary);
    }
    count_lines(left, right, task).map(FileDifference::Lines)
}

pub fn read(path: &Path) -> Result<Vec<u8>, Stop> {
    std::fs::read(path).map_err(|error| failed(path, &error))
}
