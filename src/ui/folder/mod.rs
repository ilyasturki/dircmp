mod actions;
mod draw;
mod rows;
mod status;

use std::sync::Arc;

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::dialogs::{
    Asking, ComparisonDialog, ConfirmDelete, ContextMenu, FilterDialog, QuickIgnore, SortDialog,
};
use super::file::{FilePair, FileScreen};
use super::input::TextInput;
use super::{Action, Canvas, Context, Shared, View, dialogs};
use crate::command::{Anchor, Command, Motion, Page};
use crate::engine::Operation;
use crate::model::{Comparison, Direction, Filter, Kind, NodeId, Sort, Status};
use crate::settings::Mode;
use crate::side::{Side, Sides};
use crate::text;

use rows::{Listing, Rows};
use status::Details;

#[derive(Default)]
pub struct FolderScreen {
    rows: Rows,
    details: Details,
    search: Option<TextInput>,
    query: String,
    mark: Option<Mark>,
    // Inside the wider panel, as last drawn.
    columns: usize,
}

/// The one-sided entry waiting to be paired with one of the other side.
#[derive(Clone, Copy)]
struct Mark {
    id: NodeId,
    side: Side,
    kind: Kind,
}

// A longer name is cut in what the status bar says is running.
const DOING_NAME: usize = 40;

impl View for FolderScreen {
    fn mode(&self) -> Option<Mode> {
        self.search.is_none().then_some(Mode::Folder)
    }

    fn covers_screen(&self) -> bool {
        true
    }

    fn draw(&mut self, canvas: &mut Canvas) {
        self.draw_screen(canvas);
    }

    fn holds_keys(&self) -> bool {
        self.rows.awaits_jump()
    }

    fn poll(&mut self, context: &mut Context) -> bool {
        let listed = context.shared.comparison.as_ref();
        let mut changed = listed.is_some_and(|comparison| self.rows.poll(comparison));
        changed |= self.sync(context.shared);
        self.details.follow(self.rows.focused(), context.shared) || changed
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        let Some(input) = &mut self.search else {
            return;
        };
        match key.code {
            KeyCode::Enter => self.search = None,
            KeyCode::Esc => {
                self.search = None;
                self.query.clear();
            }
            _ => {
                if input.key(key) {
                    input.text().clone_into(&mut self.query);
                }
            }
        }
        self.sync(context.shared);
    }

    fn paste(&mut self, text: &str, context: &mut Context) {
        if let Some(input) = &mut self.search
            && input.paste(text)
        {
            input.text().clone_into(&mut self.query);
            self.sync(context.shared);
        }
    }

    fn comparison_changed(&mut self, moved: &dyn Fn(NodeId) -> Option<NodeId>, shared: &Shared) {
        if let Some(comparison) = &shared.comparison {
            self.rows.follow(moved, comparison);
            self.details.forget();
            self.mark = self
                .mark
                .and_then(|mark| {
                    Some(Mark {
                        id: moved(mark.id)?,
                        ..mark
                    })
                })
                .filter(|mark| comparison.status(mark.id) == Status::Only(mark.side));
        }
        self.sync(shared);
    }

    fn focus(&mut self, node: NodeId, shared: &Shared) -> bool {
        self.sync(shared);
        self.rows.focus(node)
    }

    fn go_to(&mut self, node: NodeId, shared: &mut Shared) {
        if self.focus(node, shared) {
            return;
        }
        shared.filter = Filter::All;
        self.query.clear();
        self.sync(shared);
        if let Some(comparison) = &shared.comparison {
            self.rows.focus_listed(node, comparison);
            let name = text::name(comparison.name(node, Side::Left));
            let slash = if comparison.is_folder(node) { "/" } else { "" };
            shared.show_toast(format!("Filter off: it hid {name}{slash}"));
        }
    }

