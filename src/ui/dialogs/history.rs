use std::ops::Range;
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::engine::{Act, Change, Step};
use crate::model::Root;
use crate::settings::held_ctrl;
use crate::side::Side;
use crate::text;
use crate::theme;
use crate::ui::{Action, Canvas, Context, Shared, View, widgets};

const COLUMNS: usize = 46;
const MARK: usize = 2;
const ACT: usize = 7;
const DIRECTION: usize = 6;
const LONGEST_DIRECTION: usize = 16;
// Under this many columns, a name comes before its count.
const LEAST_NAME: usize = 12;
// The chosen line, its refusal, and a line above and below that count the others.
const LEAST_SCROLLED: usize = 4;

#[derive(Clone, Copy)]
enum Way {
    Undo,
    Redo,
}

struct Run {
    way: Way,
    left: usize,
}

pub struct HistoryDialog {
    // From the last undone, at the top, to the first done.
    cursor: usize,
    offset: usize,
    page: usize,
    pending_g: bool,
    seen: u64,
    run: Option<Run>,
    refused: Option<String>,
    closing: bool,
}

struct Row {
    act: &'static str,
    direction: String,
    name: String,
    // What `name` is paired with.
    pair: Option<String>,
    count: Option<String>,
}

impl HistoryDialog {
    pub fn new(shared: &Shared) -> Self {
        Self {
            cursor: next(shared),
            offset: 0,
            page: 1,
            pending_g: false,
            seen: shared.disk_version(),
            run: None,
            refused: None,
            closing: false,
        }
    }

    // Which way the chosen line is from now, and how many steps away.
    fn aim(&self, shared: &Shared) -> Option<Run> {
        let undone = shared.steps().undone.len();
        if count(shared) == 0 {
            return None;
        }
        Some(match self.cursor.checked_sub(undone) {
            Some(below) => Run {
                way: Way::Undo,
                left: below + 1,
            },
            None => Run {
                way: Way::Redo,
                left: undone - self.cursor,
            },
        })
    }

    fn start(&mut self, run: Run, shared: &mut Shared) {
        self.refused = None;
        match run.way {
            Way::Undo => shared.undo(),
            Way::Redo => shared.redo(),
        }
        self.run = Some(run);
    }

    fn lines(&self, shared: &Shared, columns: usize) -> (Vec<Shown>, Range<usize>) {
        let steps = shared.steps();
        let undone = steps.undone.len();
        let rows: Vec<Row> = steps
            .undone
            .iter()
            .chain(steps.done.iter().rev())
            .map(|step| Row::new(step, shared))
            .collect();
        let widest = rows.iter().map(|row| text::width(&row.direction)).max();
        let direction = (widest.unwrap_or(0) + 1).max(DIRECTION);
        let mut lines = Vec::with_capacity(rows.len() + 2);
        let mut chosen = 0..0;
        for (index, row) in rows.iter().enumerate() {
            if index == undone {
                lines.push(Shown::Other(rule(columns)));
            }
            let is_chosen = index == self.cursor;
            let is_reached = match index < undone {
                true => index >= self.cursor,
                false => index <= self.cursor,
            };
            let mark = match &self.refused {
                Some(_) if is_chosen => Span::styled("✗ ", Style::new().fg(theme::ERROR_TEXT)),
                None if is_reached => Span::styled("▌ ", Style::new().fg(theme::SELECTION_MARKER)),
                _ => "  ".into(),
            };
            let style = if is_chosen {
                Style::new().add_modifier(Modifier::REVERSED)
            } else if index < undone && !is_reached {
                theme::dim()
            } else {
                Style::new()
            };
            if is_chosen {
                chosen.start = lines.len();
            }
            let mut spans = vec![mark];
            spans.extend(row.spans(columns.saturating_sub(MARK), direction, style));
            lines.push(Shown::Step(Line::from(spans)));
            if let Some(why) = self.refused.as_ref().filter(|_| is_chosen) {
                let style = Style::new().fg(theme::ERROR_TEXT);
                let why = text::wrap(why, columns.saturating_sub(MARK), "");
                lines.extend(why.into_iter().map(|line| {
                    Shown::Other(Line::from(vec!["  ".into(), Span::styled(line, style)]))
                }));
            }
            if is_chosen {
                chosen.end = lines.len();
            }
        }
        if undone == rows.len() {
            lines.push(Shown::Other(rule(columns)));
        }
        (lines, chosen)
    }

