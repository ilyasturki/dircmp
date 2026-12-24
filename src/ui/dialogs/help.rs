use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::command::Command;
use crate::settings::{Keymap, Mode};
use crate::ui::input::TextInput;
use crate::ui::{Action, Canvas, Context, View, widgets};
use crate::{text, theme};

const WIDTH: u16 = 44;

#[derive(Default)]
pub struct Help {
    cursor: usize,
    first: usize,
    page: usize,
    offset: usize,
    pending_g: bool,
    query: String,
    search: Option<TextInput>,
}

struct Entry {
    mode: Mode,
    key: String,
    help: &'static str,
    command: Command,
}

fn entries(keymap: &Keymap) -> Vec<Entry> {
    Mode::ALL
        .into_iter()
        .flat_map(|mode| keymap.iter().filter(move |shortcut| shortcut.mode == mode))
        .filter(|shortcut| !shortcut.help_key.is_empty())
        .map(|shortcut| Entry {
            mode: shortcut.mode,
            key: text::escape(&shortcut.help_key).into_owned(),
            help: shortcut.help,
            command: shortcut.command,
        })
        .collect()
}

fn found(entries: &[Entry], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    (0..entries.len())
        .filter(|&index| {
            let entry = &entries[index];
            entry.key.to_lowercase().contains(&query) || entry.help.to_lowercase().contains(&query)
        })
        .collect()
}

impl View for Help {
    fn draw(&mut self, canvas: &mut Canvas) {
        let entries = entries(&canvas.shared.keymap);
        let found = found(&entries, &self.query);
        let modes: Vec<Mode> = found.iter().map(|&index| entries[index].mode).collect();
        let groups = sheet::group_count(&modes);
        let rows = usize::from(canvas.area.height);
        self.page = rows
            .saturating_sub(11 + groups * 2)
            .max(1)
            .min(entries.len());
        self.cursor = self.cursor.min(found.len().saturating_sub(1));

        let width = usize::from(WIDTH.min(canvas.area.width.saturating_sub(6)));
        let key_width = entries
            .iter()
            .map(|entry| text::width(&entry.key))
            .max()
            .unwrap_or(0);
        let room = width.saturating_sub(key_width + 2).max(1);
        let wrapped: Vec<Vec<String>> = found
            .iter()
            .map(|&index| text::wrap(entries[index].help, room, ""))
            .collect();
        let lines = |rows: &[Vec<String>]| rows.iter().map(Vec::len).sum::<usize>();
        self.first = self.first.min(self.cursor);
        while self.first < self.cursor && lines(&wrapped[self.first..=self.cursor]) > self.page {
            self.first += 1;
        }
        let mut used = 0;
        let fitting = wrapped[self.first..]
            .iter()
            .take_while(|entry| {
                used += entry.len();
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
                let count =
                    Span::styled(format!(" {}/{}", found.len(), entries.len()), theme::dim());
                match header.last_mut() {
                    Some(line) if line.width() + count.width() <= width => line.push_span(count),
                    _ => header.push(count.into()),
                }
                header
            }
            None if self.query.is_empty() => vec![Line::default()],
            None => vec![Line::styled(
                format!(
                    "/{} ({}/{})",
                    text::escape(&self.query),
                    found.len(),
                    entries.len()
                ),
                theme::dim(),
            )],
        };
        let (mut body, focus) = sheet::grouped(&modes, self.first, count, self.cursor, |row| {
            let entry = &entries[found[row]];
            let pad = " ".repeat(key_width - text::width(&entry.key));
            let key = Span::styled(
                format!("{pad}{} ", entry.key),
                Style::new().fg(theme::KEYBINDING_KEY),
            );
            let indent = Span::raw(" ".repeat(key_width + 1));
            let keys = std::iter::once(key).chain(std::iter::repeat(indent));
            wrapped[row]
                .iter()
                .zip(keys)
                .map(|(help, key)| {
                    let rest = " ".repeat(room.saturating_sub(text::width(help)));
                    let line = Line::from(vec![key, format!(" {help}{rest}").into()]);
                    if row == self.cursor {
                        line.style(ratatui::style::Modifier::REVERSED)
                    } else {
                        line
                    }
                })
                .collect()
        });
        if found.is_empty() {
            body.push(Line::styled("No matches", theme::dim()));
        }
        // The box keeps its height while the search narrows the list.
        let shown = lines(&wrapped[self.first..self.first + count]).max(1);
        body.extend(std::iter::repeat_n(
            Line::default(),
            self.page.saturating_sub(shown),
        ));
        Sheet {
            title: "Keybindings".to_owned(),
            width: Some(WIDTH),
            header,
            body,
            footer: Vec::new(),
            focus,
            cursor: None,
        }
        .draw(canvas, &mut self.offset);
    }

    fn paste(&mut self, text: &str, _context: &mut Context) {
        if let Some(input) = &mut self.search
            && input.paste(text)
        {
            input.text().clone_into(&mut self.query);
            (self.cursor, self.first) = (0, 0);
        }
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        if let Some(input) = &mut self.search {
            match key.code {
                KeyCode::Enter => self.search = None,
                KeyCode::Esc => {
                    self.search = None;
                    self.query.clear();
                    (self.cursor, self.first) = (0, 0);
                }
                _ => {
                    if input.key(key) {
                        input.text().clone_into(&mut self.query);
                        (self.cursor, self.first) = (0, 0);
                    }
                }
            }
            return;
        }
        let entries = entries(&context.shared.keymap);
        let found = found(&entries, &self.query);
        if let Some(motion) = sheet::motion(key, &mut self.pending_g) {
            self.cursor = sheet::moved(self.cursor, found.len(), motion, self.page);
            return;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('?' | 'q') => context.push(Action::Close),
            KeyCode::Char('/') => self.search = Some(TextInput::new(&self.query)),
            KeyCode::Enter => {
                if let Some(&index) = found.get(self.cursor) {
                    context.push(Action::Close);
                    context.push(Action::Command(entries[index].command));
                }
            }
            _ => {}
        }
    }
}
