use std::borrow::Cow;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_segmentation::UnicodeSegmentation;

use crate::side::Side;
use crate::{text, theme};

const TAB: usize = 8;

struct Glyph<'a> {
    at: usize,
    text: Cow<'a, str>,
    tab: bool,
    dim: bool,
}

impl Glyph<'_> {
    fn width(&self, column: usize, columns: usize) -> usize {
        if self.tab {
            (TAB - column % TAB).min(columns.saturating_sub(column).max(1))
        } else {
            text::width(&self.text)
        }
    }
}

fn glyphs(line: &[u8], from: usize) -> impl Iterator<Item = Glyph<'_>> {
    // Printable ASCII needs no segmentation; looking for it in a huge line would cost its length.
    let plain = line.len() - from <= 4096 && is_plain(&line[from..]);
    let ascii = plain.then(|| {
        (from..line.len()).map(move |at| Glyph {
            at,
            text: String::from_utf8_lossy(&line[at..at + 1]),
            tab: false,
            dim: false,
        })
    });
    let rest = if plain {
        &line[line.len()..]
    } else {
        &line[from..]
    };
    let mut offset = from;
    let clusters = rest.utf8_chunks().flat_map(move |chunk| {
        let start = offset;
        offset += chunk.valid().len() + chunk.invalid().len();
        let valid = chunk.valid();
        let shown = valid.grapheme_indices(true).map(move |(at, cluster)| {
            let glyph = |text: Cow<'static, str>| Glyph {
                at: start + at,
                text,
                tab: false,
                dim: false,
            };
            match cluster {
                "\t" => Glyph {
                    tab: true,
                    ..glyph(" ".into())
                },
                "\r" => Glyph {
                    dim: true,
                    ..glyph("␍".into())
                },
                _ => Glyph {
                    text: text::escape(cluster),
                    ..glyph("".into())
                },
            }
        });
        let invalid = (!chunk.invalid().is_empty()).then(|| Glyph {
            at: start + valid.len(),
            text: "\u{fffd}".into(),
            tab: false,
            dim: false,
        });
        shown.chain(invalid)
    });
    ascii.into_iter().flatten().chain(clusters)
}

// Where each row of a wrapped line starts.
fn is_plain(line: &[u8]) -> bool {
    line.iter().all(|byte| (b' '..=b'~').contains(byte))
}

pub fn breaks(line: &[u8], columns: usize) -> Vec<usize> {
    let mut breaks = vec![0];
    if columns == 0 {
        return breaks;
    }
    // One column a byte: nothing to measure.
    if is_plain(line) {
        breaks.extend((columns..line.len()).step_by(columns));
        return breaks;
    }
    let mut column = 0;
    for glyph in glyphs(line, 0) {
        let mut width = glyph.width(column, columns);
        if column > 0 && column + width > columns {
            breaks.push(glyph.at);
            column = 0;
            width = glyph.width(0, columns);
        }
        column += width;
    }
    breaks
}

// The columns a line fills, counted no further than `most`.
pub fn width(line: &[u8], most: usize) -> usize {
    let mut column = 0;
    for glyph in glyphs(line, 0) {
        if column >= most {
            break;
        }
        column += glyph.width(column, usize::MAX);
    }
    column.min(most)
}

pub struct Piece<'a> {
    pub line: &'a [u8],
    pub from: usize,
    pub to: usize,
    pub changed: &'a [std::ops::Range<usize>],
    pub cut_mark: bool,
    // Columns scrolled out at the left.
    pub skip: usize,
}

fn faint(style: Style) -> Style {
    style
        .fg(theme::DIM_TEXT)
        .add_modifier(Modifier::DIM)
        .remove_modifier(Modifier::BOLD)
}

