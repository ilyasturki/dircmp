use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::model::Standing;
use crate::settings::{Keymap, THIRD_HINTS};
use crate::side::Side;
use crate::text;
use crate::theme;

pub fn halves(area: Rect) -> [Rect; 2] {
    let left = area.width.div_ceil(2);
    [
        Rect {
            width: left,
            ..area
        },
        Rect {
            x: area.x + left,
            width: area.width - left,
            ..area
        },
    ]
}

const LEAST_BESIDE_MARGIN: u16 = 45;

/// The two panels, and the narrow column of a third folder when there is one and room for it.
pub fn panels(area: Rect, third: bool) -> ([Rect; 2], Option<Rect>) {
    if !third || area.width < LEAST_BESIDE_MARGIN {
        return (halves(area), None);
    }
    let width = (11 + area.width.saturating_sub(80) / 5).min(27);
    let shown = Rect {
        width: area.width - width,
        ..area
    };
    let margin = Rect {
        x: shown.right(),
        width,
        ..area
    };
    (halves(shown), Some(margin))
}

/// Where the third stands, `None` while it is read again.
pub fn standing(buffer: &mut Buffer, row: Rect, standing: Option<Standing>) {
    let plain = Style::new();
    let (word, style) = match standing {
        None => ("…", theme::dim()),
        Some(Standing::Same) => return,
        Some(Standing::Equals(Side::Left)) => ("= left", plain),
        Some(Standing::Equals(Side::Right)) => ("= right", plain),
        Some(Standing::Differs) => ("differs", plain.fg(theme::ENTRY_MODIFIED)),
        Some(Standing::Missing) => ("missing", plain),
        Some(Standing::Only) => ("only here", plain.fg(theme::ENTRY_ONLY)),
        Some(Standing::Unreadable) => ("error", plain.fg(theme::ERROR_TEXT)),
    };
    buffer.set_stringn(row.x, row.y, word, row.width.into(), style);
}

/// What the margin says in place of its words: that they are to come, or why there are none.
pub fn margin_note(buffer: &mut Buffer, inner: Rect, to_come: &str, error: Option<&str>) {
    let (message, color) = match error {
        Some(error) => (text::escape(error), theme::ERROR_TEXT),
        None => (to_come.into(), theme::LOADING),
    };
    let lines = text::wrap(&message, inner.width.into(), "");
    for (row, line) in inner.rows().zip(lines) {
        buffer.set_stringn(row.x, row.y, line, row.width.into(), Style::new().fg(color));
    }
}

pub fn panel(buffer: &mut Buffer, area: Rect, title: &str, color: Color) -> Rect {
    if area.width < 4 || area.height < 2 {
        return Rect::ZERO;
    }
    let inner = frame(buffer, area, color);
    let title = text::ellipsize(title, usize::from(area.width - 4));
    let line = format!(" {title} ");
    buffer.set_stringn(
        area.x + 1,
        area.y,
        line,
        usize::from(area.width - 2),
        Style::new().fg(color),
    );
    inner
}

/// A centred box for `height` lines of `width` columns, shedding its padding before its content.
pub fn dialog(buffer: &mut Buffer, screen: Rect, title: &str, width: u16, height: u16) -> Rect {
    let width = width.max(u16::try_from(text::width(title)).unwrap_or(u16::MAX));
    let unwrapped = placed(screen, width, height).1;
    let titles = text::wrap(title, usize::from(unwrapped.width), "");
    let more = u16::try_from(titles.len() - 1).unwrap_or(u16::MAX);
    let (area, mut inner, title_row) = placed(screen, width, height.saturating_add(more));
    ratatui::widgets::Widget::render(ratatui::widgets::Clear, area, buffer);
    if area == inner {
        return inner;
    }
    frame(buffer, area, theme::BORDER_FOCUSED);
    if let Some(row) = title_row {
        // The content keeps a row, however long the title is.
        let more = more.min(inner.height.saturating_sub(1));
        for (line, y) in titles.iter().zip(row..=row + more) {
            buffer.set_stringn(
                inner.x,
                y,
                line,
                usize::from(inner.width),
                Style::new().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            );
        }
        inner.y += more;
        inner.height -= more;
    }
    inner
}

