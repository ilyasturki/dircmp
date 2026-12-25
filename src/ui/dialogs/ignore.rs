use std::io;
use std::ops::Range;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::ui::input::TextInput;
use crate::ui::{Action, Canvas, Context, Shared, View, widgets};
use crate::{text, theme};

const WIDTH: u16 = 34;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    Pair,
    Global,
}

struct Edit {
    input: TextInput,
    adding: bool,
    error: Option<String>,
}

#[derive(Default)]
pub struct IgnoreDialog {
    section: Section,
    index: usize,
    edit: Option<Edit>,
    offset: usize,
}

fn patterns(shared: &Shared, section: Section) -> &[String] {
    match section {
        Section::Pair => &shared.ignore.pair,
        Section::Global => &shared.ignore.global,
    }
}

/// Writes `section` as `change` leaves it, then compares again.
pub(super) fn save(shared: &mut Shared, section: Section, change: impl FnOnce(&mut Vec<String>)) {
    let mut ignore = shared.ignore.clone();
    change(match section {
        Section::Pair => &mut ignore.pair,
        Section::Global => &mut ignore.global,
    });
    let saved = match section {
        Section::Pair => ignore.save_pair(shared.pair_file()),
        Section::Global => ignore.save_global(&shared.paths),
    };
    report(shared, saved);
}

pub(super) fn report(shared: &mut Shared, saved: io::Result<()>) {
    match saved {
        Ok(()) => shared.rescan(),
        Err(error) => shared.show_toast(format!("Failed to save the pattern: {error}")),
    }
}

impl IgnoreDialog {
    fn step(&mut self, down: bool, shared: &Shared) {
        let count = |section| patterns(shared, section).len().max(1);
        match (down, self.section) {
            (true, section) if self.index + 1 < count(section) => self.index += 1,
            (true, Section::Pair) => (self.section, self.index) = (Section::Global, 0),
            (false, _) if self.index > 0 => self.index -= 1,
            (false, Section::Global) => {
                (self.section, self.index) = (Section::Pair, count(Section::Pair) - 1);
            }
            _ => {}
        }
    }

    fn start(&mut self, adding: bool, shared: &Shared) {
        let text = if adding {
            ""
        } else {
            patterns(shared, self.section)
                .get(self.index)
                .map_or("", String::as_str)
        };
        self.edit = Some(Edit {
            input: TextInput::new(text),
            adding,
            error: None,
        });
    }

    fn delete(&mut self, shared: &mut Shared) {
        if self.index >= patterns(shared, self.section).len() {
            return;
        }
        let index = self.index;
        save(shared, self.section, |list| {
            list.remove(index);
        });
        let left = patterns(shared, self.section).len();
        match self.section {
            Section::Global if left == 0 => {
                self.section = Section::Pair;
                self.index = shared.ignore.pair.len().saturating_sub(1);
            }
            Section::Pair if left == 0 && !shared.ignore.global.is_empty() => {
                (self.section, self.index) = (Section::Global, 0);
            }
            _ => self.index = self.index.min(left.saturating_sub(1)),
        }
    }

    fn submit(&mut self, shared: &mut Shared) {
        let Some(edit) = &mut self.edit else {
            return;
        };
        let pattern = edit.input.text().trim().to_owned();
        let old = (!edit.adding)
            .then(|| patterns(shared, self.section).get(self.index))
            .flatten();
        if pattern.is_empty() || old == Some(&pattern) {
            self.edit = None;
            return;
        }
        if shared.ignore.iter().any(|known| known == pattern) {
            edit.error = Some(format!("Pattern \"{pattern}\" already exists"));
            return;
        }
        let adding = edit.adding;
        self.edit = None;
        if adding {
            self.index = patterns(shared, self.section).len();
        }
        let index = self.index;
        save(shared, self.section, |list| match list.get_mut(index) {
            Some(current) => *current = pattern,
            None => list.push(pattern),
        });
    }

