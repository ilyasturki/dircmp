use std::cell::Cell;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::settings::{Binding, Keymap, Mode, Overrides, validate};
use crate::ui::input::TextInput;
use crate::ui::{Action, Canvas, Context, View};
use crate::{text, theme};

struct Entry {
    id: &'static str,
    mode: Mode,
    help: &'static str,
    default: Binding,
}

pub struct Keybindings {
    entries: Vec<Entry>,
    overrides: Overrides,
    cursor: usize,
    first: usize,
    page: usize,
    offset: usize,
    pending_g: bool,
    edit: Option<TextInput>,
    error: Option<String>,
}

impl Keybindings {
    pub fn new(overrides: Overrides) -> Self {
        let defaults = Keymap::new(&Overrides::default());
        let entries = Mode::ALL
            .into_iter()
            .flat_map(|mode| {
                defaults
                    .iter()
                    .filter(move |shortcut| shortcut.mode == mode)
            })
            .map(|shortcut| Entry {
                id: shortcut.id,
                mode: shortcut.mode,
                help: shortcut.help,
                default: shortcut.binding.clone(),
            })
            .collect();
        Self {
            entries,
            overrides,
            cursor: 0,
            first: 0,
            page: 1,
            offset: 0,
            pending_g: false,
            edit: None,
            error: None,
        }
    }

    fn keys(&self, entry: &Entry) -> String {
        self.overrides
            .get(entry.id)
            .unwrap_or(&entry.default)
            .text()
    }

    fn save(&mut self, context: &mut Context) {
        let shared = &mut *context.shared;
        if let Err(error) = self.overrides.save(&shared.paths) {
            shared.show_toast(format!("Failed to save keybindings: {error}"));
        }
        shared.keymap = Keymap::new(&self.overrides);
    }

    fn submit(&mut self, context: &mut Context) {
        let (Some(input), Some(entry)) = (&self.edit, self.entries.get(self.cursor)) else {
            return;
        };
        let typed = input.text().trim();
        if typed.is_empty() {
            self.edit = None;
            return;
        }
        let parts: Vec<String> = typed
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect();
        let binding = if parts.len() > 1 {
            Binding::Many(parts)
        } else {
            Binding::One(typed.to_owned())
        };
        if let Err(error) = validate(&binding) {
            self.error = Some(error);
            return;
        }
        // Keys the action already has may overlap others by default: only new ones are refused.
        let held = listed(self.overrides.get(entry.id).unwrap_or(&entry.default));
        let added: Vec<String> = listed(&binding)
            .into_iter()
            .filter(|key| !held.contains(key))
            .collect();
        let taken = added.iter().find_map(|key| {
            context
                .shared
                .keymap
                .conflict(entry.id, entry.mode, &Binding::One(key.clone()))
                .map(|other| format!("\"{key}\" is taken: {}", other.help))
        });
        if taken.is_some() {
            self.error = taken;
            return;
        }
        self.overrides.set(entry.id, binding);
        self.edit = None;
        self.save(context);
    }
}

fn listed(binding: &Binding) -> Vec<String> {
    match binding {
        Binding::Removed => Vec::new(),
        Binding::One(key) => vec![key.clone()],
        Binding::Many(keys) => keys.clone(),
    }
}

