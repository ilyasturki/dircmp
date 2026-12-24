mod confirm_delete;
mod context_menu;
mod filter;
mod help;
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

pub use confirm_delete::{Asking, ConfirmDelete};
pub use context_menu::ContextMenu;
pub use filter::FilterDialog;
pub use quick_ignore::QuickIgnore;
pub use sort::SortDialog;

/// The dialogs any screen can open.
pub fn open(command: Command, shared: &Shared) -> Option<Box<dyn View>> {
    Some(match command {
        Command::OpenReleaseNotes => Box::new(release_notes::ReleaseNotes::default()),
        Command::OpenHelp => Box::new(help::Help::default()),
        Command::OpenKeybindings => Box::new(keybindings::Keybindings::new(Overrides::load(
            &shared.paths,
        ))),
        Command::OpenPreferences => Box::new(preferences::Preferences::default()),
        Command::OpenIgnore => Box::new(ignore::IgnoreDialog::default()),
        _ => return None,
    })
}
