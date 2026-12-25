use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::FolderScreen;
use super::rows::{self, Row};
use crate::format;
use crate::model::{Comparison, Direction, Kind, Root, SortMode, Status};
use crate::settings::{FOLDER_HINTS, home};
use crate::side::Side;
use crate::ui::{Canvas, Shared, icons, widgets};
use crate::{text, theme};

const INDENT: usize = 2;
const MIN_NAME: usize = 8;
const ICON: usize = 2;
const NAMES_BESIDE_DATE: usize = 20;
const NAMES_BESIDE_SIZE: usize = 12;
const SIZE: usize = 7;
const PAIR_MARK: &str = " [m]";
// What the counts and sizes of a focused file take.
const ROW_DETAILS: usize = 24;
const LEAST_BADGE: usize = 8;
const LEAST_ACTIVITY: usize = 16;

impl FolderScreen {
    pub(super) fn draw_screen(&mut self, canvas: &mut Canvas) {
        let shared = canvas.shared;
        let bars = 1 + u16::from(shared.config.show_hints);
        let area = canvas.area;
        let panels = Rect {
            height: area.height.saturating_sub(bars),
            ..area
        };
        // A line the screen has no room for is empty and inside it: nothing draws outside.
        let line = |index: u16| {
            let line = Rect {
                y: area.y + panels.height + index,
                height: 1,
                ..area
            };
            if line.y < area.bottom() {
                line
            } else {
                Rect {
                    height: 0,
                    width: 0,
                    ..area
                }
            }
        };

        let third = shared.third();
        let (halves, margin) = widgets::panels(panels, third.is_some());
        self.columns = usize::from(halves[0].width.saturating_sub(2));

        if let Some(error) = &shared.error {
            let message = format!("Error: {}", text::escape(error));
            let lines = text::wrap(&message, usize::from(area.width), "");
            // The reason is at the end: it stays when the screen cannot hold it all.
            let skipped = lines.len().saturating_sub(usize::from(area.height));
            for (row, line) in area.rows().zip(&lines[skipped..]) {
                let style = Style::new().fg(theme::ERROR_TEXT);
                canvas
                    .buffer
                    .set_stringn(row.x, row.y, line, row.width.into(), style);
            }
            return;
        }
        let Some(comparison) = shared.comparison.as_ref().filter(|_| !shared.is_scanning()) else {
            let loading = Style::new().fg(theme::LOADING);
            let message = "Scanning directories...";
            widgets::centered(canvas.buffer, panels, message, loading);
            canvas.buffer.set_line(
                area.x,
                line(0).y,
                &Line::styled(message, loading),
                area.width,
            );
            return;
        };

        self.sync(shared);
        self.rows
            .resize(usize::from(panels.height.saturating_sub(3)).max(1));
        let query = rows::fold(&self.query);
        for (side, panel) in Side::ALL.into_iter().zip(halves) {
            let focused = canvas.on_top && shared.focus == side && self.search.is_none();
            let inner = widgets::panel(
                canvas.buffer,
                panel,
                &title(shared, side),
                theme::border(focused),
            );
            if inner.is_empty() {
                continue;
            }
            if self.rows.is_empty() {
                canvas.buffer.set_stringn(
                    inner.x,
                    inner.y,
                    "(empty)",
                    inner.width.into(),
                    theme::dim(),
                );
            }
            let shown = Panel {
                side,
                details: Details::fitting(usize::from(inner.width), shared),
                query: &query,
            };
            for (y, (index, row)) in inner.rows().zip(self.rows.visible()) {
                let highlight = match (index == self.rows.cursor(), focused) {
                    (false, _) => Highlight::None,
                    (true, true) => Highlight::Cursor,
                    (true, false) => Highlight::Shadow,
                };
                self.draw_row(canvas.buffer, y, row, shown, highlight, shared);
            }
        }

        if let Some((root, area)) = third.zip(margin) {
            self.draw_margin(canvas.buffer, area, root, shared, comparison);
        }

        self.draw_status(canvas.buffer, line(0), shared, comparison);
        if shared.config.show_hints {
            widgets::hints(
                canvas.buffer,
                line(1),
                &shared.keymap,
                FOLDER_HINTS,
                third.is_some(),
            );
        }
    }

