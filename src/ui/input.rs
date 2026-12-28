use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

use crate::text;
use crate::ui::widgets;

const LAID_OUT: usize = 1 << 14;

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

    fn boundary(&self, at: usize) -> usize {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    fn cut_from(&mut self, start: usize) -> bool {
        let cut = start < self.cursor;
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
        cut
    }

    /// The text after `label`, wrapped to `columns`, and the line the cursor is on. Of a very long
    /// text, more than any screen holds on each side of the cursor.
    pub fn lines(&self, label: Span<'static>, columns: usize) -> (Vec<Line<'static>>, usize) {
        let mut lines = widgets::wrap(&[label], columns, "");
        let mut line = lines.pop().unwrap_or_default();
        let mut used = text::line_width(&line);
        let mut cursor = 0;
        // Whole blocks, so that the lines in sight break at the same places from key to key.
        let block = self.cursor / LAID_OUT;
        let first = self.boundary(block.saturating_sub(1) * LAID_OUT);
        let last = self.boundary((block + 2) * LAID_OUT);
        let at = self.text[self.cursor..]
            .chars()
            .next()
            .map_or(String::from(" "), String::from);
        let after = self
            .text
            .get(self.cursor + at.len()..last)
            .unwrap_or_default();
        let inverted = Style::new().add_modifier(Modifier::REVERSED);
        let pieces = self.text[first..self.cursor]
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

    /// `lines`, no more than `rows` of them, the cursor's among them.
    pub fn lines_within(
        &self,
        label: Span<'static>,
        columns: usize,
        rows: usize,
    ) -> Vec<Line<'static>> {
        let (mut lines, cursor) = self.lines(label, columns);
        lines.drain(..(cursor + 1).saturating_sub(rows));
        lines.truncate(rows);
        lines
    }

    /// The part that fits in `columns` around the cursor, the cursor shown inverted.
    pub fn spans(&self, columns: usize) -> Vec<Span<'static>> {
        let at = self.text[self.cursor..]
            .chars()
            .next()
            .map_or(String::from(" "), String::from);
        let after = self.text.get(self.cursor + at.len()..).unwrap_or_default();
        let room = columns.saturating_sub(text::width(&at));
        let mut used = 0;
        let start = self.text[..self.cursor]
            .grapheme_indices(true)
            .rev()
            .take_while(|(_, piece)| {
                used += text::width(piece);
                used <= room
            })
            .last()
            .map_or(self.cursor, |(start, _)| start);
        let before = &self.text[start..self.cursor];
        vec![
            before.to_owned().into(),
            Span::styled(at, Style::new().add_modifier(Modifier::REVERSED)),
            text::cut(after, room.saturating_sub(text::width(before)))
                .to_owned()
                .into(),
        ]
    }
}
