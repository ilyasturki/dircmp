use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::FolderScreen;
use super::rows::{self, Row};
use crate::format;
use crate::model::{Comparison, Direction, Kind, SortMode, Status};
use crate::settings::{FOLDER_HINTS, home};
use crate::side::Side;
use crate::ui::{Canvas, Shared, icons, widgets};
use crate::{text, theme};

const INDENT: usize = 2;
const MIN_NAME: usize = 8;
const PAIR_MARK: &str = " [m]";

impl FolderScreen {
    pub(super) fn draw_screen(&mut self, canvas: &mut Canvas) {
        let shared = canvas.shared;
        let bars = 1 + u16::from(shared.config.show_hints);
        let area = canvas.area;
        let panels = Rect {
            height: area.height.saturating_sub(bars),
            ..area
        };
        let line = |index: u16| {
            Rect {
                y: area.y + panels.height + index,
                height: 1,
                ..area
            }
            .intersection(area)
        };

        if let Some(error) = &shared.error {
            let message = format!("Error: {}", text::escape(error));
            canvas.buffer.set_stringn(
                area.x,
                area.y,
                message,
                usize::from(area.width),
                Style::new().fg(theme::ERROR_TEXT),
            );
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
            .resize(usize::from(panels.height.saturating_sub(2)).max(1));
        for (side, panel) in Side::ALL.into_iter().zip(widgets::halves(panels)) {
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
            for (y, (index, row)) in inner.rows().zip(self.rows.visible()) {
                let highlight = match (index == self.rows.cursor(), focused) {
                    (false, _) => Highlight::None,
                    (true, true) => Highlight::Cursor,
                    (true, false) => Highlight::Shadow,
                };
                self.draw_row(canvas.buffer, y, row, side, highlight, shared);
            }
        }

        self.draw_status(canvas.buffer, line(0), shared, comparison);
        if shared.config.show_hints {
            widgets::hints(canvas.buffer, line(1), &shared.keymap, FOLDER_HINTS);
        }
    }

    fn draw_row(
        &self,
        buffer: &mut Buffer,
        area: Rect,
        row: Row,
        side: Side,
        highlight: Highlight,
        shared: &Shared,
    ) {
        let Some(comparison) = &shared.comparison else {
            return;
        };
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
        let Some(entry) = comparison.entry(row.id, side) else {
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
        if !failed && !paired && comparison.status(row.id) == Status::Identical {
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
        let date = match kind {
            Kind::Unreadable => String::new(),
            _ => shared.dates.format(tree.modified_ms(entry)),
        };
        let size = format!("{:>7}", format::size(tree.size(entry)));
        let mark = if failed || broken { 2 } else { 0 };
        let marked = self.mark.is_some_and(|mark| mark.id == row.id);
        let pair_mark = if marked { PAIR_MARK.len() } else { 0 };
        let lead = text::width(icon) + 1;
        let room = MIN_NAME.min(text::width(&name)) + mark + pair_mark + 1;
        // Deep rows give up indentation before their name.
        let start = (row.depth * INDENT).min(columns.saturating_sub(lead + room)) + lead;
        let needed = start + room;
        let details = [format!("{size}  {date}"), size, String::new()]
            .into_iter()
            .find(|details| needed + text::width(details) <= columns)
            .unwrap_or_default();
        let details_width = text::width(&details);
        let name_end = columns
            .saturating_sub(details_width + mark + pair_mark + usize::from(details_width > 0));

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
        for range in rows::matches(&shown, &rows::fold(&self.query)) {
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
            let error = Style::new().fg(theme::ERROR_TEXT);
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
            let matches = format!("{count} match{}", if count == 1 { "" } else { "es" });
            let room = usize::from(area.width).saturating_sub(text::width(&matches) + 2);
            let mut spans = vec![Span::styled("/", Style::new().fg(theme::SEARCH_PREFIX))];
            spans.extend(input.spans(room));
            widgets::between(buffer, area, &Line::from(spans), &matches);
            return;
        }
        let key = |id| shared.keymap.help_key(id);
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
        let total = comparison.counts(Comparison::ROOT).total();
        let mut spans = vec![
            Span::styled(
                format!("[{} ({})] ", listing.filter.label(), key("filterMenu")),
                mode,
            ),
            Span::styled(
                format!(
                    "[{sort} {arrow} ({}/{})] ",
                    key("sortMenu"),
                    key("reverseSortDirection")
                ),
                mode,
            ),
            Span::styled(
                format!(
                    "[ignore ({}/{})] ",
                    key("toggleIgnore"),
                    key("ignorePatterns")
                ),
                if shared.ignore_on { mode } else { theme::dim() },
            ),
            Span::styled(
                format!("[{total} diff{}] ", if total == 1 { "" } else { "s" }),
                mode,
            ),
        ];
        if let Some(mark) = self.mark {
            let name = text::name(comparison.name(mark.id, mark.side));
            let slash = if mark.kind == Kind::Folder { "/" } else { "" };
            spans.push(Span::styled(
                format!("[pair: {name}{slash}] "),
                Style::new().fg(theme::ENTRY_PAIR_MARK),
            ));
        }
        if !self.query.is_empty() {
            let query = text::escape(&self.query);
            spans.push(Span::styled(format!("[filter: {query}] "), mode));
        }
        if let Some(row) = self.rows.row() {
            let details = self.details.line(row, comparison);
            let style = details.style;
            spans.extend(
                details
                    .spans
                    .into_iter()
                    .map(|span| Span::styled(span.content, style.patch(span.style))),
            );
        }
        widgets::between(
            buffer,
            area,
            &Line::from(spans),
            &text::message(
                &text::escape(shared.toast().unwrap_or_default()),
                usize::from(area.width),
            ),
        );
    }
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
