use std::cell::Cell;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::command::Command;
use crate::settings::{Binding, Keymap, Mode, Overrides, held_ctrl, validate};
use crate::ui::input::TextInput;
use crate::ui::{Action, Canvas, Context, View, widgets};
use crate::{text, theme};

const WIDTH: u16 = 44;
const FORMAT: &str = "key, ctrl+key, gg, or several: k, up";

struct Entry {
    id: &'static str,
    mode: Mode,
    help: &'static str,
    command: Command,
}

pub struct Keybindings {
    /// Opened as the help, where Enter runs the action instead of changing its keys.
    runs: bool,
    entries: Vec<Entry>,
    overrides: Overrides,
    /// The entries the search left, kept through an edit so that no line moves.
    found: Vec<usize>,
    cursor: usize,
    first: usize,
    page: usize,
    offset: usize,
    pending_g: bool,
    query: String,
    search: Option<TextInput>,
    edit: Option<TextInput>,
    error: Option<String>,
}

fn shown_keys(keymap: &Keymap, id: &str) -> String {
    text::escape(keymap.help_key(id)).into_owned()
}

/// A long list of keys breaks between two keys, not inside one.
fn wrap_keys(keys: &str, columns: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for key in keys.split_inclusive('/') {
        let line = lines.last_mut().filter(|line| !line.is_empty());
        match line {
            Some(line) if text::width(line) + text::width(key) <= columns => line.push_str(key),
            _ => {
                lines.retain(|line| !line.is_empty());
                lines.extend(text::wrap(key, columns, ""));
            }
        }
    }
    lines
}