/// The most a dialog on `screen` can show.
pub fn dialog_room(screen: Rect) -> Rect {
    placed(screen, u16::MAX, u16::MAX).1
}

// The box, what is inside it (the box itself when too small for a border) and the title's row.
fn placed(screen: Rect, width: u16, height: u16) -> (Rect, Rect, Option<u16>) {
    let size = Rect {
        width: width.saturating_add(6).min(screen.width),
        height: height.saturating_add(6).min(screen.height),
        ..screen
    };
    let area = Rect {
        x: screen.x + (screen.width - size.width).div_ceil(2),
        y: screen.y + (screen.height - size.height).div_ceil(2),
        ..size
    };
    if area.width < 3 || area.height < 3 {
        return (area, area, None);
    }
    let side = if area.width >= 12 { 3 } else { 1 };
    let (top, bottom, title) = match area.height {
        9.. => (4, 2, Some(2)),
        5.. => (2, 1, Some(1)),
        _ => (1, 1, None),
    };
    let inner = Rect {
        x: area.x + side,
        y: area.y + top,
        width: area.width - 2 * side,
        height: (area.height - top - bottom).min(area.height - 2),
    };
    (area, inner, title.map(|row| area.y + row))
}

/// `text::wrap` for a styled line, each piece keeping its style.
pub fn wrap(spans: &[Span], columns: usize, indent: &str) -> Vec<Line<'static>> {
    let whole: String = spans.iter().map(|span| span.content.as_ref()).collect();
    let mut taken = 0;
    text::wrap(&whole, columns, indent)
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            let prefix = if index == 0 { "" } else { indent };
            let piece = &line[prefix.len()..];
            let start = taken + whole[taken..].find(piece).unwrap_or(0);
            taken = start + piece.len();
            let mut styled = vec![Span::raw(prefix.to_owned())];
            let mut at = 0;
            for span in spans {
                let from = start.max(at);
                let to = taken.min(at + span.content.len());
                if from < to {
                    let part = span.content[from - at..to - at].to_owned();
                    styled.push(Span::styled(part, span.style));
                }
                at += span.content.len();
            }
            Line::from(styled)
        })
        .collect()
}

pub fn hints(buffer: &mut Buffer, area: Rect, keymap: &Keymap, ids: &[&str], third: bool) {
    let columns = usize::from(area.width);
    let mut line = String::new();
    let ids: Vec<&str> = ids
        .iter()
        .copied()
        .filter(|id| third || !THIRD_HINTS.contains(id))
        .collect();
    for hint in keymap.hints(&ids) {
        let separator = if line.is_empty() { "" } else { " | " };
        if text::width(&line) + separator.len() + text::width(&hint) > columns {
            break;
        }
        line = line + separator + &hint;
    }
    buffer.set_stringn(area.x, area.y, line, columns, theme::dim());
}

pub fn centered(buffer: &mut Buffer, area: Rect, message: &str, style: Style) {
    if area.is_empty() {
        return;
    }
    let width = text::width(message).min(usize::from(area.width)) as u16;
    buffer.set_stringn(
        area.x + (area.width - width) / 2,
        area.y + area.height / 2,
        message,
        usize::from(width),
        style,
    );
}

pub fn between(buffer: &mut Buffer, area: Rect, left: &Line, right: &str) {
    let right = text::cut(right, usize::from(area.width));
    let right_width = text::width(right) as u16;
    let gap = u16::from(right_width > 0);
    buffer.set_line(
        area.x,
        area.y,
        left,
        area.width.saturating_sub(right_width + gap),
    );
    buffer.set_stringn(
        area.x + area.width - right_width,
        area.y,
        right,
        usize::from(right_width),
        theme::dim(),
    );
}

fn frame(buffer: &mut Buffer, area: Rect, color: Color) -> Rect {
    let block = ratatui::widgets::Block::bordered()
        .border_type(ratatui::widgets::BorderType::Thick)
        .border_style(color);
    let inner = block.inner(area);
    ratatui::widgets::Widget::render(block, area, buffer);
    inner
}
