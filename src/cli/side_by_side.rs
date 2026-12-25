use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::OnceLock;

use ratatui::buffer::{Buffer, Cell as Drawn};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::{Failure, check, diff};
use crate::diff::{Layout, Row, is_binary, read};
use crate::engine::{self, Task};
use crate::line::{self, Cell, header, line_color};
use crate::model::{Comparison, NodeId, Status};
use crate::remote;
use crate::side::{Side, Sides};
use crate::theme::{self, BOLD, DIM, RESET};
use crate::ui::file::{CONTEXT, load, load::UNENDED};
use crate::{format, text};

const PIPE_WIDTH: usize = 160;
// Rows of two files one worker draws at a time.
const PART: usize = 2048;
const WIDTHS: std::ops::RangeInclusive<usize> = 20..=4096;
const BETWEEN: &str = " │ ";
// Room kept beside a folder line's indent for the longest size and its space.
const SIZE_ROOM: usize = 10;
// "  M " before the two columns of a folder line.
const STATUS_WIDTH: usize = 4;
const LEAST_SIZED_NAME: usize = 8;

pub(super) fn width() -> usize {
    let set = std::env::var("COLUMNS")
        .ok()
        .and_then(|columns| columns.parse().ok())
        .filter(|&columns| columns > 0);
    set.or_else(|| terminal_width().map(usize::from))
        .unwrap_or(PIPE_WIDTH)
        .clamp(*WIDTHS.start(), *WIDTHS.end())
}

// The terminal the user sits at, which a pipe leaves to the error stream and to /dev/tty.
#[cfg(unix)]
fn terminal_width() -> Option<u16> {
    use std::os::fd::AsFd;

    let columns = |terminal: std::os::fd::BorrowedFd| {
        let size = rustix::termios::tcgetwinsize(terminal).ok()?;
        (size.ws_col > 0).then_some(size.ws_col)
    };
    columns(std::io::stdout().as_fd())
        .or_else(|| columns(std::io::stderr().as_fd()))
        .or_else(|| columns(std::fs::File::open("/dev/tty").ok()?.as_fd()))
}

// Windows asks the console itself, whatever the streams are.
#[cfg(not(unix))]
fn terminal_width() -> Option<u16> {
    let (columns, _) = ratatui::crossterm::terminal::size().ok()?;
    (columns > 0).then_some(columns)
}

