use std::ops::Range;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::command::{Command, Motion, Page};
use crate::settings::Mode;
use crate::ui::{Canvas, widgets};
use crate::{text, theme};

// The chosen line, one more, and a line above and below that count the others.
pub(super) const LEAST_SCROLLED: usize = 4;

/// What a dialog shows: the body scrolls between a header and a footer when the screen is short.
pub(super) struct Sheet {
    pub title: String,
    pub width: Option<u16>,
    pub header: Vec<Line<'static>>,
    pub body: Vec<Line<'static>>,
    pub footer: Vec<Line<'static>>,
    /// The body lines that stay in sight, the last of them first.
    pub focus: Range<usize>,
    /// The body line being typed in, which stays in sight before the rest of `focus`.
    pub cursor: Option<usize>,
}

/// What was drawn: whether every line of the header was, in full, and where the body ended up.
#[derive(Default)]
pub(super) struct Shown {
    pub whole_header: bool,
    pub area: Rect,
    pub rows: Rect,
    pub above: bool,
    pub below: bool,
}

impl Sheet {
    pub fn draw(self, canvas: &mut Canvas, offset: &mut usize) -> Shown {
        let widest = [&self.header, &self.body, &self.footer]
            .into_iter()
            .flatten()
            .map(text::line_width)
            .max()
            .unwrap_or(0);
        let height = self.header.len() + self.body.len() + self.footer.len();
        let area = widgets::dialog(
            canvas.buffer,
            canvas.area,
            &self.title,
            self.width
                .unwrap_or(u16::try_from(widest).unwrap_or(u16::MAX)),
            u16::try_from(height).unwrap_or(u16::MAX),
        );
        if area.is_empty() {
            return Shown::default();
        }
        let rows = usize::from(area.height);
        let header = self.header.len().min(rows - 1);
        let footer = self.footer.len().min(rows - header - 1);
        let body = rows - header - footer;
        let focus = match self.cursor {
            Some(line) if self.focus.len() > body => line..line + 1,
            _ => self.focus,
        };
        *offset = (*offset)
            .min(self.body.len().saturating_sub(body))
            .min(focus.start)
            .max(focus.end.saturating_sub(body));

        let mut lines = area.rows();
        let mut whole = 0;
        for (line, row) in self.header.iter().take(header).zip(&mut lines) {
            whole += usize::from(text::line_width(line) <= usize::from(row.width));
            render(line, row, canvas.buffer);
        }
        for (line, row) in self
            .body
            .iter()
            .skip(*offset)
            .take(body)
            .zip(area.rows().skip(header))
        {
            render(line, row, canvas.buffer);
        }
        let bottom = area.rows().skip(rows - footer);
        for (line, row) in self
            .footer
            .iter()
            .skip(self.footer.len() - footer)
            .zip(bottom)
        {
            render(line, row, canvas.buffer);
        }
        Shown {
            whole_header: whole == self.header.len(),
            area,
            rows: Rect {
                y: area.y + u16::try_from(header).unwrap_or(u16::MAX),
                height: u16::try_from(body).unwrap_or(u16::MAX),
                ..area
            },
            above: *offset > 0,
            below: *offset + body < self.body.len(),
        }
    }
}

// Not `Line::render`: it places each span by ratatui's count, which leaves out the sound marks.
fn render(line: &Line, row: Rect, buffer: &mut Buffer) {
    buffer.set_style(row, line.style);
    let indent = match line.alignment {
        Some(Alignment::Center) => {
            usize::from(row.width).saturating_sub(text::line_width(line)) / 2
        }
        _ => 0,
    };
    let indent = u16::try_from(indent).unwrap_or(u16::MAX);
    buffer.set_line(row.x + indent, row.y, line, row.width - indent);
}

/// A blank line, then `hints` separated as in the status bar, wrapped to `width`.
pub(super) fn hints(hints: &[&str], width: usize) -> Vec<Line<'static>> {
    let joined = hints.join(" | ");
    std::iter::once(Line::default())
        .chain(
            text::wrap(&joined, width, " ")
                .into_iter()
                .map(|line| Line::styled(line, theme::dim())),
        )
        .collect()
}

