use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

use crate::text;
use crate::ui::widgets;

#[derive(Clone, Debug, Default)]
pub struct TextInput {
    text: String,
    cursor: usize,
}

impl TextInput {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            cursor: text.len(),
            text,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// True when the text changed. A field holds one line: breaks and controls are left out.
    pub fn paste(&mut self, pasted: &str) -> bool {
        let kept: String = pasted
            .chars()
            .filter(|&char| !char.is_control() && !matches!(char, '\u{2028}' | '\u{2029}'))
            .collect();
        self.text.insert_str(self.cursor, &kept);
        self.cursor += kept.len();
        !kept.is_empty()
    }

    /// True when the text changed.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let before = &self.text[..self.cursor];
        let previous = before.char_indices().next_back().map(|(start, _)| start);
        let next = self.text[self.cursor..]
            .chars()
            .next()
            .map(|char| self.cursor + char.len_utf8());
        match key.code {
            KeyCode::Char('u') if ctrl && !alt => return self.cut_from(0),
            KeyCode::Char('w') if ctrl && !alt => {
                let trimmed = before.trim_end();
                let start = trimmed
                    .rfind(char::is_whitespace)
                    .map_or(0, |space| space + 1);
                return self.cut_from(start);
            }
            // AltGr reaches Windows as Ctrl with Alt.
            KeyCode::Char(char) if ctrl == alt && !char.is_control() => {
                self.text.insert(self.cursor, char);
                self.cursor += char.len_utf8();
                return true;
            }
            KeyCode::Backspace if !alt => {
                return previous.is_some_and(|start| self.cut_from(start));
            }
            KeyCode::Delete if !alt => {
                if let Some(end) = next {
                    self.text.replace_range(self.cursor..end, "");
                    return true;
                }
            }
            KeyCode::Left if !alt => self.cursor = previous.unwrap_or(0),
            KeyCode::Right if !alt => self.cursor = next.unwrap_or(self.cursor),
            _ => {}
        }
        false
    }

    fn cut_from(&mut self, start: usize) -> bool {
        let cut = start < self.cursor;
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
        cut
    }

    /// All of it after `label`, wrapped to `columns`, and the line the cursor is on.
    pub fn lines(&self, label: Span<'static>, columns: usize) -> (Vec<Line<'static>>, usize) {
        let mut lines = widgets::wrap(&[label], columns, "");
        let mut line = lines.pop().unwrap_or_default();
        let mut used = line.width();
        let mut cursor = 0;
        let at = self.text[self.cursor..]
            .chars()
            .next()
            .map_or(String::from(" "), String::from);
        let after = self.text.get(self.cursor + at.len()..).unwrap_or_default();
        let inverted = Style::new().add_modifier(Modifier::REVERSED);
        let pieces = self.text[..self.cursor]
            .graphemes(true)
            .map(|piece| (piece, Style::new()))
            .chain([(at.as_str(), inverted)])
            .chain(after.graphemes(true).map(|piece| (piece, Style::new())));
        for (piece, style) in pieces {
            let width = text::width(piece);
            if used > 0 && used + width > columns {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            used += width;
            if style == inverted {
                cursor = lines.len();
            }
            match line.spans.last_mut() {
                Some(span) if span.style == style => span.content.to_mut().push_str(piece),
                _ => line.push_span(Span::styled(piece.to_owned(), style)),
            }
        }
        lines.push(line);
        (lines, cursor)
    }

    /// The part that fits in `columns` around the cursor, the cursor shown inverted.
    pub fn spans(&self, columns: usize) -> Vec<Span<'static>> {
        let mut before = &self.text[..self.cursor];
        let at = self.text[self.cursor..]
            .chars()
            .next()
            .map_or(String::from(" "), String::from);
        let after = self.text.get(self.cursor + at.len()..).unwrap_or_default();
        while text::width(before) + text::width(&at) > columns && !before.is_empty() {
            let mut rest = before.chars();
            rest.next();
            before = rest.as_str();
        }
        let room = columns.saturating_sub(text::width(before) + text::width(&at));
        vec![
            before.to_owned().into(),
            Span::styled(at, Style::new().add_modifier(Modifier::REVERSED)),
            text::cut(after, room).to_owned().into(),
        ]
    }
}
