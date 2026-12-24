use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::reason::failed;
use super::{Stop, Task};
use crate::model::{CompareOptions, Comparison, Contents, EntryId, Kind, NewNode, NodeId, Tree};
use crate::side::{Side, Sides};

pub type Pair = Sides<PathBuf>;

const CHUNK: usize = 64 * 1024;

pub fn compare(
    trees: Sides<Arc<Tree>>,
    pairs: &[Pair],
    options: CompareOptions,
    task: &Task,
) -> Result<Comparison, Stop> {
    let partners: HashMap<EntryId, EntryId> = pairs
        .iter()
        .filter_map(|pair| {
            Some((
                trees[Side::Left].find(&pair[Side::Left])?,
                trees[Side::Right].find(&pair[Side::Right])?,
            ))
        })
        .collect();
    let mut comparison = Comparison::new(trees.clone(), options);
    let mut pending = vec![Comparison::ROOT];
    let mut buffers = [vec![0; CHUNK], vec![0; CHUNK]];
    while let Some(id) = pending.pop() {
        task.check()?;
        if comparison.is_folder(id) {
            let children = match_children(&trees, comparison.entries(id), &partners);
            pending.extend(comparison.set_children(id, children));
        } else if options.contents {
            compare_contents(&mut comparison, id, &mut buffers, task)?;
        }
    }
    comparison.summarize();
    Ok(comparison)
}

fn match_children(
    trees: &Sides<Arc<Tree>>,
    folders: &Sides<Option<EntryId>>,
    partners: &HashMap<EntryId, EntryId>,
) -> Vec<NewNode> {
    let children = Sides::from_fn(|side| match folders[side] {
        Some(folder) => trees[side].children(folder),
        None => &[],
    });
    let mut nodes = Vec::with_capacity(children[Side::Left].len().max(children[Side::Right].len()));

    let taken: Vec<(EntryId, EntryId)> = if partners.is_empty() {
        Vec::new()
    } else {
        children[Side::Left]
            .iter()
            .filter_map(|left| partners.get(left).map(|right| (*left, *right)))
            .filter(|(_, right)| children[Side::Right].contains(right))
            .collect()
    };
    nodes.extend(taken.iter().map(|&(left, right)| NewNode {
        entries: Sides::new(Some(left), Some(right)),
        paired: true,
    }));

    let mut lefts = children[Side::Left]
        .iter()
        .copied()
        .filter(|id| !taken.iter().any(|(left, _)| left == id))
        .peekable();
    let mut rights = children[Side::Right]
        .iter()
        .copied()
        .filter(|id| !taken.iter().any(|(_, right)| right == id))
        .peekable();
    let mut push = |left, right| {
        nodes.push(NewNode {
            entries: Sides::new(left, right),
            paired: false,
        });
    };
    let name = |side: Side, id| trees[side].name(id).as_encoded_bytes();
    loop {
        match (lefts.peek().copied(), rights.peek().copied()) {
            (Some(left), Some(right)) => {
                match name(Side::Left, left).cmp(name(Side::Right, right)) {
                    std::cmp::Ordering::Less => push(lefts.next(), None),
                    std::cmp::Ordering::Greater => push(None, rights.next()),
                    std::cmp::Ordering::Equal => {
                        let (left, right) = (lefts.next(), rights.next());
                        let kinds = Sides::new(
                            left.map(|id| trees[Side::Left].kind(id)),
                            right.map(|id| trees[Side::Right].kind(id)),
                        );
                        if kinds[Side::Left] == kinds[Side::Right]
                            || kinds
                                .iter()
                                .any(|(_, kind)| *kind == Some(Kind::Unreadable))
                        {
                            push(left, right);
                        } else {
                            push(left, None);
                            push(None, right);
                        }
                    }
                }
            }
            (Some(_), None) => push(lefts.next(), None),
            (None, Some(_)) => push(None, rights.next()),
            (None, None) => return nodes,
        }
    }
}

fn compare_contents(
    comparison: &mut Comparison,
    id: NodeId,
    buffers: &mut [Vec<u8>; 2],
    task: &Task,
) -> Result<(), Stop> {
    let size = |side: Side| {
        comparison
            .entry(id, side)
            .filter(|&entry| comparison.tree(side).kind(entry) == Kind::File)
            .map(|entry| comparison.tree(side).size(entry))
    };
    let (Some(left), Some(right)) = (size(Side::Left), size(Side::Right)) else {
        return Ok(());
    };
    if left != right {
        return Ok(());
    }
    let paths = Sides::from_fn(|side| comparison.absolute_path(id, side));
    match same_bytes(&paths, buffers, task)? {
        Ok(true) => comparison.set_contents(id, Contents::Same),
        Ok(false) => comparison.set_contents(id, Contents::Different),
        Err((side, error)) => comparison.set_content_error(id, side, error.to_string()),
    }
    task.add_compared(1);
    Ok(())
}

pub(super) fn same_files(paths: &Sides<&Path>, task: &Task) -> Result<bool, Stop> {
    let mut buffers = [vec![0; CHUNK], vec![0; CHUNK]];
    same_bytes(paths, &mut buffers, task)?.map_err(|(side, error)| failed(paths[side], &error))
}

type ReadFailure = (Side, io::Error);

fn same_bytes<P: AsRef<Path>>(
    paths: &Sides<P>,
    buffers: &mut [Vec<u8>; 2],
    task: &Task,
) -> Result<Result<bool, ReadFailure>, Stop> {
    let open = |side: Side| open(paths[side].as_ref()).map_err(|error| (side, error));
    let (mut left, mut right) = match (open(Side::Left), open(Side::Right)) {
        (Ok(left), Ok(right)) => (left, right),
        (Err(failure), _) | (_, Err(failure)) => return Ok(Err(failure)),
    };
    let [left_buffer, right_buffer] = buffers;
    loop {
        task.check()?;
        let left_length = match read_full(&mut left, left_buffer) {
            Ok(length) => length,
            Err(error) => return Ok(Err((Side::Left, error))),
        };
        let right_length = match read_full(&mut right, right_buffer) {
            Ok(length) => length,
            Err(error) => return Ok(Err((Side::Right, error))),
        };
        if left_buffer[..left_length] != right_buffer[..right_length] {
            return Ok(Ok(false));
        }
        if left_length == 0 {
            return Ok(Ok(true));
        }
    }
}

fn open(path: &Path) -> io::Result<File> {
    File::open(path)
}

fn read_full(file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(length) => filled += length,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}