    fn draw_margin(
        &self,
        buffer: &mut Buffer,
        area: Rect,
        root: &Root,
        shared: &Shared,
        comparison: &Comparison,
    ) {
        let title = shared.short_name(root);
        let inner = widgets::panel(buffer, area, &title, theme::BORDER_UNFOCUSED);
        if comparison.margin().is_none() {
            return widgets::margin_note(buffer, inner, "Scanning…", shared.third_error());
        }
        for (y, (index, row)) in inner.rows().zip(self.rows.visible()) {
            if index == self.rows.cursor() {
                buffer.set_style(y, Style::new().bg(theme::DIM_SELECTED_BACKGROUND));
            }
            widgets::standing(buffer, y, comparison.standing(row.id));
        }
    }

    // In both panels, as neither has it: its name alone, between parentheses.
    fn draw_only_third(
        &self,
        buffer: &mut Buffer,
        area: Rect,
        row: Row,
        query: &[char],
        comparison: &Comparison,
    ) {
        let kind = comparison.kind(row.id);
        let mut name = text::name(comparison.name(row.id, Side::Left));
        match kind {
            Kind::Folder => name.push('/'),
            Kind::Symlink => name.push('@'),
            _ => {}
        }
        let mut style = theme::dim();
        if kind == Kind::Folder {
            style = style.add_modifier(Modifier::BOLD);
        }
        let columns = usize::from(area.width);
        let least = MIN_NAME.min(text::width(&name)) + 2;
        let start = (row.depth * INDENT + 1).min(columns.saturating_sub(least));
        let shown = text::ellipsize(&name, columns.saturating_sub(start + 2));
        let x = |column: usize| area.x + column as u16;
        buffer.set_stringn(
            x(start),
            area.y,
            format!("({shown})"),
            columns.saturating_sub(start),
            style,
        );
        let found = style
            .bg(theme::SEARCH_MATCH_BACKGROUND)
            .fg(theme::SEARCH_MATCH_TEXT);
        for range in rows::matches(&shown, query) {
            let column = start + 1 + text::width(&shown[..range.start]);
            let room = columns.saturating_sub(column);
            buffer.set_stringn(x(column.min(columns)), area.y, &shown[range], room, found);
        }
    }

    fn draw_row(
        &self,
        buffer: &mut Buffer,
        area: Rect,
        row: Row,
        panel: Panel,
        highlight: Highlight,
        shared: &Shared,
    ) {
        let Some(comparison) = &shared.comparison else {
            return;
        };
        let Panel {
            side,
            details,
            query,
        } = panel;
        let selected = highlight == Highlight::Cursor;
        match highlight {
            Highlight::None => {}
            Highlight::Cursor => {
                buffer.set_style(area, Style::new().add_modifier(Modifier::REVERSED));
            }
            Highlight::Shadow => {
                buffer.set_style(area, Style::new().bg(theme::DIM_SELECTED_BACKGROUND));
            }
        }
        if comparison.is_only_third(row.id) {
            return self.draw_only_third(buffer, area, row, query, comparison);
        }
        let Some(entry) = comparison.entry(row.id, side) else {
            // The bar on the side that misses the entry is red.
            if selected {
                buffer.set_style(area, Style::new().fg(theme::ERROR_TEXT));
            }
            return;
        };
        let tree = comparison.tree(side);
        let kind = tree.kind(entry);
        let failed = comparison.error(row.id, side).is_some();
        let broken = tree.link(entry).is_some_and(|link| link.broken);
        let paired = comparison.is_paired(row.id);

        let color = if failed {
            None
        } else if paired {
            Some(theme::ENTRY_PAIRED)
        } else {
            theme::status(comparison.status(row.id))
        };
        let mut style = Style::new();
        if kind == Kind::Folder {
            style = style.add_modifier(Modifier::BOLD);
        }
        let identical = !failed && !paired && comparison.status(row.id) == Status::Identical;
        if identical {
            style = style.add_modifier(Modifier::DIM);
        }
        let colored = color.map_or(style, |color| style.fg(color));
        let name_style = if selected {
            buffer.set_style(area, colored);
            colored
        } else if kind == Kind::Folder {
            style
        } else {
            colored
        };

        let nerd_font = shared.config.nerd_font;
        let mut name = text::name(tree.name(entry));
        let icon = icons::entry(&name, kind, self.rows.is_expanded(row.id), nerd_font);
        match kind {
            Kind::Folder => name.push('/'),
            Kind::Symlink => name.push('@'),
            _ => {}
        }

        let columns = usize::from(area.width);
        let size = format!("{:>SIZE$}", format::size(tree.size(entry)));
        let mark = if failed || broken { 2 } else { 0 };
        let marked = self.mark.is_some_and(|mark| mark.id == row.id);
        let pair_mark = if marked { PAIR_MARK.len() } else { 0 };
        let lead = text::width(icon) + 1;
        let details = match details {
            Details::Date(width) => {
                let date = match kind {
                    Kind::Unreadable => String::new(),
                    _ => shared.dates.format(tree.modified_ms(entry)),
                };
                format!("{size}  {date:>width$}")
            }
            Details::Size => size,
            Details::None => String::new(),
        };
        let details_width = text::width(&details);
        let name_end = columns
            .saturating_sub(details_width + mark + pair_mark + usize::from(details_width > 0));
        // Deep rows give up indentation before their name.
        let least = lead + MIN_NAME.min(text::width(&name));
        let start = (row.depth * INDENT).min(name_end.saturating_sub(least)) + lead;

        let mut put = |column: usize, content: &str, limit: usize, style: Style| {
            if column < limit {
                let x = area.x + column as u16;
                buffer.set_stringn(x, area.y, content, limit - column, style);
            }
        };
        put(start - text::width(icon) - 1, icon, name_end, colored);
        let shown = text::ellipsize(&name, name_end.saturating_sub(start));
        put(start, &shown, name_end, name_style);
        let found = name_style
            .bg(theme::SEARCH_MATCH_BACKGROUND)
            .fg(theme::SEARCH_MATCH_TEXT);
        for range in rows::matches(&shown, query) {
            let column = start + text::width(&shown[..range.start]);
            put(column, &shown[range], name_end, found);
        }
        if marked {
            let magenta = name_style
                .fg(theme::ENTRY_PAIR_MARK)
                .remove_modifier(Modifier::BOLD | Modifier::DIM);
            let after_name = start + text::width(&shown);
            put(after_name, " ", columns, name_style);
            put(after_name + 1, PAIR_MARK.trim_start(), columns, magenta);
        }
        if mark > 0 {
            let after_name = (start + text::width(&name) + pair_mark).min(name_end) + 1;
            let mut error = Style::new().fg(theme::ERROR_TEXT);
            if identical {
                error = error.add_modifier(Modifier::DIM);
            }
            put(after_name, icons::error(nerd_font), columns, error);
        }
        put(columns - details_width, &details, columns, name_style);
    }

