use std::path::PathBuf;
use std::sync::Arc;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::engine::{Stop, Task};
use crate::model::{CompareOptions, Comparison, Counts, Filter, Kind, NodeId, Status, Tree};
use crate::settings::held_ctrl;
use crate::side::{Side, Sides};
use crate::ui::{Action, Canvas, Context, Job, Shared, View, widgets};
use crate::{format, text, theme};

const COLUMNS: usize = 46;
const MARK: usize = 2;
const COUNT: usize = 7;
const GAP: usize = 2;
const LEAST_NAME: usize = 8;
// Past this, counting on the screen thread would cost the key press its frame.
const INLINE_ENTRIES: usize = 10_000;
const SHOWN_ERRORS: usize = 3;
const IGNORED_LINES: usize = 2;
// How it was compared leaves before fewer folders than this are listed.
const LEAST_PLACES: usize = 5;

struct Place {
    node: NodeId,
    name: String,
    counts: Counts,
}

struct Report {
    files: Sides<u32>,
    same: u32,
    counts: Counts,
    sizes: Sides<u64>,
    // The first ones only, each with its path.
    errors: Vec<(PathBuf, String)>,
    unread: usize,
    places: Vec<Place>,
}

pub struct ComparisonDialog {
    query: String,
    options: CompareOptions,
    counting: Option<Job<Result<Report, Stop>>>,
    report: Option<Report>,
    // The place to choose once counted again.
    chosen: Option<NodeId>,
    cursor: usize,
    offset: usize,
    page: usize,
    pending_g: bool,
}

impl ComparisonDialog {
    /// `query` is the search that narrows the panels.
    pub fn new(comparison: &Arc<Comparison>, query: &str, shared: &Shared) -> Self {
        let mut dialog = Self {
            query: query.to_owned(),
            options: comparison.options(),
            counting: None,
            report: None,
            chosen: None,
            cursor: 0,
            offset: 0,
            page: 1,
            pending_g: false,
        };
        dialog.count(comparison, shared);
        dialog
    }

    fn count(&mut self, comparison: &Arc<Comparison>, shared: &Shared) {
        self.options = comparison.options();
        if comparison.len() <= INLINE_ENTRIES {
            self.counting = None;
            self.show(Report::new(comparison, &Task::default()).ok());
            return;
        }
        let comparison = comparison.clone();
        self.report = None;
        self.counting = Some(
            shared
                .jobs
                .start(move |task| Report::new(&comparison, task)),
        );
    }

    fn show(&mut self, report: Option<Report>) {
        self.report = report;
        let chosen = self.chosen.take();
        let places = self.places();
        let last = places.len().saturating_sub(1);
        self.cursor = places
            .iter()
            .position(|place| Some(place.node) == chosen)
            .unwrap_or(self.cursor.min(last));
    }

    fn places(&self) -> &[Place] {
        self.report.as_ref().map_or(&[], |report| &report.places)
    }

    fn narrowed(&self, shared: &Shared, columns: usize) -> Vec<Line<'static>> {
        let mut by = Vec::new();
        if shared.filter != Filter::All {
            by.push(shared.filter.label().to_owned());
        }
        if !self.query.is_empty() {
            by.push(format!("/{}", text::escape(&self.query)));
        }
        if by.is_empty() {
            return Vec::new();
        }
        let by = text::ellipsize(&by.join(" "), columns / 2).into_owned();
        let said = format!("Filter in force: {by}. All files counted.");
        text::wrap(&said, columns, "")
            .into_iter()
            .map(|line| Line::styled(line, Style::new().fg(theme::WARNING)))
            .collect()
    }

    fn method(&self, shared: &Shared, columns: usize) -> Vec<Line<'static>> {
        let how = match (self.options.contents, self.options.dates) {
            (true, false) => "Every byte compared, dates ignored",
            (true, true) => "Every byte and dates compared",
            (false, false) => "Only sizes compared, dates ignored",
            (false, true) => "Only sizes and dates compared",
        };
        let patterns: Vec<&str> = shared.ignored().into_iter().flatten().collect();
        let ignored = match patterns.is_empty() {
            true => "Nothing ignored".to_owned(),
            false => format!("Ignored: {}", text::escape(&patterns.join(", "))),
        };
        let mut ignored = text::wrap(&ignored, columns, "");
        if ignored.len() > IGNORED_LINES {
            ignored.truncate(IGNORED_LINES);
            if let Some(last) = ignored.last_mut() {
                *last = text::ellipsize(&format!("{last} …"), columns).into_owned();
            }
        }
        std::iter::once(Line::default())
            .chain(
                text::wrap(how, columns, "")
                    .into_iter()
                    .chain(ignored)
                    .map(|line| Line::styled(line, theme::dim())),
            )
            .collect()
    }
}

