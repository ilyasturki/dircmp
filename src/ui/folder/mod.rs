mod draw;
mod rows;
mod status;

use std::process::Command as Program;

use super::file::{FilePair, FileScreen};
use super::{Action, Canvas, Context, Shared, View, dialogs};
use crate::command::{Anchor, Command, Motion, Page};
use crate::engine::Operation;
use crate::model::{Comparison, Kind, NodeId, Status};
use crate::settings::Mode;
use crate::side::{Side, Sides};

use rows::Rows;
use status::Details;

#[derive(Default)]
pub struct FolderScreen {
    rows: Rows,
    details: Details,
}

impl View for FolderScreen {
    fn mode(&self) -> Option<Mode> {
        Some(Mode::Folder)
    }

    fn covers_screen(&self) -> bool {
        true
    }

    fn draw(&mut self, canvas: &mut Canvas) {
        self.draw_screen(canvas);
    }

    fn poll(&mut self, context: &mut Context) -> bool {
        self.details.follow(self.rows.focused(), context.shared)
    }

    fn comparison_changed(&mut self, moved: &dyn Fn(NodeId) -> Option<NodeId>, shared: &Shared) {
        if let Some(comparison) = &shared.comparison {
            self.rows.sort.folders_first = shared.config.folders_first;
            self.rows.follow(moved, comparison);
            self.details.forget();
        }
    }

    fn command(&mut self, command: Command, context: &mut Context) {
        match command {
            Command::Quit => context.push(Action::Quit),
            Command::FocusSide(side) => context.shared.focus = side,
            Command::SwitchPanel => context.shared.focus = context.shared.focus.other(),
            Command::Refresh => context.shared.rescan(),
            Command::CopyTo(side) => self.copy(side, context.shared),
            Command::CopyFromFocused => self.copy(context.shared.focus.other(), context.shared),
            Command::Undo => context.shared.undo(),
            Command::Redo => context.shared.redo(),
            _ => {
                if let Some(dialog) = dialogs::open(command, context.shared) {
                    context.push(Action::Open(dialog));
                } else if let Some(comparison) = &context.shared.comparison {
                    self.browse(command, comparison);
                    if matches!(command, Command::Enter | Command::OpenFile) {
                        self.enter(context);
                    }
                }
            }
        }
    }
}

impl FolderScreen {
    fn copy(&self, to: Side, shared: &mut Shared) {
        let operation = self
            .rows
            .focused()
            .zip(shared.comparison.as_ref())
            .and_then(|(id, comparison)| Operation::copy(comparison, id, to));
        if let Some(operation) = operation.filter(|operation| operation.removes().is_none()) {
            shared.operate(operation);
        }
    }

    fn browse(&mut self, command: Command, comparison: &Comparison) {
        let rows = &mut self.rows;
        match command {
            Command::Move(motion) => rows.move_cursor(motion, 1),
            Command::Page(motion, Page::Half) => rows.move_cursor(motion, rows.height / 2),
            Command::Page(motion, Page::Full) => rows.move_cursor(motion, rows.height),
            Command::Scroll(motion) => rows.scroll(motion == Motion::Down),
            Command::PlaceCursor(Anchor::Top) => rows.place_cursor(0),
            Command::PlaceCursor(Anchor::Center) => rows.place_cursor(rows.height / 2),
            Command::PlaceCursor(Anchor::Bottom) => rows.place_cursor(rows.height - 1),
            Command::CollapseParent => rows.collapse_parent(comparison),
            Command::CollapseAll => rows.collapse_all(comparison),
            Command::ExpandAll => rows.expand_under(Comparison::ROOT, comparison),
            Command::ExpandFocused => {
                if let Some(id) = rows.focused() {
                    rows.expand_under(id, comparison);
                }
            }
            _ => {}
        }
    }

    fn enter(&mut self, context: &mut Context) {
        let Some(id) = self.rows.focused() else {
            return;
        };
        let Some(comparison) = &context.shared.comparison else {
            return;
        };
        if comparison.is_folder(id) {
            return self.rows.toggle(id, comparison);
        }
        if let Status::Only(side) = comparison.status(id) {
            if comparison.kind(id) == Kind::File {
                context
                    .shared
                    .show_toast(format!("File only exists on {}", side.label()));
            }
            return;
        }
        if comparison.kind(id) != Kind::File {
            return;
        }
        let paths = Sides::from_fn(|side| comparison.absolute_path(id, side));
        let command = context.shared.config.diff_command.as_deref();
        let mut words = command.unwrap_or_default().split_whitespace();
        context.push(match words.next() {
            Some(program) => {
                let mut program = Program::new(program);
                program.args(words).args(paths.iter().map(|(_, path)| path));
                Action::Run(program)
            }
            None => Action::Open(Box::new(FileScreen::new(FilePair {
                paths,
                node: Some(id),
            }))),
        });
    }
}