pub(super) fn files(
    out: &mut impl Write,
    files: &Sides<PathBuf>,
    width: usize,
) -> Result<ExitCode, Failure> {
    let contents = Sides::try_from_fn(|side| read(&files[side]))?;
    let [left, right] = contents.as_ref().into_array();
    if left != right && (is_binary(left) || is_binary(right)) {
        writeln!(out, "Binary files differ")?;
        return Ok(ExitCode::SUCCESS);
    }
    let document = load::document(contents, &Task::default())?;
    if document.blocks.is_empty() {
        writeln!(out, "Files are identical")?;
        return Ok(ExitCode::SUCCESS);
    };

    let layout = Layout::new(&document.blocks, document.texts[Side::Left].len(), CONTEXT);
    let gutter = layout
        .last_line()
        .checked_ilog10()
        .map_or(1, |log| log as usize + 1);
    let between = BETWEEN.chars().count();
    // Two columns for a wide character, however narrow the terminal claims to be.
    let half = ((width - between) / 2).max(gutter + 4);
    let columns = half - gutter - 2;
    let names = Sides::from_fn(|side| remote::name(&files[side]));
    titles(out, &names, half)?;

    let panel = |x| Rect::new(x as u16, 0, half as u16, 1);
    let panels = Sides::new(panel(0), panel(half + between));
    let render = |out: &mut Vec<u8>, buffer: &mut Buffer, row: usize| {
        let mut print = |draw: &dyn Fn(&mut Buffer)| {
            buffer.reset();
            buffer.set_string(half as u16, 0, BETWEEN, theme::dim());
            draw(buffer);
            out.extend_from_slice(ansi(buffer).as_bytes());
            out.push(b'\n');
        };
        match layout.row(&document.blocks, row) {
            Row::Header { skipped } => print(&|buffer| {
                for panel in panels.as_ref().into_array() {
                    header(buffer, *panel, 0, skipped);
                }
            }),
            Row::Lines {
                left,
                right,
                changed,
            } => {
                let lines = Sides::new(left, right);
                let words = match (changed, left, right) {
                    (true, Some(left), Some(right)) => Some(document.words(left, right)),
                    _ => None,
                };
                let shown = Sides::from_fn(|side| {
                    let line = lines[side]?;
                    Some(document.texts[side].shown(line))
                });
                let starts = shown
                    .as_ref()
                    .map(|line| line.map(|line| line::breaks(line, columns)));
                let unended = document.unended(left, right, changed, columns);
                let height = |side| {
                    let note = unended.as_ref().filter(|(unended, _)| *unended == side);
                    starts[side].as_ref().map_or(0, Vec::len) + note.map_or(0, |note| note.1.len())
                };
                for row in 0..height(Side::Left).max(height(Side::Right)) {
                    print(&|buffer| {
                        for side in Side::ALL {
                            let starts = starts[side].as_deref().unwrap_or_default();
                            let changed_words =
                                words.as_ref().map_or(&[][..], |words| match side {
                                    Side::Left => &words.left,
                                    Side::Right => &words.right,
                                });
                            let text = shown[side]
                                .and_then(|line| piece(line, starts, row, changed_words));
                            let note = unended
                                .as_ref()
                                .filter(|(unended, _)| *unended == side)
                                .and_then(|(_, breaks)| {
                                    piece(UNENDED, breaks, row.checked_sub(starts.len())?, &[])
                                });
                            let color = match note {
                                Some(_) => Some(theme::DIM_TEXT),
                                None => {
                                    line_color(side, changed, text.is_some(), lines[side.other()])
                                }
                            };
                            let cell = Cell {
                                number: lines[side].filter(|_| row == 0).map(|line| line + 1),
                                color,
                                piece: text.or(note),
                                focused_side: false,
                                in_focus: false,
                            };
                            cell.draw(buffer, panels[side], 0, gutter, columns);
                        }
                    });
                }
            }
        }
    };
    let area = Rect::new(0, 0, (2 * half + between) as u16, 1);
    let parts: Vec<OnceLock<Vec<u8>>> = (0..layout.len().div_ceil(PART))
        .map(|_| OnceLock::new())
        .collect();
    engine::for_each(
        parts.len(),
        || Buffer::empty(area),
        |buffer, part| {
            let mut printed = Vec::new();
            for row in part * PART..layout.len().min((part + 1) * PART) {
                render(&mut printed, buffer, row);
            }
            // Each part is handed to one worker only.
            let _ = parts[part].set(printed);
            Ok(())
        },
    )?;
    for part in parts.iter().filter_map(OnceLock::get) {
        out.write_all(part)?;
    }
    Ok(ExitCode::SUCCESS)
}

// The part of a wrapped line that its `row` shows.
fn piece<'a>(
    line: &'a [u8],
    starts: &[usize],
    row: usize,
    changed: &'a [std::ops::Range<usize>],
) -> Option<line::Piece<'a>> {
    Some(line::Piece {
        line,
        from: *starts.get(row)?,
        to: starts.get(row + 1).copied().unwrap_or(line.len()),
        changed,
        cut_mark: false,
        skip: 0,
    })
}

fn titles(out: &mut impl Write, names: &Sides<String>, half: usize) -> std::io::Result<()> {
    let names = names.as_ref().into_array().map(String::as_str);
    let [left, right] = text::keep_apart(names, half);
    let gap = " ".repeat(half.saturating_sub(text::width(&left)));
    writeln!(
        out,
        "{BOLD}{left}{RESET}{gap}{DIM}{BETWEEN}{RESET}{BOLD}{right}{RESET}"
    )
}

fn ansi(buffer: &Buffer) -> String {
    let cells = &buffer.content;
    let end = cells
        .iter()
        .rposition(|cell| cell.symbol() != " ")
        .map_or(0, |last| last + 1);
    let mut line = String::new();
    let mut style = Style::new();
    // The cells a wide character covers hold nothing to print.
    let mut covered = 0;
    for cell in &cells[..end] {
        if covered > 0 {
            covered -= 1;
            continue;
        }
        covered = text::width(cell.symbol()).saturating_sub(1);
        let next = shown_style(cell);
        if next != style {
            if style != Style::new() {
                line.push_str(RESET);
            }
            if next.add_modifier.contains(Modifier::BOLD) {
                line.push_str(BOLD);
            }
            if next.add_modifier.contains(Modifier::DIM) {
                line.push_str(DIM);
            }
            line.push_str(next.fg.map_or("", theme::ansi));
            style = next;
        }
        line.push_str(cell.symbol());
    }
    if style != Style::new() {
        line.push_str(RESET);
    }
    line
}

