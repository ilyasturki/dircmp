use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::model::{Direction, SortMode};
use crate::settings::held_ctrl;
use crate::theme;
use crate::ui::{Action, Canvas, Context, Shared, View};

const MODES: [(SortMode, &str); 4] = [
    (SortMode::Name, "Name"),
    (SortMode::Size, "Size"),
    (SortMode::Date, "Date modified"),
    (SortMode::Status, "Status"),
];

pub struct SortDialog {
    cursor: usize,
    offset: usize,
    pending_g: bool,
}

impl SortDialog {
    pub fn new(current: SortMode) -> Self {
        Self {
            cursor: MODES
                .iter()
                .position(|&(mode, _)| mode == current)
                .unwrap_or(0),
            offset: 0,
            pending_g: false,
        }
    }

    fn apply(&self, shared: &mut Shared) {
        match MODES.get(self.cursor) {
            Some(&(mode, _)) if mode == shared.sort.mode => reverse(shared),
            Some(&(mode, _)) => shared.sort.mode = mode,
            None => {
                shared.save_config(|config| config.folders_first = !config.folders_first);
            }
        }
    }
}

fn reverse(shared: &mut Shared) {
    shared.sort.direction = match shared.sort.direction {
        Direction::Ascending => Direction::Descending,
        Direction::Descending => Direction::Ascending,
    };
}

impl View for SortDialog {
    fn draw(&mut self, canvas: &mut Canvas) {
        let shared = canvas.shared;
        let arrow = match shared.sort.direction {
            Direction::Ascending => " ↑",
            Direction::Descending => " ↓",
        };
        let mut body: Vec<Line> = MODES
            .iter()
            .enumerate()
            .map(|(index, &(mode, label))| {
                let mut spans = sheet::item(label, index == self.cursor);
                if mode == shared.sort.mode {
                    let marker = Style::new().fg(theme::SELECTION_MARKER);
                    spans.push(Span::styled(arrow, marker));
                }
                Line::from(spans)
            })
            .collect();
        body.push(Line::styled("  ───", theme::dim()));
        let mut spans = sheet::item("Directories first", self.cursor == MODES.len());
        let state = if shared.config.folders_first {
            " yes"
        } else {
            " no"
        };
        spans.push(Span::styled(state, theme::dim()));
        body.push(Line::from(spans));

        let hints = [
            "j/k: navigate",
            "<enter>: select",
            "r: reverse",
            "esc: close",
        ];
        Sheet {
            title: "Sort".to_owned(),
            width: None,
            header: Vec::new(),
            body,
            footer: sheet::hints(&hints, usize::from(canvas.area.width.saturating_sub(6))),
            // The rule sits between the modes and the last row.
            focus: {
                let line = self.cursor + usize::from(self.cursor == MODES.len());
                line..line + 1
            },
            cursor: None,
        }
        .draw(canvas, &mut self.offset);
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        if held_ctrl(key).is_none() {
            return context.push(Action::Close);
        }
        if let Some(motion) = sheet::motion(key, &mut self.pending_g) {
            self.cursor = sheet::moved(self.cursor, MODES.len() + 1, motion, MODES.len() + 1);
            return;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | 's') => context.push(Action::Close),
            KeyCode::Char('r') => reverse(context.shared),
            KeyCode::Char(' ') => self.apply(context.shared),
            KeyCode::Enter => {
                self.apply(context.shared);
                if self.cursor < MODES.len() {
                    context.push(Action::Close);
                }
            }
            _ => {}
        }
    }
}