    // What `room` lines show, the first and the last counting the steps beyond them.
    fn in_sight(
        &mut self,
        lines: Vec<Shown>,
        chosen: &Range<usize>,
        room: usize,
    ) -> Vec<Line<'static>> {
        self.page = room.saturating_sub(2).max(1);
        if lines.len() <= room || room < LEAST_SCROLLED {
            self.offset = 0;
            return lines.into_iter().map(Shown::line).collect();
        }
        self.offset = self
            .offset
            .min(lines.len() - room)
            .max((chosen.end + 1).min(lines.len()).saturating_sub(room))
            .min(chosen.start.saturating_sub(1));
        let (first, end) = (self.offset, self.offset + room);
        let beyond = |hidden: &[Shown], arrow, said| {
            let steps = hidden.iter().filter(|line| matches!(line, Shown::Step(_)));
            Line::styled(format!("  {arrow} {} {said}", steps.count()), theme::dim())
        };
        let above = (first > 0).then(|| beyond(&lines[..=first], '↑', "newer"));
        let below = (end < lines.len()).then(|| beyond(&lines[end - 1..], '↓', "older"));
        let mut shown: Vec<Line> = lines
            .into_iter()
            .skip(first)
            .take(room)
            .map(Shown::line)
            .collect();
        if let Some(above) = above {
            shown[0] = above;
        }
        if let Some(below) = below {
            shown[room - 1] = below;
        }
        shown
    }
}

enum Shown {
    Step(Line<'static>),
    Other(Line<'static>),
}

impl Shown {
    fn line(self) -> Line<'static> {
        match self {
            Shown::Step(line) | Shown::Other(line) => line,
        }
    }
}

// The step `u` would undo or, once all are undone, the last one.
fn next(shared: &Shared) -> usize {
    (shared.steps().undone.len()).min(count(shared).saturating_sub(1))
}

fn count(shared: &Shared) -> usize {
    shared.steps().undone.len() + shared.steps().done.len()
}

// "Not undone. It changed since: /a/path" with the name first, the row above saying where.
fn said(why: &str) -> String {
    let parts = why.split_once(". ").and_then(|(what, rest)| {
        let (reason, path) = rest
            .split_once(": ")
            .filter(|(_, path)| !path.contains(". "))?;
        let name = Path::new(path).file_name()?;
        Some(format!("{what}. {}: {reason}", text::name(name)))
    });
    parts.unwrap_or_else(|| text::escape(why).into_owned())
}

fn rule(columns: usize) -> Line<'static> {
    let rule = format!("── now {}", "─".repeat(columns.saturating_sub(7)));
    let gray = Style::new().fg(theme::BORDER_UNFOCUSED);
    Line::styled(rule, gray)
}

impl Row {
    fn new(step: &Step, shared: &Shared) -> Self {
        let change = match step {
            Step::Files(change) => change,
            Step::Pair(change) => {
                let [left, right] =
                    Side::ALL.map(|side| text::name(change.pair[side].as_os_str()) + "/");
                return Self {
                    act: if change.added { "pair" } else { "unpair" },
                    direction: String::new(),
                    name: left,
                    pair: Some(right),
                    count: None,
                };
            }
        };
        let (place, path) = find(&change.root, &change.path, shared);
        let name = text::name(path.as_os_str());
        Self {
            act: match change.act {
                Act::Copy => "copy",
                Act::Hunk => "hunk",
                Act::Edit => "edit",
                Act::Delete => "delete",
            },
            direction: place.map_or_else(String::new, |place| direction(change, &place, shared)),
            name: match change.files {
                Some(_) => name + "/",
                None => name,
            },
            pair: None,
            count: change.files.map(|files| match files {
                1 => " 1 file".to_owned(),
                _ => format!(" {files} files"),
            }),
        }
    }

    fn spans(&self, columns: usize, direction: usize, style: Style) -> [Span<'static>; 2] {
        let start = text::pad(self.act, ACT) + &text::pad(&self.direction, direction);
        let start = text::cut(&start, columns).to_owned();
        let room = columns - text::width(&start);
        let count = self
            .count
            .as_deref()
            .filter(|count| text::width(count) + LEAST_NAME.min(text::width(&self.name)) <= room)
            .unwrap_or_default();
        let room = room - text::width(count);
        let name = match &self.pair {
            Some(pair) => {
                let half = room.saturating_sub(3) / 2;
                let [left, right] = text::keep_apart([&self.name, pair], half);
                format!("{left} ⇄ {right}")
            }
            None => text::keep_end(&self.name, room),
        };
        [
            Span::styled(start + &text::pad(&name, room), style),
            Span::styled(count.to_owned(), style.patch(theme::dim())),
        ]
    }
}

enum Place<'a> {
    Side(Side),
    Third(&'a Root),
}

// The folder on screen that holds `path`, below `root`, and the path to show for it.
fn find<'a>(root: &Path, path: &Path, shared: &'a Shared) -> (Option<Place<'a>>, PathBuf) {
    let whole = match path.as_os_str().is_empty() {
        true => root.to_owned(),
        false => root.join(path),
    };
    let places = (Side::ALL.into_iter())
        .map(|side| (Place::Side(side), &shared.root(side).path))
        .chain(shared.third().map(|root| (Place::Third(root), &root.path)));
    let holding = places
        .filter(|(_, holder)| whole.starts_with(holder))
        .max_by_key(|(_, holder)| (*holder == root, holder.components().count()));
    let below = match &holding {
        Some((_, holder)) => whole.strip_prefix(holder).unwrap_or(&whole),
        None => &whole,
    };
    let shown = match below.as_os_str().is_empty() {
        true => whole.file_name().map_or(whole.clone(), PathBuf::from),
        false => below.to_owned(),
    };
    (holding.map(|(place, _)| place), shown)
}

