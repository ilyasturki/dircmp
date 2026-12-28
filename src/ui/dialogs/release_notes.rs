use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::settings::CHANGELOG;
use crate::ui::input::TextInput;
use crate::ui::{Action, Canvas, Context, View, widgets};
use crate::{text, theme};

#[derive(Default)]
pub(super) struct ReleaseNotes {
    lines: Vec<(String, Style)>,
    width: usize,
    height: usize,
    scroll: usize,
    offset: usize,
    pending_g: bool,
    query: String,
    search: Option<TextInput>,
}

impl ReleaseNotes {
    /// The lines that hold the query, each under the headers it belongs to.
    fn found(&self) -> Vec<(String, Style)> {
        if self.query.is_empty() {
            return self.lines.clone();
        }
        let query = self.query.to_lowercase();
        let mut headers: [Option<&(String, Style)>; 2] = [None, None];
        let mut found = Vec::new();
        for line in &self.lines {
            let level = header_level(line.1);
            if let Some(level) = level {
                headers[level..].fill(None);
                headers[level] = Some(line);
            }
            if line.0.to_lowercase().contains(&query) {
                let above = level.unwrap_or(headers.len());
                found.extend(
                    headers[..above]
                        .iter_mut()
                        .filter_map(Option::take)
                        .cloned(),
                );
                if let Some(level) = level {
                    headers[level] = None;
                }
                found.push(line.clone());
            }
        }
        found
    }
}

fn header_level(style: Style) -> Option<usize> {
    match style.fg {
        Some(theme::VERSION_HEADER) => Some(0),
        Some(theme::WARNING) => Some(1),
        _ => None,
    }
}

impl View for ReleaseNotes {
    fn draw(&mut self, canvas: &mut Canvas) {
        let screen = canvas.area;
        let width = screen.width.saturating_sub(8).min(80).saturating_sub(6);
        let height = screen.height.saturating_sub(12).max(1);
        if self.width != usize::from(width) {
            self.width = usize::from(width);
            self.lines = lines(self.width.max(1));
        }
        self.height = usize::from(height);
        let found = self.found();
        self.scroll = self.scroll.min(found.len().saturating_sub(self.height));

        let count = format!("{}/{}", found.len(), self.lines.len());
        let header = match &self.search {
            Some(input) => {
                let slash = Span::styled("/", Style::new().fg(theme::SEARCH_PREFIX));
                let most = usize::from(widgets::dialog_room(screen).height / 2);
                let mut header = input.lines_within(slash, self.width.max(1), most.max(1));
                let count = Span::styled(format!(" {count}"), theme::dim());
                match header.last_mut() {
                    Some(line) if text::line_width(line) + count.width() <= self.width => {
                        line.push_span(count);
                    }
                    _ => header.push(count.into()),
                }
                header
            }
            None if self.query.is_empty() => vec![Line::styled(
                format!("{} lines | /: search | q: close", self.lines.len()),
                theme::dim(),
            )],
            None => vec![Line::styled(
                format!("/{} ({count})", text::escape(&self.query)),
                theme::dim(),
            )],
        };
        let mut body: Vec<Line> = found
            .iter()
            .skip(self.scroll)
            .take(self.height)
            .map(|(line, style)| Line::styled(line.clone(), *style))
            .collect();
        if found.is_empty() {
            body.push(Line::styled("No matches", theme::dim()));
        }
        body.resize(self.height, Line::default());
        Sheet {
            title: "Release Notes".to_owned(),
            width: Some(width),
            header,
            body,
            footer: Vec::new(),
            focus: 0..1,
            cursor: None,
        }
        .draw(canvas, &mut self.offset);
    }

    fn paste(&mut self, text: &str, _context: &mut Context) {
        if let Some(input) = &mut self.search
            && input.paste(text)
        {
            input.text().clone_into(&mut self.query);
            self.scroll = 0;
        }
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        if let Some(input) = &mut self.search {
            match key.code {
                KeyCode::Enter => self.search = None,
                KeyCode::Esc => {
                    self.search = None;
                    self.query.clear();
                    self.scroll = 0;
                }
                _ => {
                    if input.key(key) {
                        input.text().clone_into(&mut self.query);
                        self.scroll = 0;
                    }
                }
            }
            return;
        }
        if let Some(motion) = sheet::motion(key, &mut self.pending_g) {
            // Scrolls the text itself: the box holds exactly one page of it.
            let last = self.found().len().saturating_sub(self.height);
            self.scroll = sheet::moved(self.scroll, last + 1, motion, self.height);
            return;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => context.push(Action::Close),
            KeyCode::Char('/') => self.search = Some(TextInput::new(&self.query)),
            _ => {}
        }
    }
}

fn lines(width: usize) -> Vec<(String, Style)> {
    let version = Style::new()
        .fg(theme::VERSION_HEADER)
        .add_modifier(Modifier::BOLD);
    let section = Style::new().fg(theme::WARNING);
    CHANGELOG
        .trim_end()
        .lines()
        .filter(|line| !line.starts_with("# "))
        .flat_map(|line| {
            let (line, style, indent) = if let Some(title) = line.strip_prefix("## ") {
                (title, version, "")
            } else if let Some(title) = line.strip_prefix("### ") {
                (title, section, "")
            } else {
                let indent = if line.starts_with("- ") { "  " } else { "" };
                (line, Style::new(), indent)
            };
            text::wrap(line, width, indent)
                .into_iter()
                .map(move |line| (line, style))
        })
        .collect()
}
