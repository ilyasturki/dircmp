mod comparison;
mod confirm_delete;
mod context_menu;
mod filter;
mod history;
mod ignore;
mod keybindings;
mod preferences;
mod quick_ignore;
mod release_notes;
mod sheet;
mod sort;

use super::{Shared, View};
use crate::command::Command;
use crate::settings::Overrides;

pub use comparison::ComparisonDialog;
pub use confirm_delete::{Asking, ConfirmDelete};
pub use context_menu::ContextMenu;
pub use filter::FilterDialog;
pub use quick_ignore::QuickIgnore;
pub use sort::SortDialog;

/// The dialogs any screen can open.
pub fn open(command: Command, shared: &Shared) -> Option<Box<dyn View>> {
    Some(match command {
        Command::OpenReleaseNotes => Box::new(release_notes::ReleaseNotes::default()),
        Command::OpenHelp | Command::OpenKeybindings => Box::new(keybindings::Keybindings::new(
            Overrides::load(&shared.paths),
            command == Command::OpenHelp,
        )),
        Command::OpenPreferences => Box::new(preferences::Preferences::default()),
        Command::OpenHistory => Box::new(history::HistoryDialog::new(shared)),
        Command::OpenIgnore => Box::new(ignore::IgnoreDialog::default()),
        _ => return None,
    })
}