    /// The lines of one section, where the selected one landed and the one being typed in.
    fn section(
        &self,
        section: Section,
        width: usize,
        shared: &Shared,
        lines: &mut Vec<Line<'static>>,
    ) -> (Range<usize>, Option<usize>) {
        let here = self.section == section;
        let title = match section {
            Section::Pair => "This comparison:",
            Section::Global => "Global:",
        };
        lines.push(Line::styled(
            title,
            theme::dim().add_modifier(Modifier::BOLD),
        ));
        let mut focus = lines.len()..lines.len() + 1;
        let mut cursor = None;
        let list = patterns(shared, section);
        let edit = self.edit.as_ref().filter(|_| here);
        if list.is_empty() && self.edit.is_none() {
            let style = if here {
                Style::new().add_modifier(Modifier::REVERSED)
            } else {
                theme::dim()
            };
            lines.push(Span::styled(" No patterns defined ", style).into());
        }
        for (index, pattern) in list.iter().enumerate() {
            let chosen = here && index == self.index;
            let start = lines.len();
            match edit {
                Some(edit) if chosen && !edit.adding => {
                    cursor = input_lines("Edit: ", edit, width, lines);
                }
                _ => {
                    let style = if chosen && self.edit.is_none() {
                        sheet::selected()
                    } else {
                        Style::new()
                    };
                    let pattern = Span::styled(format!(" {} ", text::escape(pattern)), style);
                    lines.extend(widgets::wrap(&[pattern], width, " "));
                }
            }
            if chosen {
                focus = start..lines.len();
            }
        }
        if let Some(edit) = edit.filter(|edit| edit.adding) {
            let start = lines.len();
            cursor = input_lines("Add: ", edit, width, lines);
            focus = start..lines.len();
        }
        (focus, cursor)
    }
}

/// The line the cursor is on, unless an error is what to look at.
fn input_lines(
    label: &'static str,
    edit: &Edit,
    width: usize,
    lines: &mut Vec<Line<'static>>,
) -> Option<usize> {
    let start = lines.len();
    let label = Span::styled(label, Style::new().add_modifier(Modifier::BOLD));
    let (typed, cursor) = edit.input.lines(label, width);
    lines.extend(typed);
    let Some(error) = &edit.error else {
        return Some(start + cursor);
    };
    for line in text::wrap(&text::escape(error), width, "") {
        lines.push(Line::styled(line, Style::new().fg(theme::ERROR_TEXT)));
    }
    None
}

impl View for IgnoreDialog {
    fn draw(&mut self, canvas: &mut Canvas) {
        let shared = canvas.shared;
        let width = usize::from(WIDTH.min(canvas.area.width.saturating_sub(6))).max(1);
        let mut body = Vec::new();
        let pair = self.section(Section::Pair, width, shared, &mut body);
        body.push(Line::default());
        let global = self.section(Section::Global, width, shared, &mut body);
        let hints: &[&str] = if self.edit.is_none() {
            &["a: add", "d: delete", "<enter>: edit", "esc: close"]
        } else {
            &["<enter>: save", "esc: cancel"]
        };
        let mut footer = vec![
            Line::default(),
            Line::styled("Uses .gitignore syntax", theme::dim()),
        ];
        footer.extend(sheet::hints(hints, width));
        let (focus, cursor) = match self.section {
            Section::Pair => pair,
            Section::Global => global,
        };
        Sheet {
            title: "Ignore Patterns".to_owned(),
            width: Some(WIDTH),
            header: Vec::new(),
            body,
            footer,
            focus,
            cursor,
        }
        .draw(canvas, &mut self.offset);
    }

    fn paste(&mut self, text: &str, _context: &mut Context) {
        if let Some(edit) = &mut self.edit
            && edit.input.paste(text)
        {
            edit.error = None;
        }
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        let shared = &mut *context.shared;
        if let Some(edit) = &mut self.edit {
            match key.code {
                KeyCode::Esc => self.edit = None,
                KeyCode::Enter => self.submit(shared),
                _ => {
                    edit.input.key(key);
                    edit.error = None;
                }
            }
            return;
        }
        let empty = patterns(shared, self.section).is_empty();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => context.push(Action::Close),
            KeyCode::Char('j') | KeyCode::Down => self.step(true, shared),
            KeyCode::Char('k') | KeyCode::Up => self.step(false, shared),
            KeyCode::Char('d') if key.modifiers.is_empty() => self.delete(shared),
            KeyCode::Char('a') => self.start(true, shared),
            KeyCode::Enter => self.start(empty, shared),
            _ => {}
        }
    }
}