impl Report {
    fn new(comparison: &Comparison, task: &Task) -> Result<Self, Stop> {
        let mut files = Sides::from_fn(|_| 0);
        let mut same = 0;
        let mut errors = Vec::new();
        let mut unread = 0;
        let mut pending = vec![Comparison::ROOT];
        while let Some(id) = pending.pop() {
            task.check()?;
            let failed = Side::ALL
                .into_iter()
                .find_map(|side| Some((side, comparison.error(id, side)?)));
            if let Some((side, error)) = failed {
                unread += 1;
                if errors.len() < SHOWN_ERRORS {
                    errors.push((comparison.relative_path(id, side), error.to_owned()));
                }
            }
            for side in Side::ALL {
                let is_file = comparison
                    .entry(id, side)
                    .is_some_and(|entry| comparison.tree(side).kind(entry) != Kind::Folder);
                files[side] += u32::from(is_file);
            }
            let is_same = comparison.status(id) == Status::Identical
                && !comparison.is_only_third(id)
                && comparison.kind(id) != Kind::Folder;
            same += u32::from(is_same);
            pending.extend(comparison.children(id).iter().rev());
        }
        Ok(Self {
            files,
            same,
            counts: *comparison.counts(Comparison::ROOT),
            sizes: Sides::from_fn(|side| comparison.tree(side).size(Tree::ROOT)),
            errors,
            unread,
            places: places(comparison),
        })
    }

    fn head(&self, shared: &Shared, columns: usize, named: usize) -> Vec<Line<'static>> {
        let mut files = Side::ALL.map(|side| match self.files[side] {
            1 => "1 file".to_owned(),
            files => format!("{files} files"),
        });
        let sizes = Side::ALL.map(|side| format!(" · {}", format::size(self.sizes[side])));
        let width: usize = files
            .iter()
            .chain(&sizes)
            .map(|said| text::width(said))
            .sum();
        if width + GAP <= columns {
            for (files, size) in files.iter_mut().zip(sizes) {
                files.push_str(&size);
            }
        }
        let mut lines = vec![
            names(shared, columns),
            apart(files, columns, theme::dim()),
            Line::default(),
            self.bar(columns),
        ];
        if self.counts.total() == 0 {
            let said = match self.same {
                0 => "Identical: no files on either side".to_owned(),
                1 => "Identical: the only file is the same".to_owned(),
                same => format!("Identical: all {same} files are the same"),
            };
            lines.push(said.into());
        } else {
            lines.extend(self.legend(columns));
        }
        if self.unread > 0 {
            let red = Style::new().fg(theme::ERROR_TEXT);
            let said = format!("{} could not be read: counted as different", self.unread);
            lines.push(Line::default());
            lines.extend(
                text::wrap(&said, columns, "")
                    .into_iter()
                    .map(|line| Line::styled(line, red)),
            );
            lines.extend(self.errors.iter().take(named).map(|(path, error)| {
                let error = text::escape(error);
                let error = text::ellipsize(&error, columns / 2);
                let room = columns.saturating_sub(text::width(&error) + 2);
                let path = text::keep_end(&text::name(path.as_os_str()), room);
                Line::styled(format!("{path}: {error}"), red)
            }));
            let named = named.min(self.errors.len());
            if named > 0 && self.unread > named {
                let more = self.unread - named;
                lines.push(Line::styled(format!("and {more} more"), red));
            }
        }
        lines
    }

    fn parts(&self) -> [(u32, &'static str, Color); 4] {
        let Counts { modified, only } = &self.counts;
        [
            (only[Side::Left], "only left", theme::ENTRY_ONLY),
            (*modified, "differ", theme::ENTRY_MODIFIED),
            (self.same, "same", theme::DIM_TEXT),
            (only[Side::Right], "only right", theme::ENTRY_ONLY),
        ]
    }

    fn bar(&self, columns: usize) -> Line<'static> {
        let parts = self.parts();
        let widths = shares(parts.map(|(count, ..)| count), columns);
        if widths == [0; 4] {
            return Line::styled("█".repeat(columns), Style::new().fg(theme::DIM_TEXT));
        }
        parts
            .iter()
            .zip(widths)
            .map(|((_, _, color), width)| Span::styled("█".repeat(width), Style::new().fg(*color)))
            .collect()
    }

    fn legend(&self, columns: usize) -> Vec<Line<'static>> {
        let mut lines = vec![Line::default()];
        let mut used = 0;
        for (count, label, color) in self.parts() {
            let said = format!("{count} {label}");
            let width = text::width(&said);
            if used > 0 && used + GAP + width > columns {
                lines.push(Line::default());
                used = 0;
            }
            if let Some(line) = lines.last_mut() {
                if used > 0 {
                    line.push_span(" ".repeat(GAP));
                    used += GAP;
                }
                line.push_span(Span::styled(said, Style::new().fg(color)));
            }
            used += width;
        }
        lines
    }

    // How wide each count of a place is: none is shown when its name needs the room.
    fn column(&self, columns: usize) -> usize {
        let Counts { modified, only } = &self.counts;
        let most = only[Side::Left].max(only[Side::Right]).max(*modified);
        let column = COUNT.max(most.to_string().len() + 1);
        match columns >= MARK + LEAST_NAME + 3 * column {
            true => column,
            false => 0,
        }
    }
}

