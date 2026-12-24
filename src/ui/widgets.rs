use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;

use crate::settings::Keymap;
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
    ratatui::widgets::Widget::render(ratatui::widgets::Clear, area, buffer);
    if area.width < 3 || area.height < 3 {
        return area;
    }
    let inner = frame(buffer, area, theme::BORDER_FOCUSED);
    let side = if area.width >= 12 { 3 } else { 1 };
    let (top, bottom, titled) = match area.height {
        9.. => (4, 2, true),
        5.. => (2, 1, true),
        _ => (1, 1, false),
    };
    if titled {
        buffer.set_stringn(
            area.x + side,
            area.y + if top == 4 { 2 } else { 1 },
            title,
            usize::from(area.width - 2 * side),
            Style::new().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
        );
    }
    Rect {
        x: area.x + side,
        y: area.y + top,
        width: area.width - 2 * side,
        height: (area.height - top - bottom).min(inner.height),
    }
}

pub fn hints(buffer: &mut Buffer, area: Rect, keymap: &Keymap, ids: &[&str]) {
    let columns = usize::from(area.width);
    let mut line = String::new();
    for hint in keymap.hints(ids) {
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