fn shown_style(cell: &Drawn) -> Style {
    let mut style = Style::new().add_modifier(cell.modifier & (Modifier::BOLD | Modifier::DIM));
    if !theme::ansi(cell.fg).is_empty() {
        style = style.fg(cell.fg);
    }
    style
}

pub(super) fn folders(
    out: &mut impl Write,
    comparison: &Comparison,
    only: Option<Status>,
    width: usize,
) -> Result<ExitCode, Failure> {
    let counts = diff::counts(comparison, only);
    let lines = diff::different(comparison, super::Format::Tree, only);
    let between = BETWEEN.chars().count();
    let half = (width - STATUS_WIDTH - between) / 2;
    let names = Sides::from_fn(|side| diff::root_name(comparison, side));
    write!(out, "{:STATUS_WIDTH$}", "")?;
    titles(out, &names, half)?;
    writeln!(out)?;
    for line in &lines {
        let status = comparison.status(line.id);
        let color = diff::color(status);
        let entries = Side::ALL.map(|side| entry(comparison, line.id, side, line.depth, half));
        let height = entries.iter().flatten().map(|entry| entry.rows.len()).max();
        for row in 0..height.unwrap_or(0) {
            let [left, right] = entries.each_ref().map(|entry| {
                let entry = entry.as_ref()?;
                let size = if row == 0 { entry.size.as_str() } else { "" };
                Some((entry.rows.get(row)?.as_str(), size))
            });
            match row {
                0 => write!(out, "  {color}{}{RESET} ", diff::symbol(status))?,
                _ => write!(out, "{:STATUS_WIDTH$}", "")?,
            }
            match left {
                Some((name, size)) => column(out, color, name, size, half)?,
                None => write!(out, "{:half$}", "")?,
            }
            write!(out, "{DIM}{}{RESET}", BETWEEN.trim_end())?;
            if let Some((name, size)) = right {
                write!(out, " ")?;
                // Nothing is padded past a right name that has no size.
                column(
                    out,
                    color,
                    name,
                    size,
                    if size.is_empty() { 0 } else { half },
                )?;
            }
            writeln!(out)?;
        }
    }
    writeln!(out, "\n{DIM}{}{RESET}", check::summary(&counts))?;
    Ok(ExitCode::SUCCESS)
}

struct Entry {
    // The name, indented, on as many rows as its column needs.
    rows: Vec<String>,
    size: String,
}

fn column(
    out: &mut impl Write,
    color: &str,
    name: &str,
    size: &str,
    half: usize,
) -> std::io::Result<()> {
    let gap = half.saturating_sub(text::width(name) + size.len());
    write!(out, "{color}{name}{RESET}{:gap$}", "")?;
    if !size.is_empty() {
        write!(out, "{DIM}{size}{RESET}")?;
    }
    Ok(())
}

fn wrapped(name: &str, columns: usize) -> impl Iterator<Item = &str> {
    let mut rest = name;
    std::iter::from_fn(move || {
        // A character wider than the column still gets its row.
        let end = match text::cut(rest, columns).len() {
            0 => rest.chars().next()?.len_utf8(),
            end => end,
        };
        let (row, left) = rest.split_at(end);
        rest = left;
        Some(row)
    })
}

// Indent and name fit in `half` columns with room for the size.
fn entry(
    comparison: &Comparison,
    id: NodeId,
    side: Side,
    depth: usize,
    half: usize,
) -> Option<Entry> {
    let entry = comparison.entry(id, side)?;
    let is_folder = comparison.is_folder(id);
    let mut size = match is_folder {
        true => String::new(),
        false => format::size(comparison.tree(side).size(entry)),
    };
    if half < size.len() + 1 + LEAST_SIZED_NAME {
        size.clear();
    }
    let room = match size.is_empty() {
        true => half,
        false => half - size.len() - 1,
    };
    // The same bound for every line of a column: a child is never left of its folder.
    let indent = (2 * depth).min(half.saturating_sub(SIZE_ROOM) / 2);
    let name = format!(
        "{}{}",
        text::name(comparison.name(id, side)),
        diff::suffix(comparison.tree(side).kind(entry)),
    );
    let pad = " ".repeat(indent);
    Some(Entry {
        rows: wrapped(&name, room.saturating_sub(indent))
            .map(|row| format!("{pad}{row}"))
            .collect(),
        size,
    })
}
