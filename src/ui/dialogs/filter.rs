use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::model::Filter;
use crate::settings::held_ctrl;
use crate::side::Side;
use crate::theme;
use crate::ui::{Action, Canvas, Context, View};

pub struct FilterDialog {
    cursor: usize,
    offset: usize,
    pending_g: bool,
}

impl FilterDialog {
    pub fn new(current: Filter) -> Self {
        Self {
            cursor: Filter::ALL
                .iter()
                .position(|&filter| filter == current)
                .unwrap_or(0),
            offset: 0,
            pending_g: false,
        }
    }
}

fn title(filter: Filter) -> &'static str {
    match filter {
        Filter::All => "All",
        Filter::Different => "Different",
        Filter::Modified => "Modified",
        Filter::Only(Side::Left) => "Only left",
        Filter::Only(Side::Right) => "Only right",
        Filter::Same => "Same",
    }
}

impl View for FilterDialog {
    fn draw(&mut self, canvas: &mut Canvas) {
        let body = Filter::ALL
            .iter()
            .enumerate()
            .map(|(index, &filter)| {
                let mut spans = sheet::item(title(filter), index == self.cursor);
                if filter == canvas.shared.filter {
                    spans.push(Span::styled(" ✓", Style::new().fg(theme::SELECTION_MARKER)));
                }
                Line::from(spans)
            })
            .collect();
        let hints = [
            "j/k: navigate",
            "<enter>: select",
            "<space>: apply",
            "esc: close",
        ];
        Sheet {
            title: "Filter".to_owned(),
            width: None,
            header: Vec::new(),
            body,
            footer: sheet::hints(&hints, usize::from(canvas.area.width.saturating_sub(6))),
            focus: self.cursor..self.cursor + 1,
            cursor: None,
        }
        .draw(canvas, &mut self.offset);
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        if held_ctrl(key).is_none() {
            return context.push(Action::Close);
        }
        if let Some(motion) = sheet::motion(key, &mut self.pending_g) {
            self.cursor = sheet::moved(self.cursor, Filter::ALL.len(), motion, Filter::ALL.len());
            return;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | 'f') => context.push(Action::Close),
            KeyCode::Char(' ') => context.shared.filter = Filter::ALL[self.cursor],
            KeyCode::Enter => {
                context.shared.filter = Filter::ALL[self.cursor];
                context.push(Action::Close);
            }
            _ => {}
        }
    }
}
