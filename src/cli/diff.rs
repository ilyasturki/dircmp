use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Mutex, PoisonError};

use serde_json::{Map, Value};

use super::args::Format;
use super::{Failure, check};
use crate::diff::{self, FileDifference, LineCounts};
use crate::engine::{self, Stop, Task};
use crate::model::{Comparison, Counts, Kind, NodeId, Sort, Status};
use crate::side::{Side, Sides};
use crate::theme::{self, BOLD, DIM, RESET};
use crate::{format, text};

// Both files are held in memory to count their lines.
const MOST_COUNTED: u64 = 100 << 20;
const SMALL: u64 = 1 << 20;

pub(super) struct Line {
    pub id: NodeId,
    pub depth: usize,
    lines: Option<LineCounts>,
}

pub(super) fn summary(
    out: &mut impl Write,
    comparison: &Comparison,
    only: Option<Status>,
) -> Result<ExitCode, Failure> {
    writeln!(out, "{}", check::summary(&counts(comparison, only)))?;
    Ok(ExitCode::SUCCESS)
}

pub(super) fn folders(
    out: &mut impl Write,
    comparison: &Comparison,
    format: Format,
    only: Option<Status>,
) -> Result<ExitCode, Failure> {
    let counts = counts(comparison, only);
    let mut lines = different(comparison, format, only);
    count_lines(comparison, &mut lines)?;
    match format {
        Format::Tree => {
            tree(out, comparison, &lines)?;
            writeln!(out, "\n{DIM}{}{RESET}", check::summary(&counts))?;
        }
        Format::Flat => flat(out, comparison, &lines)?,
        Format::Json => {
            let entries = lines.iter().map(|line| json(comparison, line)).collect();
            let json = serde_json::to_string_pretty(&Value::Array(entries))
                .map_err(|error| error.to_string())?;
            writeln!(out, "{json}")?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(super) fn counts(comparison: &Comparison, only: Option<Status>) -> Counts {
    let all = comparison.counts(Comparison::ROOT);
    let mut counts = Counts::default();
    if only.is_none_or(|only| only == Status::Modified) {
        counts.modified = all.modified;
    }
    for side in Side::ALL {
        if only.is_none_or(|only| only == Status::Only(side)) {
            counts.only[side] = all.only[side];
        }
    }
    counts
}

pub(super) fn files(out: &mut impl Write, files: &Sides<PathBuf>) -> Result<ExitCode, Failure> {
    let contents = Sides::try_from_fn(|side| diff::read(&files[side]))?;
    let [left, right] = contents.as_ref().into_array();
    if left != right && (diff::is_binary(left) || diff::is_binary(right)) {
        writeln!(out, "Binary files differ")?;
        return Ok(ExitCode::SUCCESS);
    }
    let lines = contents.as_ref().map(|content| diff::split_lines(content));
    let blocks = diff::diff_lines(&lines[Side::Left], &lines[Side::Right], &Task::default())?;
    let removed = theme::ansi(theme::DIFF_REMOVED_LINE);
    let added = theme::ansi(theme::DIFF_ADDED_LINE);
    for block in &blocks {
        for (color, sign, lines) in [
            (removed, "- ", &lines[Side::Left][block.left.clone()]),
            (added, "+ ", &lines[Side::Right][block.right.clone()]),
        ] {
            for line in lines {
                write!(out, "{color}{sign}")?;
                out.write_all(line.strip_suffix(b"\n").unwrap_or(line))?;
                writeln!(out, "{RESET}")?;
            }
        }
    }
    if blocks.is_empty() {
        writeln!(out, "Files are identical")?;
    }
    Ok(ExitCode::SUCCESS)
}

pub(super) fn different(
    comparison: &Comparison,
    format: Format,
    only: Option<Status>,
) -> Vec<Line> {
    let sort = Sort::default();
    let is_listed = |id| {
        let status = comparison.status(id);
        let is_leaf = comparison.children(id).is_empty();
        if format == Format::Json && !is_leaf {
            return false;
        }
        match only {
            Some(Status::Only(side)) if status == Status::Modified && format == Format::Tree => {
                comparison.counts(id).only[side] > 0
            }
            only => only.is_none_or(|only| only == status),
        }
    };
    let mut lines = Vec::new();
    let mut pending = vec![(Comparison::ROOT, 0)];
    while let Some((id, depth)) = pending.pop() {
        if comparison.status(id) == Status::Identical {
            continue;
        }
        if id != Comparison::ROOT && is_listed(id) {
            lines.push(Line {
                id,
                depth: depth - 1,
                lines: None,
            });
        }
        pending.extend(
            comparison
                .sorted_children(id, &sort)
                .into_iter()
                .rev()
                .map(|child| (child, depth + 1)),
        );
    }
    lines
}

fn count_lines(comparison: &Comparison, lines: &mut [Line]) -> Result<(), Stop> {
    let mut countable: Vec<(u64, usize)> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            let mut largest = 0;
            for side in Side::ALL {
                let tree = comparison.tree(side);
                let entry = comparison.entry(line.id, side)?;
                if tree.kind(entry) != Kind::File {
                    return None;
                }
                largest = largest.max(tree.size(entry));
            }
            (largest <= MOST_COUNTED).then_some((largest, index))
        })
        .collect();
    countable.sort_unstable();
    let small = countable.partition_point(|(size, _)| *size <= SMALL);

    let task = Task::default();
    let counted = Mutex::new(Vec::new());
    let count = |index: usize| {
        let paths = Sides::from_fn(|side| comparison.absolute_path(lines[index].id, side));
        if let Ok(FileDifference::Lines(counts)) = diff::compare_files(&paths, &task) {
            let mut counted = counted.lock().unwrap_or_else(PoisonError::into_inner);
            counted.push((index, counts));
        }
    };
    let (small, large) = countable.split_at(small);
    engine::for_each(
        small.len(),
        || (),
        |(), nth| {
            count(small[nth].1);
            Ok(())
        },
    )?;
    for &(_, index) in large {
        count(index);
    }
    for (index, counts) in counted.into_inner().unwrap_or_else(PoisonError::into_inner) {
        lines[index].lines = Some(counts);
    }
    Ok(())
}

fn tree(out: &mut impl Write, comparison: &Comparison, lines: &[Line]) -> std::io::Result<()> {
    writeln!(
        out,
        "{BOLD}{}{RESET}  {DIM}↔{RESET}  {BOLD}{}{RESET}\n",
        root_name(comparison, Side::Left),
        root_name(comparison, Side::Right)
    )?;
    for line in lines {
        let status = comparison.status(line.id);
        let color = color(status);
        let name = text::name(comparison.name(line.id, side(comparison, line.id)));
        write!(
            out,
            "  {color}{}{RESET} {}{color}{name}{}{RESET}",
            symbol(status),
            "  ".repeat(line.depth),
            suffix(comparison.kind(line.id)),
        )?;
        if !comparison.is_folder(line.id) {
            let sizes: Vec<String> = Side::ALL
                .into_iter()
                .filter_map(|side| Some(format::size(size(comparison, line.id, side)?)))
                .collect();
            write!(out, "  {DIM}({RESET}{DIM}{}{RESET}", sizes.join(" → "))?;
            let counts = changes(line.lines);
            if !counts.is_empty() {
                write!(out, "{DIM}, {RESET}{counts}")?;
            }
            write!(out, "{DIM}){RESET}")?;
        }
        writeln!(out)?;
    }
    Ok(())
}

pub(super) fn root_name(comparison: &Comparison, side: Side) -> String {
    let root = comparison.tree(side).root();
    match &root.label {
        Some(label) => text::escape(label).into_owned(),
        None => text::name(root.path.as_os_str()),
    }
}

fn flat(out: &mut impl Write, comparison: &Comparison, lines: &[Line]) -> std::io::Result<()> {
    for line in lines {
        let status = comparison.status(line.id);
        let path = comparison.relative_path(line.id, side(comparison, line.id));
        write!(
            out,
            "{}{} {}{}{RESET}",
            color(status),
            symbol(status),
            text::name(path.as_os_str()),
            suffix(comparison.kind(line.id)),
        )?;
        let counts = changes(line.lines);
        if !counts.is_empty() {
            write!(out, "  {counts}")?;
        }
        writeln!(out)?;
    }
    Ok(())
}

fn json(comparison: &Comparison, line: &Line) -> Value {
    let id = line.id;
    let path = comparison.relative_path(id, side(comparison, id));
    let mut entry = Map::new();
    let mut add = |key: &str, value: Value| {
        entry.insert(key.to_owned(), value);
    };
    add("path", path.to_string_lossy().into());
    let status = match comparison.status(id) {
        Status::Identical => "identical",
        Status::Modified => "modified",
        Status::Only(Side::Left) => "only-left",
        Status::Only(Side::Right) => "only-right",
    };
    add("status", status.into());
    let kind = match comparison.kind(id) {
        Kind::File => "file",
        Kind::Folder => "directory",
        Kind::Symlink => "symlink",
        Kind::Special => "special",
        Kind::Unreadable => "unreadable",
    };
    add("type", kind.into());
    for side in Side::ALL {
        if let Some(size) = size(comparison, id, side) {
            add(&format!("{}Size", side.label()), size.into());
        }
    }
    for side in Side::ALL {
        let link = comparison
            .entry(id, side)
            .and_then(|entry| comparison.tree(side).link(entry));
        if let Some(link) = link {
            let target = link.target.to_string_lossy();
            add(&format!("{}LinkTarget", side.label()), target.into());
        }
    }
    if let Some(counts) = line.lines {
        add("linesAdded", counts.added.into());
        add("linesRemoved", counts.removed.into());
    }
    Value::Object(entry)
}

fn side(comparison: &Comparison, id: NodeId) -> Side {
    comparison
        .entries(id)
        .first()
        .map_or(Side::Left, |(side, _)| side)
}

pub(super) fn size(comparison: &Comparison, id: NodeId, side: Side) -> Option<u64> {
    comparison
        .entry(id, side)
        .map(|entry| comparison.tree(side).size(entry))
}

fn changes(counts: Option<LineCounts>) -> String {
    let counts = counts.unwrap_or_default();
    [
        ('+', theme::DIFF_ADDED_COUNT, counts.added),
        ('-', theme::DIFF_REMOVED_COUNT, counts.removed),
    ]
    .into_iter()
    .filter(|(_, _, count)| *count > 0)
    .map(|(sign, color, count)| format!("{}{sign}{count}{RESET}", theme::ansi(color)))
    .collect::<Vec<_>>()
    .join(" ")
}

pub(super) fn color(status: Status) -> &'static str {
    theme::status(status).map_or("", theme::ansi)
}

pub(super) fn symbol(status: Status) -> char {
    match status {
        Status::Identical => ' ',
        Status::Modified => 'M',
        Status::Only(Side::Left) => '-',
        Status::Only(Side::Right) => '+',
    }
}

pub(super) fn suffix(kind: Kind) -> &'static str {
    match kind {
        Kind::Folder => "/",
        Kind::Symlink => "@",
        _ => "",
    }
}