impl Place {
    fn line(&self, is_chosen: bool, columns: usize, column: usize) -> Line<'static> {
        let room = columns.saturating_sub(MARK + 3 * column);
        let name = text::ellipsize(&self.name, room.saturating_sub(1)).into_owned() + "/";
        let mut spans = sheet::item(&text::pad(&name, room), is_chosen);
        if column == 0 {
            return Line::from(spans);
        }
        let Counts { modified, only } = &self.counts;
        for (count, color) in [
            (only[Side::Left], theme::ENTRY_ONLY),
            (*modified, theme::ENTRY_MODIFIED),
            (only[Side::Right], theme::ENTRY_ONLY),
        ] {
            let shown = match count {
                0 => String::new(),
                _ => count.to_string(),
            };
            spans.push(Span::styled(
                format!("{shown:>column$}"),
                Style::new().fg(color),
            ));
        }
        Line::from(spans)
    }
}

// The folders at the top that hold differences, the most touched first; `./` stands for the
// files beside them.
fn places(comparison: &Comparison) -> Vec<Place> {
    let mut places = Vec::new();
    let mut beside: Option<Place> = None;
    for &id in comparison.children(Comparison::ROOT) {
        let counts = *comparison.counts(id);
        if counts.total() == 0 {
            continue;
        }
        if comparison.is_folder(id) {
            places.push(Place {
                node: id,
                name: text::name(comparison.name(id, Side::Left)),
                counts,
            });
            continue;
        }
        let beside = beside.get_or_insert_with(|| Place {
            node: id,
            name: ".".to_owned(),
            counts: Counts::default(),
        });
        beside.counts.add(&counts);
    }
    places.extend(beside);
    places.sort_by_key(|place| std::cmp::Reverse(place.counts.total()));
    places
}

fn names(shared: &Shared, columns: usize) -> Line<'static> {
    let [left, right] = Side::ALL.map(|side| shared.title(side));
    let bold = Style::new().add_modifier(Modifier::BOLD);
    if text::width(&left) + GAP + text::width(&right) <= columns {
        return apart([left, right], columns, bold);
    }
    let half = columns.saturating_sub(GAP) / 2;
    apart(text::keep_apart([&left, &right], half), columns, bold)
}

fn apart([left, right]: [String; 2], columns: usize, style: Style) -> Line<'static> {
    let gap = columns.saturating_sub(text::width(&left) + text::width(&right));
    Line::styled(format!("{left}{}{right}", " ".repeat(gap.max(1))), style)
}

// How many of `columns` each count takes: at least one, unless there is none of it.
fn shares(counts: [u32; 4], columns: usize) -> [usize; 4] {
    let total: u64 = counts.iter().copied().map(u64::from).sum();
    if total == 0 {
        return [0; 4];
    }
    let mut shares = counts.map(|count| {
        let share = u64::from(count) * columns as u64 / total;
        usize::try_from(share).map_or(columns, |share| share.max(usize::from(count > 0)))
    });
    if let Some(largest) = (0..4).max_by_key(|&index| shares[index]) {
        let others = shares.iter().sum::<usize>() - shares[largest];
        shares[largest] = columns.saturating_sub(others);
    }
    shares
}