    fn command(&mut self, command: Command, context: &mut Context) {
        self.sync(context.shared);
        let focused = self
            .rows
            .focused()
            .filter(|_| !context.shared.is_scanning() && context.shared.error.is_none());
        if let Some(why) = focused.and_then(|id| needs_exchange(command, id, context.shared)) {
            return context.shared.show_toast(why);
        }
        let shared = &mut *context.shared;
        if shared.third().is_some() && matches!(command, Command::SwapPanels | Command::MarkPair) {
            return shared.show_toast("Not with three folders: open two to do this");
        }
        match command {
            Command::Quit => context.push(Action::Quit),
            Command::FocusSide(side) => shared.focus = side,
            Command::SwitchPanel => shared.focus = shared.focus.other(),
            Command::SwapPanels => {
                self.mark = None;
                shared.focus = shared.focus.other();
                shared.swap_sides();
            }
            Command::ExchangeThird => {
                self.mark = None;
                shared.exchange();
            }
            Command::Refresh => shared.rescan(),
            Command::CopyTo(side) => self.copy(focused, side, context),
            Command::CopyFromFocused => self.copy(focused, shared.focus.other(), context),
            Command::Delete => {
                let operation = focused
                    .zip(shared.comparison.as_ref())
                    .and_then(|(id, comparison)| Operation::delete(comparison, id, shared.focus));
                let side = shared.focus;
                let doing = focused.and_then(|id| doing("Deleting", shared, id, side));
                ask_or_run(operation, Asking::Delete, side, doing, context);
            }
            Command::Undo => shared.undo(),
            Command::Redo => shared.redo(),
            Command::ToggleIgnore => {
                shared.ignore_on = !shared.ignore_on;
                shared.rescan();
            }
            Command::ToggleCompareDates => {
                if shared.save_config(|config| config.compare_dates = !config.compare_dates) {
                    let state = if shared.config.compare_dates {
                        "on"
                    } else {
                        "off"
                    };
                    shared.show_toast(format!("Compare dates: {state}"));
                }
            }
            Command::ToggleShowDates => {
                if shared.save_config(|config| config.show_dates = !config.show_dates) {
                    let state = match shared.config.show_dates {
                        false => "off",
                        true if draw::dates_fit(self.columns, shared) => "on",
                        true => "on, no room",
                    };
                    shared.show_toast(format!("Show dates: {state}"));
                }
            }
            Command::ToggleSortDirection => {
                shared.sort.direction = match shared.sort.direction {
                    Direction::Ascending => Direction::Descending,
                    Direction::Descending => Direction::Ascending,
                };
            }
            Command::OpenSearch => self.search = Some(TextInput::new(&self.query)),
            Command::ClearPairMark => self.mark = None,
            Command::Unpair if self.mark.is_some() => self.mark = None,
            Command::Unpair => {
                if let Some((id, comparison)) = focused.zip(shared.comparison.as_ref())
                    && comparison.is_paired(id)
                {
                    let pair = Sides::from_fn(|side| comparison.relative_path(id, side));
                    shared.operate(Operation::unpair(pair), None);
                }
            }
            Command::MarkPair => {
                if let Some(id) = focused {
                    self.mark_pair(id, context);
                }
            }
            Command::YankPath => {
                if let Some(id) = focused {
                    actions::yank(id, context);
                }
            }
            Command::OpenInEditor => {
                if let Some(id) = focused {
                    actions::edit(id, context);
                }
            }
            Command::OpenFilter => {
                let dialog = FilterDialog::new(shared.filter);
                context.push(Action::Open(Box::new(dialog)));
            }
            Command::OpenComparison => {
                if let Some(comparison) = &shared.comparison
                    && !shared.is_scanning()
                    && shared.error.is_none()
                {
                    let dialog = ComparisonDialog::new(comparison, &self.query, shared);
                    context.push(Action::Open(Box::new(dialog)));
                }
            }
            Command::OpenSort => {
                let dialog = SortDialog::new(shared.sort.mode);
                context.push(Action::Open(Box::new(dialog)));
            }
            Command::OpenContextMenu => {
                if let Some((id, comparison)) = focused.zip(shared.comparison.as_ref()) {
                    let menu = ContextMenu::new(comparison, id, shared.focus);
                    context.push(Action::Open(Box::new(menu)));
                }
            }
            Command::OpenQuickIgnore => {
                if let Some((id, comparison)) = focused.zip(shared.comparison.as_ref()) {
                    let side = if comparison.entry(id, Side::Left).is_some() {
                        Side::Left
                    } else {
                        Side::Right
                    };
                    let dialog = QuickIgnore::new(&comparison.relative_path(id, side));
                    context.push(Action::Open(Box::new(dialog)));
                }
            }
            _ => {
                if let Some(dialog) = dialogs::open(command, shared) {
                    context.push(Action::Open(dialog));
                } else if let Some(comparison) = &shared.comparison {
                    self.browse(command, comparison);
                    if matches!(command, Command::Enter | Command::OpenFile) {
                        self.enter(context);
                    }
                }
            }
        }
        self.sync(context.shared);
    }
}

impl FolderScreen {
    fn copy(&self, focused: Option<NodeId>, to: Side, context: &mut Context) {
        let Some((id, comparison)) = focused.zip(context.shared.comparison.as_ref()) else {
            return;
        };
        let operation = Operation::copy(comparison, id, to);
        let merges = comparison.is_folder(id)
            && operation
                .as_ref()
                .and_then(Operation::removes)
                .is_some_and(|removal| removal.kind == Kind::Folder);
        let asking = if merges {
            Asking::Merge
        } else {
            Asking::Replace
        };
        // Copying the side that misses the entry deletes the other one.
        let doing = if comparison.entry(id, to.other()).is_some() {
            doing("Copying", context.shared, id, to.other())
        } else {
            doing("Deleting", context.shared, id, to)
        };
        ask_or_run(operation, asking, to, doing, context);
    }