impl Keybindings {
    pub fn new(overrides: Overrides, runs: bool) -> Self {
        // The defaults name every action, those whose keys were removed too.
        let defaults = Keymap::new(&Overrides::default());
        let entries: Vec<Entry> = Mode::ALL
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
                command: shortcut.command,
            })
            .collect();
        Self {
            runs,
            found: (0..entries.len()).collect(),
            entries,
            overrides,
            cursor: 0,
            first: 0,
            page: 1,
            offset: 0,
            pending_g: false,
            query: String::new(),
            search: None,
            edit: None,
            error: None,
        }
    }

    fn chosen(&self) -> Option<&Entry> {
        self.entries.get(*self.found.get(self.cursor)?)
    }

    fn filter(&mut self, query: String, keymap: &Keymap) {
        let wanted = query.to_lowercase();
        self.found = (0..self.entries.len())
            .filter(|&index| {
                let entry = &self.entries[index];
                shown_keys(keymap, entry.id)
                    .to_lowercase()
                    .contains(&wanted)
                    || entry.help.to_lowercase().contains(&wanted)
            })
            .collect();
        self.query = query;
        (self.cursor, self.first) = (0, 0);
    }

    fn edit_chosen(&mut self, keymap: &Keymap) {
        if let Some(entry) = self.chosen() {
            let keys = self.bound(entry.id, keymap);
            self.edit = Some(TextInput::new(keys.map(Binding::text).unwrap_or_default()));
        }
    }

    fn save(&mut self, id: &str, context: &mut Context) {
        let shared = &mut *context.shared;
        match self.overrides.save(&shared.paths, &[id]) {
            // With what another window or an editor changed meanwhile.
            Ok(()) => self.overrides = Overrides::load(&shared.paths),
            Err(error) => shared.show_toast(format!("Failed to save keybindings: {error}")),
        }
        shared.set_keys(self.overrides.clone());
    }

    fn submit(&mut self, context: &mut Context) {
        let (Some(input), Some(entry)) = (&self.edit, self.chosen()) else {
            return;
        };
        let (id, mode) = (entry.id, entry.mode);
        let typed = input.text().trim();
        // Saved as shown, a key that gave way in one view only would be dropped from the other.
        let shown = self.bound(id, &context.shared.keymap).map(Binding::text);
        if typed.is_empty() || shown.as_deref() == Some(typed) {
            self.edit = None;
            return;
        }
        let parts: Vec<String> = typed
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect();
        let binding = match <[String; 1]>::try_from(parts) {
            Ok([key]) => Binding::One(key),
            // The key "," itself has no part.
            Err(parts) if parts.is_empty() => Binding::One(typed.to_owned()),
            Err(parts) => Binding::Many(parts),
        };
        if let Err(error) = validate(&binding) {
            self.error = Some(error);
            return;
        }
        // Keys the action already has may overlap others by default: only new ones are refused.
        let held = self
            .bound(id, &context.shared.keymap)
            .map(listed)
            .unwrap_or_default();
        let taken = listed(&binding)
            .into_iter()
            .filter(|key| !held.contains(key))
            .find_map(|key| {
                context
                    .shared
                    .keymap
                    .conflict(id, mode, &Binding::One(key.clone()))
                    .map(|other| format!("\"{key}\" is taken: {}", other.help))
            });
        if taken.is_some() {
            self.error = taken;
            return;
        }
        self.overrides.set(id, binding);
        self.edit = None;
        self.save(id, context);
    }

    fn bound<'a>(&'a self, id: &str, keymap: &'a Keymap) -> Option<&'a Binding> {
        self.overrides
            .get(id)
            .or_else(|| keymap.get(id).map(|shortcut| &shortcut.binding))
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
        let modes: Vec<Mode> = self
            .found
            .iter()
            .map(|&index| self.entries[index].mode)
            .collect();
        let width = usize::from(WIDTH.min(canvas.area.width.saturating_sub(6)));

        let listing: &[&str] = if self.search.is_some() {
            &["<enter>: done", "esc: clear"]
        } else {
            match self.runs {
                true => &["<enter>: run", "e: edit", "d: reset", "q: close"],
                false => &["<enter>: edit", "d: reset", "q: close"],
            }
        };
        let mut footer = sheet::hints(listing, width.max(1));
        let rows = usize::from(canvas.area.height);
        // Sized for the list's own hints, so that editing never scrolls the chosen line away.
        self.page = rows
            .saturating_sub(9 + footer.len() + sheet::group_count(&modes) * 2)
            .max(1)
            .min(self.entries.len());
        let listed_footer = footer.len();
        if self.edit.is_some() {
            footer = sheet::hints(&["<enter>: save", "esc: cancel"], width.max(1));
        }
        self.cursor = self.cursor.min(self.found.len().saturating_sub(1));

        let keys: Vec<String> = self
            .entries
            .iter()
            .map(|entry| shown_keys(&canvas.shared.keymap, entry.id))
            .collect();
        let key_width = keys
            .iter()
            .map(|key| text::width(key))
            .max()
            .unwrap_or(0)
            .min((width / 2).max(1));
        let room = width.saturating_sub(key_width + 2).max(1);
        let wrapped: Vec<(Vec<String>, Vec<String>)> = self
            .found
            .iter()
            .map(|&index| {
                (
                    wrap_keys(&keys[index], key_width.max(1)),
                    text::wrap(self.entries[index].help, room, ""),
                )
            })
            .collect();
        let height = |(key, help): &(Vec<String>, Vec<String>)| key.len().max(help.len());
        let lines = |rows: &[(Vec<String>, Vec<String>)]| rows.iter().map(height).sum::<usize>();
        self.first = self.first.min(self.cursor);
        while self.first < self.cursor && lines(&wrapped[self.first..=self.cursor]) > self.page {
            self.first += 1;
        }
        let mut used = 0;
        let fitting = wrapped[self.first..]
            .iter()
            .take_while(|row| {
                used += height(row);
                used <= self.page
            })
            .count();
        let count = fitting
            .max(self.cursor + 1 - self.first)
            .min(wrapped.len() - self.first);

        let header = match &self.search {
            Some(input) => {
                let slash = Span::styled("/", Style::new().fg(theme::SEARCH_PREFIX));
                let most = usize::from(widgets::dialog_room(canvas.area).height / 2);
                let mut header = input.lines_within(slash, width.max(1), most.max(1));
                let count = Span::styled(
                    format!(" {}/{}", self.found.len(), self.entries.len()),
                    theme::dim(),
                );
                match header.last_mut() {
                    Some(line) if text::line_width(line) + count.width() <= width => {
                        line.push_span(count)
                    }
                    _ => header.push(count.into()),
                }
                header
            }
            None if self.query.is_empty() => vec![Line::default()],
            None => vec![Line::styled(
                format!(
                    "/{} ({}/{})",
                    text::escape(&self.query),
                    self.found.len(),
                    self.entries.len()
                ),
                theme::dim(),
            )],
        };

        let mut header = header;
        let listed_header = header.len();
        let edited_at = Cell::new(None);
        let error_style = Style::new().fg(theme::ERROR_TEXT);
        let (mut body, mut focus) = sheet::grouped(&modes, self.first, count, self.cursor, |row| {
            let entry = &self.entries[self.found[row]];
            let marker = if self.overrides.get(entry.id).is_some() {
                "*"
            } else {
                " "
            };
            if let Some(input) = self.edit.as_ref().filter(|_| row == self.cursor) {
                let under = " ".repeat(key_width + 2);
                let before = format!("{}{marker}", " ".repeat(key_width + 1));
                let mut lines: Vec<Line> = wrapped[row]
                    .1
                    .iter()
                    .enumerate()
                    .map(|(at, help)| {
                        let before = if at == 0 { &before } else { &under };
                        let bold = Style::new().add_modifier(Modifier::BOLD);
                        Line::from(vec![
                            before.clone().into(),
                            Span::styled(help.clone(), bold),
                        ])
                    })
                    .collect();
                let (field, cursor) = input.lines("".into(), room);
                let typed = lines.len() + cursor;
                lines.extend(field.into_iter().map(|mut line| {
                    line.spans.insert(0, under.clone().into());
                    line
                }));
                edited_at.set(Some((typed, lines.len())));
                let (note, style) = match &self.error {
                    Some(error) => (text::escape(error), error_style),
                    None => (FORMAT.into(), theme::dim()),
                };
                lines.extend(
                    text::wrap(&note, room, "")
                        .into_iter()
                        .map(|note| Line::styled(format!("{under}{note}"), style)),
                );
                return lines;
            }
            let (key, help) = &wrapped[row];
            (0..height(&wrapped[row]))
                .map(|at| {
                    let key = key.get(at).map_or("", String::as_str);
                    let pad = " ".repeat(key_width.saturating_sub(text::width(key)));
                    let help = help.get(at).map_or("", String::as_str);
                    let rest = " ".repeat(room.saturating_sub(text::width(help)));
                    let marker = if at == 0 { marker } else { " " };
                    let line = Line::from(vec![
                        Span::styled(
                            format!("{pad}{key} "),
                            Style::new().fg(theme::KEYBINDING_KEY),
                        ),
                        format!("{marker}{help}{rest}").into(),
                    ]);
                    if row == self.cursor {
                        line.style(Modifier::REVERSED)
                    } else {
                        line
                    }
                })
                .collect()
        });
        if let Some(error) = self.error.as_ref().filter(|_| self.edit.is_none()) {
            let at = focus.end;
            let message = text::wrap(&text::escape(error), width.max(1), "");
            focus.end += message.len();
            body.splice(
                at..at,
                message
                    .into_iter()
                    .map(|line| Line::styled(line, error_style)),
            );
        }
        if self.found.is_empty() {
            body.push(Line::styled("No matches", theme::dim()));
        }
        // The box keeps its size: while the search narrows the list, and from the list to an edit.
        let shown = &wrapped[self.first..self.first + count];
        let groups = sheet::group_count(&modes[self.first..self.first + count]);
        let listed = (groups * 2).saturating_sub(1) + self.page.max(lines(shown));
        let boxed = listed_header + listed + listed_footer;
        // Lines of the chosen action the screen has no room for, above the one typed in.
        let mut above = 0;
        if let Some((typed, note)) = edited_at.get() {
            let seen = usize::from(widgets::dialog_room(canvas.area).height);
            let over = |header: &[Line], footer: &[Line], most: usize| {
                header.len() + focus.len() + footer.len() > most
            };
            // The blank lines give way to keep the box's size, the hints only to the screen.
            if over(&header, &footer, seen.min(boxed)) {
                footer.remove(0);
            }
            if over(&header, &footer, seen.min(boxed)) {
                header.clear();
            }
            if over(&header, &footer, seen) {
                footer.clear();
            }
            let rows = seen.saturating_sub(header.len() + footer.len());
            // Then what follows the line typed in, but never why a key was refused.
            let until = focus.start
                + match self.error {
                    Some(_) => note,
                    None => focus.len(),
                };
            let after = focus.start + typed + 1;
            let cut = focus.len().saturating_sub(rows).min(until - after);
            body.drain(until - cut..until);
            focus.end -= cut;
            above = focus.len().saturating_sub(rows).min(typed);
        }
        let target = boxed.saturating_sub(header.len() + footer.len());
        // What no longer fits leaves from above the chosen action.
        let gone = match above {
            0 => focus.end.saturating_sub(target).min(focus.start),
            _ => focus.start + above,
        };
        body.drain(..gone);
        body.resize(target.max(focus.end - gone), Line::default());
        let focus = focus.start.saturating_sub(gone)..focus.end - gone;
        Sheet {
            title: "Keybindings".to_owned(),
            width: Some(WIDTH),
            header,
            body,
            footer,
            focus,
            cursor: None,
        }
        .draw(canvas, &mut self.offset);
    }

    fn paste(&mut self, text: &str, context: &mut Context) {
        if let Some(input) = &mut self.edit {
            if input.paste(text) {
                self.error = None;
            }
        } else if let Some(input) = &mut self.search
            && input.paste(text)
        {
            let query = input.text().to_owned();
            self.filter(query, &context.shared.keymap);
        }
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        if let Some(input) = &mut self.edit {
            match key.code {
                KeyCode::Enter if held_ctrl(key).is_some() => self.submit(context),
                KeyCode::Esc | KeyCode::Enter => (self.edit, self.error) = (None, None),
                _ => {
                    input.key(key);
                    self.error = None;
                }
            }
            return;
        }
        if let Some(input) = &mut self.search {
            match key.code {
                KeyCode::Enter if held_ctrl(key).is_some() => self.search = None,
                KeyCode::Esc | KeyCode::Enter => {
                    self.search = None;
                    self.filter(String::new(), &context.shared.keymap);
                }
                _ => {
                    if input.key(key) {
                        let query = input.text().to_owned();
                        self.filter(query, &context.shared.keymap);
                    }
                }
            }
            return;
        }
        self.error = None;
        if held_ctrl(key).is_none() {
            return context.push(Action::Close);
        }
        if let Some(motion) = sheet::motion(key, &mut self.pending_g) {
            self.cursor = sheet::moved(self.cursor, self.found.len(), motion, self.page);
            return;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('?' | 'q') => context.push(Action::Close),
            KeyCode::Char('/') => self.search = Some(TextInput::new(&self.query)),
            KeyCode::Enter if self.runs => {
                if let Some(entry) = self.chosen() {
                    // An action whose keys were removed is not in the keymap.
                    if context.shared.keymap.get(entry.id).is_none() {
                        self.error = Some("Disabled: e gives it a key".to_owned());
                        return;
                    }
                    context.push(Action::Close);
                    context.push(Action::Command(entry.command));
                }
            }
            KeyCode::Enter => self.edit_chosen(&context.shared.keymap),
            KeyCode::Char('e') if key.modifiers.is_empty() => {
                self.edit_chosen(&context.shared.keymap);
            }
            KeyCode::Char('d') if key.modifiers.is_empty() => {
                if let Some(id) = self.chosen().map(|entry| entry.id)
                    && self.overrides.get(id).is_some()
                {
                    self.overrides.reset(id);
                    self.save(id, context);
                }
            }
            _ => {}
        }
    }
}
