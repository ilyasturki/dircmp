mod release_notes;

use super::{Shared, View};
use crate::command::Command;
use release_notes::ReleaseNotes;

pub fn open(command: Command, _shared: &Shared) -> Option<Box<dyn View>> {
    match command {
        Command::OpenReleaseNotes => Some(Box::new(ReleaseNotes::default())),
        _ => None,
    }
}
