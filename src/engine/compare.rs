use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use super::contents::{Difference, apply, compare_contents, without_the_gone};
use super::{Stop, Task};
use crate::model::{CompareOptions, Comparison, EntryId, Kind, NewNode, Tree};
use crate::side::{Side, Sides};

pub type Pair = Sides<PathBuf>;

pub fn compare(
    trees: Sides<Arc<Tree>>,
    pairs: &[Pair],
    options: CompareOptions,
    task: &Task,
) -> Result<Comparison, Stop> {
    let mut trees = trees;
    let partners: HashMap<EntryId, EntryId> = pairs
        .iter()
        .filter_map(|pair| {
            Some((
                trees[Side::Left].find(&pair[Side::Left])?,
                trees[Side::Right].find(&pair[Side::Right])?,
            ))
        })
        .collect();
    let mut comparison = layout(&trees, &partners, options, task)?;
    if options.contents {
        let mut found: Vec<Difference> = compare_contents(&comparison, task)?;
        if without_the_gone(&mut trees, &comparison, &found) {
            let rebuilt = layout(&trees, &partners, options, task)?;
            found.retain_mut(|(id, _)| {
                let entries = comparison.entries(*id);
                let Some(left) = entries[Side::Left] else {
                    return false;
                };
                *id = rebuilt.node_of(Side::Left, left);
                rebuilt.entries(*id) == entries
            });
            comparison = rebuilt;
        }
        apply(&mut comparison, found);
    }
    comparison.summarize();
    Ok(comparison)
}

fn layout(
    trees: &Sides<Arc<Tree>>,
    partners: &HashMap<EntryId, EntryId>,
    options: CompareOptions,
    task: &Task,
) -> Result<Comparison, Stop> {
    let mut comparison = Comparison::new(trees.clone(), options);
    let mut pending = vec![Comparison::ROOT];
    while let Some(id) = pending.pop() {
        task.check()?;
        let is_unreadable = |(side, entry): (Side, &Option<EntryId>)| {
            entry.is_some_and(|entry| trees[side].error(entry).is_some())
        };
        if comparison.is_folder(id) && !comparison.entries(id).iter().any(is_unreadable) {
            let children = match_children(trees, comparison.entries(id), partners);
            pending.extend(comparison.set_children(id, children));
        }
    }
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