impl View for ComparisonDialog {
    fn draw(&mut self, canvas: &mut Canvas) {
        let shared = canvas.shared;
        let screen = widgets::dialog_room(canvas.area);
        let columns = COLUMNS.min(screen.width.into());
        let mut hints = match self.places() {
            [] => sheet::hints(&["esc: close"], columns),
            _ => sheet::hints(&["j/k: move", "<enter>: go there", "esc: close"], columns),
        };
        let method = self.method(shared, columns);
        let (mut body, mut focus) = (Vec::new(), 0..1);
        let mut footer = Vec::new();
        if let Some(report) = &self.report {
            let count = report.places.len();
            let narrowed = self.narrowed(shared, columns);
            // The unreadable names give way before the list loses the line that says it goes on.
            let least = match count {
                0 => 0,
                _ => narrowed.len() + 2 + count.min(sheet::LEAST_SCROLLED),
            };
            let fits = usize::from(screen.height).saturating_sub(hints.len() + least);
            let mut named = SHOWN_ERRORS;
            body = report.head(shared, columns, named);
            while named > 0 && body.len() > fits {
                named -= 1;
                body = report.head(shared, columns, named);
            }
            body.extend(narrowed);
            if count == 0 {
                footer = method;
            } else {
                let column = report.column(columns);
                let bold = Style::new().add_modifier(Modifier::BOLD);
                body.push(Line::default());
                let mut heads = vec![Span::styled(
                    text::pad("Where", columns.saturating_sub(3 * column)),
                    bold,
                )];
                if column > 0 {
                    heads.extend(
                        ["left", "differ", "right"]
                            .map(|head| Span::styled(format!("{head:>column$}"), theme::dim())),
                    );
                }
                body.push(Line::from(heads));
                if usize::from(screen.height) < hints.len() + count.min(sheet::LEAST_SCROLLED) {
                    hints.remove(0);
                }
                let height = usize::from(screen.height).saturating_sub(hints.len());
                let room = height.saturating_sub(body.len());
                let room = match room.checked_sub(method.len()) {
                    Some(left) if left >= count.min(LEAST_PLACES) => {
                        footer = method;
                        left
                    }
                    _ => room.max(sheet::LEAST_SCROLLED),
                };
                self.page = room.saturating_sub(2).max(1);
                let chosen = self.cursor..self.cursor + 1;
                let shown = sheet::window(count, &chosen, room, &mut self.offset);
                let first = body.len();
                for index in shown.clone() {
                    let beyond = if index == shown.start && index > 0 {
                        Some(('↑', index + 1))
                    } else if index + 1 == shown.end && shown.end < count {
                        Some(('↓', count - index))
                    } else {
                        None
                    };
                    body.push(match beyond {
                        Some((arrow, others)) => {
                            Line::styled(format!("  {arrow} {others} more"), theme::dim())
                        }
                        None => report.places[index].line(index == self.cursor, columns, column),
                    });
                }
                let at = first + self.cursor - shown.start;
                focus = match shown.len() <= height {
                    true => first..first + shown.len(),
                    false => at..at + 1,
                };
            }
        } else {
            body.push(names(shared, columns));
            body.push(Line::default());
            body.push(Line::styled("Counting…", Style::new().fg(theme::LOADING)));
        }
        footer.extend(hints);
        Sheet {
            title: "Comparison".to_owned(),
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
        if held_ctrl(key).is_none() {
            return context.push(Action::Close);
        }
        if let Some(motion) = sheet::motion(key, &mut self.pending_g) {
            self.cursor = sheet::moved(self.cursor, self.places().len(), motion, self.page);
            return;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => context.push(Action::Close),
            KeyCode::Enter => {
                if let Some(place) = self.places().get(self.cursor) {
                    context.push(Action::Close);
                    context.push(Action::GoTo(place.node));
                }
            }
            _ => {}
        }
    }

    fn poll(&mut self, _context: &mut Context) -> bool {
        let Some(report) = self.counting.as_ref().and_then(Job::poll) else {
            return false;
        };
        self.counting = None;
        self.show(report.ok());
        true
    }

    fn comparison_changed(&mut self, moved: &dyn Fn(NodeId) -> Option<NodeId>, shared: &Shared) {
        let chosen = self.places().get(self.cursor).map(|place| place.node);
        self.chosen = chosen.or(self.chosen).and_then(moved);
        if let Some(comparison) = &shared.comparison {
            self.count(comparison, shared);
        }
    }
}