pub(super) fn selected() -> Style {
    Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED)
}

/// A menu row: `▸ ` before the selected one.
pub(super) fn item(label: &str, is_selected: bool) -> Vec<Span<'static>> {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    vec![
        if is_selected {
            Span::styled("▸ ", bold.fg(theme::SELECTION_MARKER))
        } else {
            "  ".into()
        },
        Span::styled(
            label.to_owned(),
            if is_selected { bold } else { Style::new() },
        ),
    ]
}

/// The list motion a key asks for, `gg` being two presses.
pub(super) fn motion(key: KeyEvent, pending_g: &mut bool) -> Option<Command> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let was_g = std::mem::take(pending_g);
    if key.modifiers.contains(KeyModifiers::ALT) {
        return None;
    }
    Some(match (key.code, ctrl) {
        (KeyCode::Char('g'), false) if !was_g => {
            *pending_g = true;
            return None;
        }
        (KeyCode::Char('g'), false) => Command::Move(Motion::Top),
        (KeyCode::Char('G'), false) => Command::Move(Motion::Bottom),
        (KeyCode::Char('j') | KeyCode::Down, false) => Command::Move(Motion::Down),
        (KeyCode::Char('k') | KeyCode::Up, false) => Command::Move(Motion::Up),
        (KeyCode::Char('d'), true) => Command::Page(Motion::Down, Page::Half),
        (KeyCode::Char('u'), true) => Command::Page(Motion::Up, Page::Half),
        (KeyCode::Char('f'), true) => Command::Page(Motion::Down, Page::Full),
        (KeyCode::Char('b'), true) => Command::Page(Motion::Up, Page::Full),
        _ => return None,
    })
}

/// Where `motion` takes `index` in `count` items, a page being `page` of them.
pub(super) fn moved(index: usize, count: usize, motion: Command, page: usize) -> usize {
    let last = count.saturating_sub(1);
    let (motion, step) = match motion {
        Command::Move(motion) => (motion, 1),
        Command::Page(motion, Page::Half) => (motion, (page / 2).max(1)),
        Command::Page(motion, Page::Full) => (motion, page.max(1)),
        _ => return index,
    };
    match motion {
        Motion::Up => index.saturating_sub(step),
        Motion::Down => (index + step).min(last),
        Motion::Top => 0,
        Motion::Bottom => last,
    }
}

/// The lines in sight out of `count` when `room` shows them, around `chosen`. When others are
/// beyond, the first or the last in sight is to count them instead.
pub(super) fn window(
    count: usize,
    chosen: &Range<usize>,
    room: usize,
    offset: &mut usize,
) -> Range<usize> {
    if count <= room || room < LEAST_SCROLLED {
        *offset = 0;
        return 0..count;
    }
    *offset = (*offset)
        .min(count - room)
        .max((chosen.end + 1).min(count).saturating_sub(room))
        .min(chosen.start.saturating_sub(1));
    *offset..*offset + room
}

/// The lines of `count` items from `first`, each mode under its name, and where `focus` landed.
pub(super) fn grouped(
    modes: &[Mode],
    first: usize,
    count: usize,
    focus: usize,
    item: impl Fn(usize) -> Vec<Line<'static>>,
) -> (Vec<Line<'static>>, Range<usize>) {
    let bold_italic = Style::new().add_modifier(Modifier::BOLD | Modifier::ITALIC);
    let mut lines: Vec<Line> = Vec::new();
    let mut focused = 0..0;
    for index in first..modes.len().min(first + count) {
        if index == first || modes[index - 1] != modes[index] {
            if index > first {
                lines.push(Line::default());
            }
            lines.push(Line::styled(modes[index].label(), bold_italic));
        }
        let start = lines.len();
        lines.extend(item(index));
        if index == focus {
            focused = start..lines.len();
        }
    }
    (lines, focused)
}

pub(super) fn group_count(modes: &[Mode]) -> usize {
    let mut modes = modes.to_vec();
    modes.dedup();
    modes.len()
}