    fn draw_status(
        &self,
        buffer: &mut Buffer,
        area: Rect,
        shared: &Shared,
        comparison: &Comparison,
    ) {
        if area.is_empty() {
            return;
        }
        if let Some(input) = &self.search {
            let count = self.rows.len();
            let columns = usize::from(area.width);
            let mut right = format!("{count} match{}", if count == 1 { "" } else { "es" });
            if let Some(activity) = shared.activity() {
                // Half of the bar stays for what is typed.
                let most = columns / 2;
                let beside = most.saturating_sub(text::width(&right) + 1);
                right = if beside >= text::width(activity).min(LEAST_ACTIVITY) {
                    format!("{} {right}", text::ellipsize(activity, beside))
                } else {
                    text::ellipsize(activity, most).into_owned()
                };
            }
            let room = columns.saturating_sub(text::width(&right) + 2);
            let mut spans = vec![Span::styled("/", Style::new().fg(theme::SEARCH_PREFIX))];
            spans.extend(input.spans(room));
            widgets::between(buffer, area, &Line::from(spans), &right);
            return;
        }
        let columns = usize::from(area.width);
        let mut spans = self.badges(shared, comparison, columns);
        let used: usize = spans.iter().map(Span::width).sum();
        let message = shared
            .toast_beyond_scan()
            .or(shared.activity())
            .or(shared.toast());
        let message = text::escape(message.unwrap_or_default());
        let right = text::message(&message, columns);
        let taken = match text::width(&right) {
            0 => used,
            width => used + width + 1,
        };
        if let Some(row) = self.rows.row() {
            let room = columns.saturating_sub(taken);
            let third = shared
                .third()
                .map(|root| shared.short_name(root))
                .unwrap_or_default();
            let details = self.details.line(row, comparison, &third, room);
            let style = details.style;
            spans.extend(
                details
                    .spans
                    .into_iter()
                    .map(|span| Span::styled(span.content, style.patch(span.style))),
            );
        }
        widgets::between(buffer, area, &Line::from(spans), &right);
    }

