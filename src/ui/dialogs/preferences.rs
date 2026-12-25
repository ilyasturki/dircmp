use icu_locale_core::Locale;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::settings::{Config, held_ctrl};
use crate::ui::input::TextInput;
use crate::ui::{Action, Canvas, Context, View};
use crate::{text, theme};

const WIDTH: u16 = 40;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    DateLocale,
    ShowHints,
    NerdFont,
    ShowDates,
    CompareDates,
    CompareContents,
    FoldersFirst,
    DiffCommand,
}

const FIELDS: [Field; 8] = [
    Field::DateLocale,
    Field::ShowHints,
    Field::NerdFont,
    Field::ShowDates,
    Field::CompareDates,
    Field::CompareContents,
    Field::FoldersFirst,
    Field::DiffCommand,
];

impl Field {
    fn label(self) -> &'static str {
        match self {
            Field::DateLocale => "Date locale",
            Field::ShowHints => "Show help hints",
            Field::NerdFont => "Nerd Font icons",
            Field::ShowDates => "Show dates",
            Field::CompareDates => "Compare dates",
            Field::CompareContents => "Compare contents",
            Field::FoldersFirst => "Directories first",
            Field::DiffCommand => "Diff command",
        }
    }

    fn hint(self) -> Option<&'static str> {
        match self {
            Field::DateLocale => Some("e.g. en-US, de-DE, ja-JP"),
            Field::CompareContents => Some("hash file contents to detect changes"),
            Field::DiffCommand => Some("e.g. nvim -d, vimdiff, delta"),
            _ => None,
        }
    }

    fn flag(self, config: &mut Config) -> Option<&mut bool> {
        match self {
            Field::ShowHints => Some(&mut config.show_hints),
            Field::NerdFont => Some(&mut config.nerd_font),
            Field::ShowDates => Some(&mut config.show_dates),
            Field::CompareDates => Some(&mut config.compare_dates),
            Field::CompareContents => Some(&mut config.compare_contents),
            Field::FoldersFirst => Some(&mut config.folders_first),
            Field::DateLocale | Field::DiffCommand => None,
        }
    }

    fn text(self, config: &mut Config) -> Option<&mut Option<String>> {
        match self {
            Field::DateLocale => Some(&mut config.date_locale),
            Field::DiffCommand => Some(&mut config.diff_command),
            _ => None,
        }
    }

    fn value(self, config: &Config) -> String {
        let mut config = config.clone();
        if let Some(&mut on) = self.flag(&mut config) {
            return if on { "yes" } else { "no" }.to_owned();
        }
        let unset = if self == Field::DateLocale {
            "(system default)"
        } else {
            "(built-in)"
        };
        match self.text(&mut config) {
            Some(Some(value)) => text::escape(value).into_owned(),
            _ => unset.to_owned(),
        }
    }

    fn modified(self, config: &Config) -> bool {
        self.value(config) != self.value(&Config::default())
    }

    fn reset(self, config: &mut Config) {
        let mut default = Config::default();
        if let (Some(flag), Some(&mut on)) = (self.flag(config), self.flag(&mut default)) {
            *flag = on;
        }
        if let Some(text) = self.text(config) {
            *text = None;
        }
    }
}

#[derive(Default)]
pub struct Preferences {
    cursor: usize,
    edit: Option<TextInput>,
    error: Option<String>,
    offset: usize,
    pending_g: bool,
}

impl Preferences {
    fn submit(&mut self, context: &mut Context) {
        let Some(field) = FIELDS.get(self.cursor).copied() else {
            return;
        };
        let Some(input) = &self.edit else {
            return;
        };
        let value = input.text().trim().to_owned();
        // `en_US` is how the system spells it, not a locale tag.
        if field == Field::DateLocale
            && !value.is_empty()
            && (value.contains('_') || Locale::try_from_str(&value).is_err())
        {
            self.error = Some(format!("Invalid locale: \"{value}\""));
            return;
        }
        self.edit = None;
        context.shared.save_config(|config| {
            if let Some(text) = field.text(config) {
                *text = (!value.is_empty()).then_some(value);
            }
        });
    }
}

impl View for Preferences {
    fn draw(&mut self, canvas: &mut Canvas) {
        let config = &canvas.shared.config;
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let width = usize::from(WIDTH.min(canvas.area.width.saturating_sub(6)));
        let mut body = Vec::new();
        let mut focus = 0..0;
        let mut cursor = None;
        for (index, field) in FIELDS.into_iter().enumerate() {
            if index > 0 {
                body.push(Line::default());
            }
            let chosen = index == self.cursor;
            let start = body.len();
            if let Some(input) = self.edit.as_ref().filter(|_| chosen) {
                let label = Span::styled(format!("{}: ", field.label()), bold);
                let (typed, line) = input.lines(label, width.max(1));
                body.extend(typed);
                cursor = self.error.is_none().then_some(start + line);
                if let Some(error) = &self.error {
                    for line in text::wrap(&text::escape(error), width, "") {
                        body.push(Line::styled(line, Style::new().fg(theme::ERROR_TEXT)));
                    }
                } else if let Some(hint) = field.hint() {
                    body.push(Line::styled(format!(" {hint}"), theme::dim()));
                }
            } else {
                let marker = if field.modified(config) { "*" } else { " " };
                let label = format!(" {} ", field.label());
                let value = field.value(config);
                let room = width.saturating_sub(label.len() + 2);
                let value = text::ellipsize(&value, room);
                let gap = width.saturating_sub(1 + label.len() + text::width(&value));
                let style = if chosen {
                    sheet::selected()
                } else {
                    Style::new()
                };
                body.push(Line::from(vec![
                    marker.into(),
                    Span::styled(label, style),
                    " ".repeat(gap).into(),
                    value.into_owned().into(),
                ]));
                if let Some(hint) = field.hint() {
                    body.push(Line::styled(format!(" {hint}"), theme::dim()));
                }
            }
            // The focused field keeps its hint in sight.
            if chosen {
                focus = start..body.len();
            }
        }
        Sheet {
            title: "Preferences".to_owned(),
            width: Some(WIDTH),
            header: Vec::new(),
            body,
            footer: Vec::new(),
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
                KeyCode::Enter if held_ctrl(key).is_some() => self.submit(context),
                KeyCode::Esc | KeyCode::Enter => (self.edit, self.error) = (None, None),
                _ => {
                    input.key(key);
                    self.error = None;
                }
            }
            return;
        }
        if held_ctrl(key).is_none() {
            return context.push(Action::Close);
        }
        if let Some(motion) = sheet::motion(key, &mut self.pending_g) {
            self.cursor = sheet::moved(self.cursor, FIELDS.len(), motion, FIELDS.len());
            return;
        }
        let Some(field) = FIELDS.get(self.cursor).copied() else {
            return;
        };
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return;
        }
        let shared = &mut *context.shared;
        let flag = field.flag(&mut shared.config.clone()).is_some();
        match key.code {
            KeyCode::Esc | KeyCode::Char(',' | 'q') => context.push(Action::Close),
            KeyCode::Char('d') if field.modified(&shared.config) => {
                shared.save_config(|config| field.reset(config));
            }
            KeyCode::Enter | KeyCode::Char(' ') if flag => {
                shared.save_config(|config| {
                    if let Some(flag) = field.flag(config) {
                        *flag = !*flag;
                    }
                });
            }
            KeyCode::Enter => {
                let text = field
                    .text(&mut shared.config.clone())
                    .and_then(|text| text.take());
                self.edit = Some(TextInput::new(text.unwrap_or_default()));
                self.error = None;
            }
            _ => {}
        }
    }
}