    /// Lists the rows again if a filter, a sort or the search changed.
    fn sync(&mut self, shared: &Shared) -> bool {
        self.rows.jobs.clone_from(&shared.jobs);
        let Some(comparison) = &shared.comparison else {
            return false;
        };
        let listing = Listing {
            filter: shared.filter,
            sort: Sort {
                folders_first: shared.config.folders_first,
                ..shared.sort
            },
            query: self.query.clone(),
        };
        let changed = *self.rows.listing() != listing;
        self.rows.show(listing, comparison);
        changed
    }

    fn mark_pair(&mut self, id: NodeId, context: &mut Context) {
        let Some(comparison) = &context.shared.comparison else {
            return;
        };
        let kind = comparison.kind(id);
        let Status::Only(side) = comparison.status(id) else {
            return;
        };
        if !matches!(kind, Kind::File | Kind::Folder) {
            return;
        }
        let mark = Mark { id, side, kind };
        let Some(other) = self.mark else {
            self.mark = Some(mark);
            return;
        };
        if other.id == id {
            self.mark = None;
            return;
        }
        if other.side == side || other.kind != kind {
            self.mark = Some(mark);
            return;
        }
        self.mark = None;
        if comparison.parent(id) != comparison.parent(other.id) {
            return;
        }
        if kind == Kind::Folder {
            let pair = Sides::from_fn(|at| {
                let id = if at == side { id } else { other.id };
                comparison.relative_path(id, at)
            });
            context.shared.operate(Operation::pair(pair), None);
        } else {
            let paths = Sides::from_fn(|at| {
                let id = if at == side { id } else { other.id };
                comparison.absolute_path(id, at)
            });
            context.push(Action::Open(Box::new(FileScreen::new(FilePair {
                paths,
                third: None,
                node: None,
            }))));
        }
    }

    fn browse(&mut self, command: Command, comparison: &Arc<Comparison>) {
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
            Command::ExpandAll => rows.expand_all(comparison),
            Command::JumpToChange(motion) => {
                rows.jump_to_change(motion == Motion::Down, comparison);
            }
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
        let third = context.shared.third().map(|root| {
            let inside = comparison.third_path(id);
            let inside = inside.unwrap_or_else(|| comparison.relative_path(id, Side::Left));
            root.path.join(inside)
        });
        if !actions::diff(id, context) {
            context.push(Action::Open(Box::new(FileScreen::new(FilePair {
                paths,
                third,
                node: Some(id),
            }))));
        }
    }
}

fn needs_exchange(command: Command, id: NodeId, shared: &Shared) -> Option<String> {
    let comparison = shared.comparison.as_ref()?;
    let copies = matches!(command, Command::CopyTo(_) | Command::CopyFromFocused);
    let is_only_third = comparison.is_only_third(id);
    let is_same = comparison.status(id) == Status::Identical && comparison.differences(id) > 0;
    let third = shared.short_name(shared.third()?);
    let key = shared.keymap.help_key("otherFolder");
    let opens = matches!(command, Command::Enter | Command::OpenFile) && !comparison.is_folder(id);
    let acts = copies
        || opens
        || matches!(
            command,
            Command::Delete | Command::MarkPair | Command::YankPath | Command::OpenInEditor
        );
    if is_only_third && acts {
        Some(format!(
            "Only in {third}: press {key} to show it on the right"
        ))
    } else if copies && is_same {
        shared.only_third_differs("otherFolder")
    } else {
        None
    }
}

/// Runs `operation`, once confirmed if `side` loses something by it.
fn doing(verb: &str, shared: &Shared, id: NodeId, side: Side) -> Option<String> {
    let comparison = shared.comparison.as_ref()?;
    let name = text::name(comparison.name(id, side));
    let slash = if comparison.is_folder(id) { "/" } else { "" };
    let name = text::ellipsize(&name, DOING_NAME);
    Some(format!("{verb} {name}{slash}…"))
}

fn ask_or_run(
    operation: Option<Operation>,
    asking: Asking,
    side: Side,
    doing: Option<String>,
    context: &mut Context,
) {
    match operation {
        Some(operation) if operation.removes().is_some() => {
            let search = context.shared.find_ignored(&operation);
            let dialog = ConfirmDelete::new(operation, asking, side, doing, search);
            context.push(Action::Open(Box::new(dialog)));
        }
        Some(operation) => {
            context.shared.operate(operation, doing);
        }
        None => {}
    }
}
