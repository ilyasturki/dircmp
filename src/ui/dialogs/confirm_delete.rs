use std::path::PathBuf;
use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet, Shown};
use crate::engine::Operation;
use crate::model::Kind;
use crate::settings::held_ctrl;
use crate::side::Side;
use crate::ui::shared::SLOW;
use crate::ui::{Action, Canvas, Context, Job, View, widgets};
use crate::{text, theme};

const IGNORED_NAMED: usize = 3;
const IGNORED_WIDTH: usize = 40;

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
    doing: Option<String>,
    search: Option<Job<Vec<PathBuf>>>,
    ignored: Vec<PathBuf>,
    // When to say the search is not over, and whether that was said.
    slow_from: Instant,
    slow: bool,
    cancel: bool,
    offset: usize,
    // As last drawn: nothing is confirmed unless the whole question is on screen.
    asked: bool,
    more_below: bool,
    buttons_shown: bool,
}

impl ConfirmDelete {
    /// `side` is the one that loses what `operation` removes, `search` what finds the ignored
    /// files it takes too.
    pub fn new(
        operation: Operation,
        asking: Asking,
        side: Side,
        doing: Option<String>,
        search: Option<Job<Vec<PathBuf>>>,
    ) -> Self {
        Self {
            operation,
            asking,
            side,
            doing,
            search,
            ignored: Vec::new(),
            slow_from: Instant::now() + SLOW,
            slow: false,
            cancel: true,
            offset: 0,
            asked: false,
            more_below: false,
            buttons_shown: false,
        }
    }

    fn confirm(&self, context: &mut Context) {
        context
            .shared
            .operate(self.operation.clone(), self.doing.clone());
        context.push(Action::Close);
    }

    fn paired_note(&self) -> Option<String> {
        let paired = self.operation.removes()?.paired.as_ref()?;
        let name = text::escape(&paired.to_string_lossy()).into_owned();
        Some(format!("It is paired with {name}, not with this line"))
    }

    fn ignored_note(&self) -> Option<String> {
        if self.ignored.is_empty() {
            return self.slow.then(|| "Looking for ignored files…".to_owned());
        }
        let named: Vec<String> = self
            .ignored
            .iter()
            .take(IGNORED_NAMED)
            .map(|path| {
                let path = text::escape(&path.to_string_lossy()).into_owned();
                text::ellipsize(&path, IGNORED_WIDTH).into_owned()
            })
            .collect();
        let mut note = format!("Ignored files go too: {}", named.join(", "));
        let others = self.ignored.len() - named.len();
        if others > 0 {
            note.push_str(&format!(" and {others} more"));
        }
        Some(note)
    }

    /// The question, the path and, when a folder takes files with it, how many.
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
        let (question, note) = if self.asking == Asking::Merge && removal.other_line {
            let spans = vec![
                "Copy over ".into(),
                name,
                " on ".into(),
                side,
                " panel?".into(),
            ];
            let note = (removal.files > 0).then(|| format!("{files} only in it will be deleted"));
            (spans, note)
        } else if self.asking == Asking::Merge {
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
            let note = folder.then(|| format!("{files} will go with it"));
            (spans, note)
        };
        let path = text::escape(&removal.path.to_string_lossy()).into_owned();
        Some((question, path, note))
    }
}

impl View for ConfirmDelete {
    fn poll(&mut self, _context: &mut Context) -> bool {
        let Some(search) = &self.search else {
            return false;
        };
        if let Some(ignored) = search.poll() {
            self.operation.announce_ignored(ignored.clone());
            self.ignored = ignored;
            self.search = None;
            self.slow = false;
            return true;
        }
        let late = !self.slow && Instant::now() >= self.slow_from;
        self.slow |= late;
        late
    }

    fn deadline(&self) -> Option<Instant> {
        (self.search.is_some() && !self.slow).then_some(self.slow_from)
    }

    fn draw(&mut self, canvas: &mut Canvas) {
        let Some((question, path, note)) = self.question() else {
            return;
        };
        let room = widgets::dialog_room(canvas.area);
        let columns = usize::from(room.width.saturating_sub(2)).max(1);
        let mut header = widgets::wrap(&question, columns, "");
        header.extend(
            self.paired_note()
                .into_iter()
                .chain(note)
                .chain(self.ignored_note())
                .flat_map(|note| widgets::wrap(&[note.into()], columns, "")),
        );

        let mut body: Vec<Line> = text::wrap(&path, columns, "")
            .into_iter()
            .map(|line| Line::styled(line, theme::dim()))
            .collect();
        // The gap before the buttons goes before either of them does.
        if header.len() + body.len() + 3 <= usize::from(room.height) {
            body.push(Line::default());
        }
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
        let behind = canvas.buffer.clone();
        let title = match self.operation.removes() {
            Some(removal) if self.asking == Asking::Merge && removal.other_line => "Copy",
            _ => "Delete",
        };
        let mut shown = sheet(title, header, body, self.offset).draw(canvas, &mut self.offset);
        self.asked = shown.whole_header;
        if !self.asked {
            *canvas.buffer = behind;
            self.offset = 0;
            let body = widgets::wrap(&["Terminal too small".into()], columns, "");
            shown = sheet(title, Vec::new(), body, 0).draw(canvas, &mut self.offset);
        }
        self.more_below = shown.below;
        self.buttons_shown = self.asked && !shown.below && shown.rows.height >= 2;
        mark_scroll(canvas, &shown);
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        // Esc typed fast before a key reaches us as that key with Alt: it must refuse.
        let Some(ctrl) = held_ctrl(key) else {
            return context.push(Action::Close);
        };
        if ctrl {
            return;
        }
        match key.code {
            KeyCode::Char('y') if self.asked => self.confirm(context),
            KeyCode::Esc | KeyCode::Char('n' | 'q') => context.push(Action::Close),
            KeyCode::Char('j') | KeyCode::Down => {
                self.offset += usize::from(self.more_below);
                self.cancel = true;
            }
            KeyCode::Char('k') | KeyCode::Up if self.cancel && self.buttons_shown => {
                self.cancel = false;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.offset = self.offset.saturating_sub(1);
                self.cancel = true;
            }
            KeyCode::Enter if self.cancel => context.push(Action::Close),
            KeyCode::Enter if self.asked => self.confirm(context),
            _ => {}
        }
    }
}

fn sheet(
    title: &str,
    header: Vec<Line<'static>>,
    body: Vec<Line<'static>>,
    offset: usize,
) -> Sheet {
    Sheet {
        title: title.to_owned(),
        width: None,
        header,
        focus: offset.min(body.len() - 1)..0,
        body,
        footer: Vec::new(),
        cursor: None,
    }
}

// In the margin beside the rows that scroll.
fn mark_scroll(canvas: &mut Canvas, shown: &Shown) {
    let x = shown.area.right();
    let top = shown.rows.y;
    let bottom = shown.rows.bottom().saturating_sub(1);
    for (mark, y, wanted) in [("↑", top, shown.above), ("↓", bottom, shown.below)] {
        if wanted && let Some(cell) = canvas.buffer.cell_mut((x, y)) {
            cell.set_symbol(mark);
        }
    }
}
