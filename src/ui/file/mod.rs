use std::path::PathBuf;

use ratatui::layout::Rect;
use ratatui::text::Line;

use super::{Action, Canvas, Context, Shared, View, dialogs, widgets};
use crate::command::Command;
use crate::model::NodeId;
use crate::settings::{FILE_HINTS, Mode};
use crate::side::{Side, Sides};
use crate::{text, theme};

#[derive(Clone, Debug)]
pub struct FilePair {
    pub paths: Sides<PathBuf>,
    pub node: Option<NodeId>,
}

pub struct FileScreen {
    pair: FilePair,
}

impl FileScreen {
    pub fn new(pair: FilePair) -> Self {
        Self { pair }
    }
}

impl View for FileScreen {
    fn mode(&self) -> Option<Mode> {
        Some(Mode::File)
    }

    fn covers_screen(&self) -> bool {
        true
    }

    fn draw(&mut self, canvas: &mut Canvas) {
        let shared = canvas.shared;
        let area = canvas.area;
        let bars = 1 + u16::from(shared.config.show_hints);
        let panels = Rect {
            height: area.height.saturating_sub(bars),
            ..area
        };
        for (side, panel) in Side::ALL.into_iter().zip(widgets::halves(panels)) {
            let title = self.pair.paths[side].to_string_lossy();
            let focused = canvas.on_top && shared.focus == side;
            widgets::panel(
                canvas.buffer,
                panel,
                &text::escape(&title),
                theme::border(focused),
            );
        }
        let line = |index| {
            Rect {
                y: area.y + panels.height + index,
                height: 1,
                ..area
            }
            .intersection(area)
        };
        let toast = text::escape(shared.toast().unwrap_or_default());
        if !line(0).is_empty() {
            widgets::between(canvas.buffer, line(0), &Line::default(), &toast);
        }
        if shared.config.show_hints && !line(1).is_empty() {
            widgets::hints(canvas.buffer, line(1), &shared.keymap, FILE_HINTS);
        }
    }

    fn command(&mut self, command: Command, context: &mut Context) {
        match command {
            Command::CloseFile => context.push(Action::Close),
            Command::FocusSide(side) => context.shared.focus = side,
            Command::SwitchPanel => context.shared.focus = context.shared.focus.other(),
            _ => {
                if let Some(dialog) = dialogs::open(command, context.shared) {
                    context.push(Action::Open(dialog));
                }
            }
        }
    }

    fn comparison_changed(&mut self, moved: &dyn Fn(NodeId) -> Option<NodeId>, _shared: &Shared) {
        self.pair.node = self.pair.node.and_then(moved);
    }
}
