use std::ffi::OsStr;
use std::ops::Range;
use std::path::Path;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::ui::{Action, Canvas, Context, Shared, View, widgets};
use crate::{text, theme};

#[derive(Clone, Copy)]
enum Scope {
    Pair,
    Global,
}

struct Choice {
    label: String,
    pattern: String,
    scope: Scope,
}

pub struct QuickIgnore {
    title: String,
    choices: Vec<Choice>,
    cursor: usize,
    offset: usize,
    pending_g: bool,
}

impl QuickIgnore {
    /// `path` is relative to the roots.
    pub fn new(path: &Path) -> Self {
        let name = path.file_name().unwrap_or(path.as_os_str());
        let anchored = format!("/{}", path.iter().map(escape).collect::<Vec<_>>().join("/"));
        let nested = path.components().count() > 1;
        let mut choices = Vec::new();
        for (scope, label) in [(Scope::Pair, "This comparison"), (Scope::Global, "Global")] {
            let mut add = |suffix: &str, pattern: String| {
                choices.push(Choice {
                    label: format!("{label}{suffix}"),
                    pattern,
                    scope,
                });
            };
            if nested {
                add(" (path)", anchored.clone());
                add(" (name)", escape(name));
            } else {
                add("", anchored.clone());
            }
        }
        Self {
            title: format!("Ignore: {}", text::name(name)),
            choices,
            cursor: 0,
            offset: 0,
            pending_g: false,
        }
    }

    /// Every choice with its whole pattern, and the lines of the selected one.
    fn lines(&self, columns: usize, shared: &Shared) -> (Vec<Line<'static>>, Range<usize>) {
        let mut lines = Vec::new();
        let mut focus = 0..0;
        for (index, choice) in self.choices.iter().enumerate() {
            let mut spans = sheet::item(&choice.label, index == self.cursor);
            let pattern = text::escape(&choice.pattern);
            let exists = existing(shared, &choice.pattern);
            spans.push(Span::styled(format!("  {pattern}{exists}"), theme::dim()));
            let start = lines.len();
            lines.extend(widgets::wrap(&spans, columns, "    "));
            if index == self.cursor {
                focus = start..lines.len();
            }
        }
        (lines, focus)
    }

    /// One line for each choice, its pattern cut in the middle.
    fn short_lines(&self, columns: usize, shared: &Shared) -> Vec<Line<'static>> {
        let choices = self.choices.iter().enumerate();
        choices
            .map(|(index, choice)| {
                let mut line = Line::from(sheet::item(&choice.label, index == self.cursor));
                let exists = existing(shared, &choice.pattern);
                let room = columns.saturating_sub(line.width() + 2 + exists.len());
                let pattern = text::keep_ends(&text::escape(&choice.pattern), room);
                line.push_span(Span::styled(format!("  {pattern}{exists}"), theme::dim()));
                line
            })
            .collect()
    }

    fn add(&self, index: usize, context: &mut Context) {
        let Some(choice) = self.choices.get(index) else {
            return;
        };
        context.push(Action::Close);
        let shared = &mut *context.shared;
        if exists(shared, &choice.pattern) {
            return;
        }
        let saved = match choice.scope {
            Scope::Pair => shared.pair_file().append(&choice.pattern),
            Scope::Global => {
                let mut patterns = shared.ignore.clone();
                patterns.global.push(choice.pattern.clone());
                patterns.save_global(&shared.paths)
            }
        };
        match saved {
            Ok(()) => shared.rescan(),
            Err(error) => shared.show_toast(format!("Failed to save the pattern: {error}")),
        }
    }
}

fn exists(shared: &Shared, pattern: &str) -> bool {
    shared.ignore.iter().any(|known| known == pattern)
}

fn existing(shared: &Shared, pattern: &str) -> &'static str {
    if exists(shared, pattern) {
        " (exists)"
    } else {
        ""
    }
}

// A name stands for itself: what gitignore reads as syntax is escaped.
fn escape(name: &OsStr) -> String {
    let mut escaped = String::new();
    let name = name.to_string_lossy();
    for (index, char) in name.char_indices() {
        let leading = index == 0 && matches!(char, '#' | '!');
        let trailing = char == ' ' && name[index..].trim_start_matches(' ').is_empty();
        if leading || trailing || matches!(char, '*' | '?' | '[' | ']' | '\\') {
            escaped.push('\\');
        }
        // A line break would end the pattern: any one character stands for it.
        escaped.push(if matches!(char, '\n' | '\r') {
            '?'
        } else {
            char
        });
    }
    escaped
}

impl View for QuickIgnore {
    fn draw(&mut self, canvas: &mut Canvas) {
        let room = widgets::dialog_room(canvas.area);
        let rows = usize::from(room.height);
        let columns = usize::from(room.width).max(1);
        let hints = ["j/k: navigate", "<enter>: select", "esc: close"];
        let mut footer = sheet::hints(&hints, columns);
        let mut title = self.title.clone();
        let (mut body, mut focus) = self.lines(columns, canvas.shared);
        let titles = text::wrap(&title, columns, "").len();
        // The choice itself comes before the whole name, then before the keys.
        if titles - 1 + body.len() + footer.len() > rows {
            title = text::keep_ends(&title, columns);
            body = self.short_lines(columns, canvas.shared);
            focus = self.cursor..self.cursor + 1;
            if body.len() + footer.len() > rows {
                footer.clear();
            }
        }
        Sheet {
            title,
            width: None,
            header: Vec::new(),
            body,
            footer,
            focus,
            cursor: None,
        }
        .draw(canvas, &mut self.offset);
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        if let Some(motion) = sheet::motion(key, &mut self.pending_g) {
            let count = self.choices.len();
            self.cursor = sheet::moved(self.cursor, count, motion, count);
            return;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | 'i') => context.push(Action::Close),
            KeyCode::Enter => self.add(self.cursor, context),
            KeyCode::Char(digit @ '1'..='9') => {
                self.add(digit as usize - '1' as usize, context);
            }
            _ => {}
        }
    }
}