impl View for Keybindings {
    fn draw(&mut self, canvas: &mut Canvas) {
        let modes: Vec<Mode> = self.entries.iter().map(|entry| entry.mode).collect();
        let rows = usize::from(canvas.area.height);
        let room = rows
            .saturating_sub(12 + sheet::group_count(&modes) * 2)
            .max(1);
        let scrolls = self.entries.len() > room;
        self.page = if scrolls { (room - 1).max(1) } else { room };
        self.first = self
            .first
            .min(self.cursor)
            .max((self.cursor + 1).saturating_sub(self.page));

        let keys: Vec<String> = self
            .entries
            .iter()
            .map(|entry| text::escape(&self.keys(entry)).into_owned())
            .collect();
        let help_width = self.entries.iter().map(|e| e.help.len()).max().unwrap_or(0);
        let key_width = keys.iter().map(|key| text::width(key)).max().unwrap_or(0);
        let wanted = (3 + help_width + key_width + 6).max(55);
        let box_width = wanted.min(usize::from(canvas.area.width.saturating_sub(4)));
        let width = box_width.saturating_sub(6);
        let arrow = |arrow: &str| {
            let pad = width.div_ceil(2).saturating_sub(1);
            Line::styled(format!("{}{arrow}", " ".repeat(pad)), theme::dim())
        };

        let typed_at = Cell::new(None);
        let (mut body, mut focus) =
            sheet::grouped(&modes, self.first, self.page, self.cursor, |index| {
                let entry = &self.entries[index];
                if let Some(input) = self.edit.as_ref().filter(|_| index == self.cursor) {
                    let label = Span::styled(
                        format!("{}: ", entry.help),
                        Style::new().add_modifier(Modifier::BOLD),
                    );
                    let (lines, cursor) = input.lines(label, width.max(1));
                    typed_at.set(Some(cursor));
                    return lines;
                }
                let marker = if self.overrides.get(entry.id).is_some() {
                    "*"
                } else {
                    " "
                };
                let key = &keys[index];
                let used = 1 + entry.help.len() + text::width(key) + 1;
                let gap = " ".repeat(width.saturating_sub(used).max(1));
                let line = Line::from(vec![
                    format!("{marker}{}{gap}", entry.help).into(),
                    Span::styled(key.clone(), Style::new().fg(theme::KEYBINDING_KEY)),
                    " ".into(),
                ]);
                vec![if index == self.cursor {
                    line.style(Modifier::REVERSED)
                } else {
                    line
                }]
            });
        if let Some(error) = &self.error {
            let at = focus.end;
            let lines = text::wrap(&text::escape(error), width.max(1), "");
            focus.end += lines.len();
            body.splice(
                at..at,
                lines
                    .into_iter()
                    .map(|line| Line::styled(line, Style::new().fg(theme::ERROR_TEXT))),
            );
        }
        if scrolls && self.first > 0 {
            body.insert(0, arrow("▲"));
            focus = focus.start + 1..focus.end + 1;
        }
        if scrolls && self.first + self.page < self.entries.len() {
            body.push(arrow("▼"));
        }

        let cursor = typed_at.get().filter(|_| self.error.is_none());
        let cursor = cursor.map(|line| focus.start + line);
        let mut footer = Vec::new();
        let hints: &[&str] = if self.edit.is_some() {
            let format = "Format: key, ctrl+key, sequence (gg), or comma-separated (k, up)";
            footer.push(Line::default());
            footer.extend(
                text::wrap(format, width.max(1), "")
                    .into_iter()
                    .map(|line| Line::styled(line, theme::dim())),
            );
            &["<enter>: save", "esc: cancel"]
        } else {
            &["<enter>: edit", "d: reset", "esc: close"]
        };
        footer.extend(sheet::hints(hints, width.max(1)));
        Sheet {
            title: "Edit Keybindings".to_owned(),
            width: Some(u16::try_from(width).unwrap_or(u16::MAX)),
            header: Vec::new(),
            body,
            footer,
            focus,
            cursor,
        }
        .draw(canvas, &mut self.offset);
    }

    fn paste(&mut self, text: &str, _context: &mut Context) {
        if let Some(input) = &mut self.edit
            && input.paste(text)
        {
            self.error = None;
        }
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        if let Some(input) = &mut self.edit {
            match key.code {
                KeyCode::Esc => (self.edit, self.error) = (None, None),
                KeyCode::Enter => self.submit(context),
                _ => {
                    input.key(key);
                    self.error = None;
                }
            }
            return;
        }
        if let Some(motion) = sheet::motion(key, &mut self.pending_g) {
            self.cursor = sheet::moved(self.cursor, self.entries.len(), motion, self.page);
            return;
        }
        let Some(entry) = self.entries.get(self.cursor) else {
            return;
        };
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => context.push(Action::Close),
            KeyCode::Enter => self.edit = Some(TextInput::new(self.keys(entry))),
            KeyCode::Char('d')
                if key.modifiers.is_empty() && self.overrides.get(entry.id).is_some() =>
            {
                self.overrides.reset(entry.id);
                self.save(context);
            }
            _ => {}
        }
    }
}
