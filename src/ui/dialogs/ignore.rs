use std::ops::Range;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::settings::{self as patterns, IgnorePatterns, held_ctrl};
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
    /// The pattern being changed, or `None` for one being added.
    old: Option<String>,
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

/// Changes one pattern of `section`, then compares again.
pub(super) fn save(shared: &mut Shared, section: Section, edit: patterns::Edit) {
    let saved = match section {
        Section::Pair => shared.pair_file().edit(edit),
        Section::Global => IgnorePatterns::edit_global(&shared.paths, edit),
    };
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
        let old = (!adding)
            .then(|| patterns(shared, self.section).get(self.index).cloned())
            .flatten();
        self.edit = Some(Edit {
            input: TextInput::new(old.clone().unwrap_or_default()),
            old,
            error: None,
        });
    }

    fn delete(&mut self, shared: &mut Shared) {
        let Some(old) = patterns(shared, self.section).get(self.index).cloned() else {
            return;
        };
        save(shared, self.section, patterns::Edit::Remove(&old));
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
        let typed = edit.input.text();
        // A space typed first is part of the name: bare, the file would be read without it.
        let pattern = if typed.starts_with(' ') && !typed.trim().is_empty() {
            patterns::trim(&format!("\\{typed}")).to_owned()
        } else {
            patterns::trim(typed).to_owned()
        };
        if pattern.is_empty() || edit.old.as_ref() == Some(&pattern) {
            self.edit = None;
            return;
        }
        if shared.ignore.iter().any(|known| known == pattern) {
            edit.error = Some(format!("Pattern \"{pattern}\" already exists"));
            return;
        }
        let old = edit.old.take();
        self.edit = None;
        let change = match &old {
            Some(old) => patterns::Edit::Replace(old, &pattern),
            None => patterns::Edit::Add(&pattern),
        };
        save(shared, self.section, change);
        let list = patterns(shared, self.section);
        if let Some(at) = list.iter().position(|known| *known == pattern) {
            self.index = at;
        }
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
                Some(edit) if chosen && edit.old.is_some() => {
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
        if let Some(edit) = edit.filter(|edit| edit.old.is_none()) {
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
                KeyCode::Enter if held_ctrl(key).is_some() => self.submit(shared),
                KeyCode::Esc | KeyCode::Enter => self.edit = None,
                _ => {
                    edit.input.key(key);
                    edit.error = None;
                }
            }
            return;
        }
        if held_ctrl(key).is_none() {
            return context.push(Action::Close);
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
