use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::engine::Operation;
use crate::model::Kind;
use crate::side::Side;
use crate::ui::{Action, Canvas, Context, View};
use crate::{text, theme};

/// What is being asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Asking {
    Delete,
    /// A folder copied onto a folder, which only loses what the source lacks.
    Merge,
    Replace,
}

pub struct ConfirmDelete {
    operation: Operation,
    asking: Asking,
    side: Side,
    cancel: bool,
    offset: usize,
}

impl ConfirmDelete {
    /// `side` is the one that loses what `operation` removes.
    pub fn new(operation: Operation, asking: Asking, side: Side) -> Self {
        Self {
            operation,
            asking,
            side,
            cancel: true,
            offset: 0,
        }
    }

    fn confirm(&self, context: &mut Context) {
        context.shared.operate(self.operation.clone());
        context.push(Action::Close);
    }

    /// The question and, when a copy takes files away, how many.
    fn question(&self) -> Option<(Vec<Span<'static>>, String, Option<String>)> {
        let removal = self.operation.removes()?;
        let name = removal.path.file_name().unwrap_or_default();
        let name = Span::styled(
            text::escape(&name.to_string_lossy()).into_owned(),
            Style::new()
                .fg(theme::ERROR_TEXT)
                .add_modifier(Modifier::BOLD),
        );
        let side = Span::styled(self.side.label(), Style::new().add_modifier(Modifier::BOLD));
        let files = match removal.files {
            1 => "1 file".to_owned(),
            count => format!("{count} files"),
        };
        let folder = removal.kind == Kind::Folder;
        let (question, note) = if self.asking == Asking::Merge {
            let lost = Span::styled(files, name.style);
            let name = Span::styled(name.content, Style::new().add_modifier(Modifier::BOLD));
            let spans = vec![
                "Delete ".into(),
                lost,
                " only in ".into(),
                name,
                " from ".into(),
                side,
                " panel?".into(),
            ];
            (spans, None)
        } else {
            let spans = vec![
                "Delete ".into(),
                name,
                " from ".into(),
                side,
                " panel?".into(),
            ];
            let note = (self.asking == Asking::Replace && folder)
                .then(|| format!("{files} will go with it"));
            (spans, note)
        };
        let path = text::escape(&removal.path.to_string_lossy()).into_owned();
        Some((question, path, note))
    }
}

impl View for ConfirmDelete {
    fn draw(&mut self, canvas: &mut Canvas) {
        let Some((question, path, note)) = self.question() else {
            return;
        };
        let room = usize::from(canvas.area.width.saturating_sub(8)).max(1);
        let mut body = vec![Line::from(question)];
        body.extend(
            text::wrap(&path, room, "")
                .into_iter()
                .map(|line| Line::styled(line, theme::dim())),
        );
        body.extend(note.map(Line::from));
        body.push(Line::default());
        for (label, color, chosen) in [
            (" Confirm (y) ", theme::BUTTON_CONFIRM, !self.cancel),
            (" Cancel (n) ", theme::BUTTON_CANCEL, self.cancel),
        ] {
            let style = if chosen {
                sheet::selected().fg(color)
            } else {
                theme::dim()
            };
            body.push(Line::from(Span::styled(label, style)).centered());
        }
        let focus = body.len() - 1 - usize::from(!self.cancel);
        Sheet {
            title: "Delete".to_owned(),
            width: None,
            header: Vec::new(),
            body,
            footer: Vec::new(),
            focus,
        }
        .draw(canvas, &mut self.offset);
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        match key.code {
            KeyCode::Char('y') => self.confirm(context),
            KeyCode::Esc | KeyCode::Char('n' | 'q') => context.push(Action::Close),
            KeyCode::Char('j') | KeyCode::Down => self.cancel = true,
            KeyCode::Char('k') | KeyCode::Up => self.cancel = false,
            KeyCode::Enter if self.cancel => context.push(Action::Close),
            KeyCode::Enter => self.confirm(context),
            _ => {}
        }
    }
}