fn direction(change: &Change, place: &Place, shared: &Shared) -> String {
    let from = (change.from.as_deref()).map(|from| find(from, Path::new(""), shared).0);
    let said = match (from, place) {
        (Some(Some(Place::Side(from))), Place::Side(to)) if from != *to => {
            return match to {
                Side::Left => "←",
                Side::Right => "→",
            }
            .to_owned();
        }
        (None, Place::Side(side)) => return side.label().to_owned(),
        (Some(_), Place::Side(side)) => format!("to {}", shared.short_name(shared.root(*side))),
        (Some(_), Place::Third(root)) => format!("to {}", shared.short_name(root)),
        (None, Place::Third(root)) => format!("in {}", shared.short_name(root)),
    };
    text::ellipsize(&said, LONGEST_DIRECTION).into_owned()
}

impl View for HistoryDialog {
    fn draw(&mut self, canvas: &mut Canvas) {
        let shared = canvas.shared;
        let screen = widgets::dialog_room(canvas.area);
        let columns = COLUMNS.min(screen.width.into());
        let aim = self.aim(shared).map(|run| match run.way {
            Way::Undo => format!("<enter>: undo {}", run.left),
            Way::Redo => format!("<enter>: redo {}", run.left),
        });
        let hints = match &aim {
            None => vec!["esc: close"],
            Some(_) if self.refused.is_some() => {
                vec!["j/k: move", "u/U: one step", "esc: close"]
            }
            Some(aim) => vec!["j/k: move", aim, "u/U: one step"],
        };
        let mut footer = sheet::hints(&hints, columns);
        if hints.last() != Some(&"esc: close") {
            footer.push(Line::styled("esc: close", theme::dim()));
        }
        let (body, focus) = if aim.is_some() {
            let (lines, chosen) = self.lines(shared, columns);
            let room = usize::from(screen.height).saturating_sub(footer.len());
            let body = self.in_sight(lines, &chosen, room);
            let focus = chosen.start - self.offset..chosen.end - self.offset;
            (body, focus)
        } else {
            let said =
                "Copies, deletes, hunks and pairings land here. Quitting dircmp forgets them.";
            let mut body = vec![Line::from("Nothing to undo"), Line::default()];
            body.extend(
                text::wrap(said, columns, "")
                    .into_iter()
                    .map(|line| Line::styled(line, theme::dim())),
            );
            (body, 0..1)
        };
        Sheet {
            title: "History".to_owned(),
            width: u16::try_from(COLUMNS).ok(),
            header: Vec::new(),
            body,
            footer,
            focus,
            cursor: None,
        }
        .draw(canvas, &mut 0);
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        let closes = matches!(key.code, KeyCode::Esc | KeyCode::Char('q'));
        if held_ctrl(key).is_none() || closes {
            // The steps left are waited for: a refusal has to be seen.
            self.closing = self.run.as_ref().is_some_and(|run| run.left > 1);
            if !self.closing {
                context.push(Action::Close);
            }
            return;
        }
        if self.run.is_some() {
            return;
        }
        let shared = &mut *context.shared;
        if let Some(motion) = sheet::motion(key, &mut self.pending_g) {
            self.refused = None;
            self.cursor = sheet::moved(self.cursor, count(shared), motion, self.page);
            return;
        }
        if shared.is_operating() || held_ctrl(key) == Some(true) {
            return;
        }
        let one = |way| Run { way, left: 1 };
        match key.code {
            KeyCode::Char('u') => self.start(one(Way::Undo), shared),
            KeyCode::Char('U') => self.start(one(Way::Redo), shared),
            KeyCode::Enter if self.refused.is_none() => {
                if let Some(run) = self.aim(shared) {
                    self.start(run, shared);
                }
            }
            _ => {}
        }
    }

    fn poll(&mut self, context: &mut Context) -> bool {
        let shared = &mut *context.shared;
        let version = shared.disk_version();
        if std::mem::replace(&mut self.seen, version) == version || shared.is_operating() {
            return false;
        }
        let Some(run) = self.run.take() else {
            self.cursor = next(shared);
            return true;
        };
        let undone = shared.steps().undone.len();
        let refused = match run.way {
            Way::Undo => (!shared.steps().done.is_empty()).then_some(undone),
            Way::Redo => undone.checked_sub(1),
        };
        match (shared.refusal(), refused) {
            (Some(why), Some(refused)) => {
                self.refused = Some(said(why));
                self.cursor = refused;
                self.closing = false;
            }
            (None, _) if run.left > 1 => self.start(
                Run {
                    left: run.left - 1,
                    ..run
                },
                shared,
            ),
            _ => {
                self.cursor = next(shared);
                if self.closing {
                    context.push(Action::Close);
                }
            }
        }
        true
    }
}