    // Short of room for the counts of the focused row, the keys go, then the ends of long names.
    fn badges(
        &self,
        shared: &Shared,
        comparison: &Comparison,
        columns: usize,
    ) -> Vec<Span<'static>> {
        let mode = Style::new().fg(theme::STATUS_BAR_MODE);
        let listing = self.rows.listing();
        let sort = match listing.sort.mode {
            SortMode::Name => "name",
            SortMode::Size => "size",
            SortMode::Date => "date",
            SortMode::Status => "status",
        };
        let arrow = match listing.sort.direction {
            Direction::Ascending => "↑",
            Direction::Descending => "↓",
        };
        let total = comparison.differences(Comparison::ROOT);
        let plural = if total == 1 { "" } else { "s" };
        let mut pair = self.mark.map(|mark| {
            let name = text::name(comparison.name(mark.id, mark.side));
            let slash = if mark.kind == Kind::Folder { "/" } else { "" };
            name + slash
        });
        let query = text::escape(text::cut(&self.query, columns)).into_owned();
        let mut query = (!query.is_empty()).then_some(query);

        let ignore_style = if shared.ignore_on { mode } else { theme::dim() };
        let build = |keys: bool, pair: &Option<String>, query: &Option<String>| {
            let key = |ids: &[&str]| {
                let labels: Vec<&str> = ids.iter().map(|id| shared.keymap.help_key(id)).collect();
                if keys {
                    format!(" ({})", labels.join("/"))
                } else {
                    String::new()
                }
            };
            let filter = listing.filter.label();
            let mut badges = vec![
                (format!("{filter}{}", key(&["filterMenu"])), mode),
                (
                    format!(
                        "{sort} {arrow}{}",
                        key(&["sortMenu", "reverseSortDirection"])
                    ),
                    mode,
                ),
                (
                    format!("ignore{}", key(&["toggleIgnore", "ignorePatterns"])),
                    ignore_style,
                ),
                (format!("{total} diff{plural}"), mode),
            ];
            let pair_style = Style::new().fg(theme::ENTRY_PAIR_MARK);
            badges.extend(
                pair.iter()
                    .map(|name| (format!("pair: {name}"), pair_style)),
            );
            badges.extend(query.iter().map(|query| (format!("filter: {query}"), mode)));
            badges
                .into_iter()
                .map(|(label, style)| Span::styled(format!("[{label}] "), style))
                .collect::<Vec<_>>()
        };
        let lacking = |spans: &[Span]| {
            let used: usize = spans.iter().map(Span::width).sum();
            (used + ROW_DETAILS).saturating_sub(columns)
        };
        let whole = build(true, &pair, &query);
        if lacking(&whole) == 0 {
            return whole;
        }
        let mut missing = lacking(&build(false, &pair, &query));
        for name in [&mut query, &mut pair].into_iter().flatten() {
            let before = text::width(name);
            let room = before.saturating_sub(missing).max(LEAST_BADGE);
            *name = text::ellipsize(name, room).into_owned();
            missing = missing.saturating_sub(before - text::width(name));
        }
        build(false, &pair, &query)
    }
}

#[derive(Clone, Copy)]
struct Panel<'a> {
    side: Side,
    details: Details,
    query: &'a [char],
}

#[derive(Clone, Copy)]
enum Details {
    Date(usize),
    Size,
    None,
}

impl Details {
    // The panel's width alone decides: a name coming into view moves nothing.
    fn fitting(columns: usize, shared: &Shared) -> Self {
        let names = columns.saturating_sub(ICON + SIZE + 1);
        if shared.config.show_dates && dates_fit(columns, shared) {
            Self::Date(date_width(shared))
        } else if names >= NAMES_BESIDE_SIZE {
            Self::Size
        } else {
            Self::None
        }
    }
}

// Every date pattern pads its numbers: all dates are as wide.
fn date_width(shared: &Shared) -> usize {
    text::width(&shared.dates.format(0))
}

/// Whether a panel `columns` wide has room for the date column.
pub(super) fn dates_fit(columns: usize, shared: &Shared) -> bool {
    columns.saturating_sub(ICON + SIZE + 1) >= NAMES_BESIDE_DATE + 2 + date_width(shared)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Highlight {
    None,
    Cursor,
    Shadow,
}

fn title(shared: &Shared, side: Side) -> String {
    let root = shared.root(side);
    let shown = match (&root.label, root.path.strip_prefix(home())) {
        (Some(label), _) => label.clone(),
        (None, Ok(inside)) if inside.as_os_str().is_empty() => "~".to_owned(),
        (None, Ok(inside)) => format!("~/{}", inside.display()),
        (None, Err(_)) => root.path.display().to_string(),
    };
    text::escape(&shown).into_owned()
}
