use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::{Map, Value};

use super::args::Args;
use super::{Failure, check};
use crate::diff::{self, FileDifference, LineCounts};
use crate::engine::Task;
use crate::model::{Comparison, Counts, Kind, NodeId, Sort, Status};
use crate::side::{Side, Sides};
use crate::theme::{self, BOLD, DIM, RESET};
use crate::{format, text};

struct Line {
    id: NodeId,
    depth: usize,
    lines: Option<LineCounts>,
}

pub(super) fn folders(
    out: &mut impl Write,
    comparison: &Comparison,
    args: &Args,
    only: Option<Status>,
) -> Result<ExitCode, Failure> {
    let mut lines = different(comparison, only);
    let mut counts = Counts::default();
    for line in &lines {
        if !comparison.is_folder(line.id) {
            match comparison.status(line.id) {
                Status::Identical => {}
                Status::Modified => counts.modified += 1,
                Status::Only(side) => counts.only[side] += 1,
            }
        }
    }
    let summary = check::summary(&counts);
    if args.stat {
        writeln!(out, "{summary}")?;
        return Ok(ExitCode::SUCCESS);
    }
    let format = args.format.as_deref().unwrap_or("tree");
    if !["tree", "flat", "json"].contains(&format) {
        return Ok(ExitCode::SUCCESS);
    }

    count_lines(comparison, &mut lines);
    match format {
        "tree" => {
            tree(out, comparison, &lines)?;
            writeln!(out, "\n{DIM}{summary}{RESET}")?;
        }
        "flat" => flat(out, comparison, &lines)?,
        _ => {
            let entries = lines
                .iter()
                .filter(|line| !comparison.is_folder(line.id))
                .map(|line| json(comparison, line))
                .collect();
            let json = serde_json::to_string_pretty(&Value::Array(entries))
                .map_err(|error| error.to_string())?;
            writeln!(out, "{json}")?;
        }
    }
    Ok(ExitCode::SUCCESS)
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

fn different(comparison: &Comparison, only: Option<Status>) -> Vec<Line> {
    let sort = Sort::default();
    let mut lines = Vec::new();
    let mut pending = vec![(Comparison::ROOT, 0)];
    while let Some((id, depth)) = pending.pop() {
        if id != Comparison::ROOT {
            let status = comparison.status(id);
            if status == Status::Identical || only.is_some_and(|only| only != status) {
                continue;
            }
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

fn count_lines(comparison: &Comparison, lines: &mut [Line]) {
    let task = Task::default();
    for line in lines {
        let is_file = |side| {
            comparison
                .entry(line.id, side)
                .is_some_and(|entry| comparison.tree(side).kind(entry) == Kind::File)
        };
        if Side::ALL.into_iter().all(is_file) {
            let paths = Sides::from_fn(|side| comparison.absolute_path(line.id, side));
            if let Ok(FileDifference::Lines(counts)) = diff::compare_files(&paths, &task) {
                line.lines = Some(counts);
            }
        }
    }
}

fn tree(out: &mut impl Write, comparison: &Comparison, lines: &[Line]) -> std::io::Result<()> {
    let root = |side| {
        let root = comparison.tree(side).root();
        match &root.label {
            Some(label) => text::escape(label).into_owned(),
            None => text::name(root.path.as_os_str()),
        }
    };
    writeln!(
        out,
        "{BOLD}{}{RESET}  {DIM}↔{RESET}  {BOLD}{}{RESET}\n",
        root(Side::Left),
        root(Side::Right)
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

fn size(comparison: &Comparison, id: NodeId, side: Side) -> Option<u64> {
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

fn color(status: Status) -> &'static str {
    theme::status(status).map_or("", theme::ansi)
}

fn symbol(status: Status) -> char {
    match status {
        Status::Identical => ' ',
        Status::Modified => 'M',
        Status::Only(Side::Left) => '-',
        Status::Only(Side::Right) => '+',
    }
}

fn suffix(kind: Kind) -> &'static str {
    match kind {
        Kind::Folder => "/",
        Kind::Symlink => "@",
        _ => "",
    }
}
