use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Modifier, Style};

use crate::command::{Command, Motion, Page};
use crate::settings::CHANGELOG;
use crate::ui::{Action, Canvas, Context, View, widgets};
use crate::{text, theme};

#[derive(Default)]
pub(super) struct ReleaseNotes {
    lines: Vec<(String, Style)>,
    width: usize,
    height: usize,
    offset: usize,
    pending_g: bool,
}

impl View for ReleaseNotes {
    fn draw(&mut self, canvas: &mut Canvas) {
        let screen = canvas.area;
        let width = screen.width.saturating_sub(8).min(80).saturating_sub(6);
        let height = screen.height.saturating_sub(12).max(1);
        if self.width != usize::from(width) {
            self.width = usize::from(width);
            self.lines = lines(self.width);
        }
        self.height = usize::from(height);
        self.offset = self.offset.min(self.last_offset());

        let area = widgets::dialog(canvas.buffer, screen, "Release Notes", width, height + 1);
        if area.is_empty() {
            return;
        }
        let header = format!("{} lines | q: close", self.lines.len());
        let columns = usize::from(area.width);
        canvas
            .buffer
            .set_stringn(area.x, area.y, header, columns, theme::dim());
        for (row, (line, style)) in area.rows().skip(1).zip(&self.lines[self.offset..]) {
            canvas
                .buffer
                .set_stringn(row.x, row.y, line, columns, *style);
        }
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let was_g = std::mem::take(&mut self.pending_g);
        let scroll = match (key.code, ctrl) {
            (KeyCode::Esc | KeyCode::Char('q'), false) => {
                return context.push(Action::Close);
            }
            (KeyCode::Char('g'), false) if !was_g => {
                self.pending_g = true;
                return;
            }
            (KeyCode::Char('g'), false) => Command::Move(Motion::Top),
            (KeyCode::Char('G'), false) => Command::Move(Motion::Bottom),
            (KeyCode::Char('j') | KeyCode::Down, false) => Command::Move(Motion::Down),
            (KeyCode::Char('k') | KeyCode::Up, false) => Command::Move(Motion::Up),
            (KeyCode::Char('d'), true) => Command::Page(Motion::Down, Page::Half),
            (KeyCode::Char('u'), true) => Command::Page(Motion::Up, Page::Half),
            (KeyCode::Char('f'), true) => Command::Page(Motion::Down, Page::Full),
            (KeyCode::Char('b'), true) => Command::Page(Motion::Up, Page::Full),
            _ => return,
        };
        self.scroll(scroll);
    }
}

impl ReleaseNotes {
    fn scroll(&mut self, command: Command) {
        let (motion, count) = match command {
            Command::Page(motion, Page::Half) => (motion, self.height / 2),
            Command::Page(motion, Page::Full) => (motion, self.height),
            Command::Move(motion) => (motion, 1),
            _ => return,
        };
        self.offset = match motion {
            Motion::Up => self.offset.saturating_sub(count),
            Motion::Down => (self.offset + count).min(self.last_offset()),
            Motion::Top => 0,
            Motion::Bottom => self.last_offset(),
        };
    }

    fn last_offset(&self) -> usize {
        self.lines.len().saturating_sub(self.height)
    }
}

fn lines(width: usize) -> Vec<(String, Style)> {
    let version = Style::new()
        .fg(theme::VERSION_HEADER)
        .add_modifier(Modifier::BOLD);
    let section = Style::new().fg(theme::WARNING);
    CHANGELOG
        .trim_end()
        .lines()
        .filter(|line| !line.starts_with("# "))
        .flat_map(|line| {
            let (line, style, indent) = if let Some(title) = line.strip_prefix("## ") {
                (title, version, "")
            } else if let Some(title) = line.strip_prefix("### ") {
                (title, section, "")
            } else {
                let indent = if line.starts_with("- ") { "  " } else { "" };
                (line, Style::new(), indent)
            };
            text::wrap(line, width, indent)
                .into_iter()
                .map(move |line| (line, style))
        })
        .collect()
}