pub fn draw(buffer: &mut Buffer, x: u16, y: u16, columns: usize, piece: &Piece, style: Style) {
    let line = &piece.line[..piece.to];
    let skip = piece.skip;
    let end = skip.saturating_add(columns);
    let mut column = 0;
    let mut last = 0;
    let mut cut = false;
    for glyph in glyphs(line, piece.from) {
        let width = glyph.width(column, end);
        if column + width > end {
            cut = true;
            break;
        }
        // The first column is the mark's: what reaches into it stays blank.
        if skip > 0 && column <= skip {
            column += width;
            continue;
        }
        let at = column - skip;
        let mut shown = style;
        let next = piece.changed.partition_point(|range| range.end <= glyph.at);
        if piece
            .changed
            .get(next)
            .is_some_and(|range| range.start <= glyph.at)
        {
            shown = shown
                .fg(theme::DIFF_CHANGED_SEGMENT)
                .add_modifier(Modifier::BOLD);
        }
        if glyph.dim {
            shown = faint(shown);
        }
        if glyph.tab {
            for offset in 0..width {
                buffer.set_stringn(x + (at + offset) as u16, y, " ", 1, shown);
            }
        } else if width > 0 {
            buffer.set_stringn(x + at as u16, y, &glyph.text, width, shown);
        }
        last = at;
        column += width;
    }
    if cut && piece.cut_mark && columns > 0 {
        let start = if column == end { last } else { columns - 1 };
        for column in start..columns {
            buffer.set_stringn(x + column as u16, y, " ", 1, style);
        }
        buffer.set_stringn(x + (columns - 1) as u16, y, "›", 1, faint(style));
    }
    if skip > 0 && columns > 0 && piece.from < piece.to {
        buffer.set_stringn(x, y, "‹", 1, faint(style));
    }
}

pub fn line_color(side: Side, changed: bool, shown: bool, other: Option<usize>) -> Option<Color> {
    match (changed, shown, other) {
        (false, _, _) => None,
        (true, false, _) => Some(theme::ERROR_TEXT),
        (true, true, None) if side == Side::Right => Some(theme::DIFF_ADDED_LINE),
        (true, true, _) => Some(theme::DIFF_REMOVED_LINE),
    }
}

pub fn header(buffer: &mut Buffer, panel: Rect, row: u16, skipped: usize) {
    let width = usize::from(panel.width);
    let label = match skipped {
        0 => String::new(),
        1 => " 1 unchanged line ".to_owned(),
        _ => format!(" {skipped} unchanged lines "),
    };
    let bar = width.saturating_sub(label.len());
    let line = format!(
        "{}{label}{}",
        "─".repeat(bar / 2),
        "─".repeat(bar - bar / 2)
    );
    let style = Style::new().fg(theme::DIM_TEXT);
    buffer.set_stringn(panel.x, panel.y + row, line, width, style);
}

pub struct Cell<'a> {
    pub number: Option<usize>,
    pub piece: Option<Piece<'a>>,
    pub color: Option<Color>,
    pub focused_side: bool,
    pub in_focus: bool,
}

impl Cell<'_> {
    pub fn draw(&self, buffer: &mut Buffer, panel: Rect, row: u16, gutter: usize, columns: usize) {
        let mut style = Style::new();
        if let Some(color) = self.color {
            style = style.fg(color);
        }
        if self.in_focus {
            style = if self.focused_side {
                style.add_modifier(Modifier::REVERSED)
            } else {
                style.bg(theme::DIM_SELECTED_BACKGROUND)
            };
        }
        let width = usize::from(panel.width).min(gutter + 2 + columns);
        let y = panel.y + row;
        buffer.set_stringn(panel.x, y, " ".repeat(width), width, style);
        let gutter_style = if self.focused_side {
            style.fg(theme::DIFF_GUTTER_FOCUSED)
        } else {
            style.add_modifier(Modifier::DIM)
        };
        let number = self
            .number
            .map_or(String::new(), |number| number.to_string());
        let shown = format!("{number:>gutter$}│");
        buffer.set_stringn(panel.x, y, shown, width, gutter_style);
        if let Some(piece) = &self.piece
            && width > gutter + 2
        {
            let x = panel.x + (gutter + 2) as u16;
            draw(buffer, x, y, width - gutter - 2, piece, style);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_wrap_by_the_columns_they_fill() {
        assert_eq!(breaks(b"abcdef", 4), [0, 4]);
        assert_eq!(breaks("日本語".as_bytes(), 5), [0, 6]);
        assert_eq!(breaks(b"a\tbc", 8), [0, 2]);
        assert_eq!(breaks("日".as_bytes(), 1), [0]);
        assert_eq!(breaks(b"", 4), [0]);
        assert_eq!(breaks(b"abc", 0), [0]);
    }
}
