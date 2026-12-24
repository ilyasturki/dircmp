use std::ffi::OsStr;
use std::path::Path;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::Span;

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
        let room = usize::from(widgets::dialog_room(canvas.area).width).max(1);
        let mut body = Vec::new();
        let mut focus = 0..0;
        for (index, choice) in self.choices.iter().enumerate() {
            let mut spans = sheet::item(&choice.label, index == self.cursor);
            let pattern = text::escape(&choice.pattern);
            spans.push(Span::styled(format!("  {pattern}"), theme::dim()));
            if exists(canvas.shared, &choice.pattern) {
                spans.push(Span::styled(" (exists)", theme::dim()));
            }
            let start = body.len();
            body.extend(widgets::wrap(&spans, room, "    "));
            if index == self.cursor {
                focus = start..body.len();
            }
        }
        let hints = ["j/k: navigate", "<enter>: select", "esc: close"];
        Sheet {
            title: self.title.clone(),
            width: None,
            header: Vec::new(),
            body,
            footer: sheet::hints(&hints, usize::from(canvas.area.width.saturating_sub(6))),
            focus,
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
