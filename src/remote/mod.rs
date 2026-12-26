mod address;
#[cfg(unix)]
mod connection;
#[cfg(not(unix))]
#[path = "no_connection.rs"]
mod connection;
mod listing;
mod mount;
#[cfg(unix)]
mod uploads;

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Mutex, PoisonError};
use std::thread;

pub(crate) use connection::{
    is_any_open, is_remote, mark_sent, name, renew, renew_if_old, same_date,
};
pub use mount::Mounts;

use listing::Listing;

use crate::engine::{Matcher, Stop, Task};
use crate::model::{Kind, NewEntry, Tree};

/// What rclone was still to send to a remote when it was given up.
pub struct Unsent {
    pub label: String,
    /// None: rclone does not tell.
    pub files: Option<Vec<PathBuf>>,
    pub kept_in: PathBuf,
    pub(crate) point: PathBuf,
}

impl Unsent {
    pub(crate) fn concerns(&self, path: &Path) -> bool {
        path.strip_prefix(&self.point).is_ok_and(|below| {
            let files = self.files.as_ref();
            files.is_none_or(|files| files.iter().any(|file| file.starts_with(below)))
        })
    }
}

const MISSING: &str = "rclone is required for remote paths but was not found.\nInstall it from https://rclone.org/install/";

#[derive(Debug)]
pub struct Remote {
    spec: String,
    label: String,
    first_listing: Mutex<Option<Listing>>,
}

impl PartialEq for Remote {
    fn eq(&self, other: &Self) -> bool {
        self.spec == other.spec
    }
}

impl Eq for Remote {}

impl Remote {
    #[cfg(unix)]
    fn new(spec: String, label: String) -> Self {
        let first = Listing::start(&spec).ok();
        Self {
            spec,
            label,
            first_listing: Mutex::new(first),
        }
    }

    pub(crate) fn fill(&self, tree: &mut Tree, ignore: &Matcher, task: &Task) -> Result<(), Stop> {
        let first = self
            .first_listing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // Only the first listing is part of opening the folder.
        let opening = first.is_some();
        let listing = match first {
            Some(listing) => listing,
            None => Listing::start(&self.spec).map_err(|error| Stop::Failed(refusal(&error)))?,
        };
        let asked = listing.asked_ms;
        let mut folders = listing.wait(ignore, task).map_err(|stop| match stop {
            Stop::Failed(why) if opening => {
                Stop::Failed(format!("Failed to mount {}: {why}", self.label))
            }
            Stop::Failed(why) => Stop::Failed(format!("rclone could not list the files: {why}")),
            stop => stop,
        })?;
        // A date after the listing is a real one, in the future.
        let listed = asked..=jiff::Timestamp::now().as_millisecond();
        let mut files = (folders.values().flatten()).filter(|entry| entry.kind == Kind::File);
        let has_present_date = files.any(|entry| listed.contains(&entry.modified_ms));
        connection::judge_dates(&tree.root().path, has_present_date);
        let mut pending = vec![(Tree::ROOT, String::new())];
        while let Some((folder, path)) = pending.pop() {
            let children: Vec<NewEntry> = folders.remove(&path).unwrap_or_default();
            task.add_scanned(children.len() as u64);
            for id in tree.set_children(folder, children) {
                let name = tree.name(id).to_string_lossy();
                let below = match path.as_str() {
                    "" => name.into_owned(),
                    path => format!("{path}/{name}"),
                };
                if tree.kind(id) == Kind::Folder && folders.contains_key(&below) {
                    pending.push((id, below));
                }
            }
        }
        Ok(())
    }
}

fn refusal(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => MISSING.to_owned(),
        _ => format!("rclone failed to start: {error}"),
    }
}

// The cause in rclone's last line, without the date, the level and what wraps it, short enough to
// show beside an address at 100 columns.
fn cause(said: &str) -> &str {
    let mut cause = said.lines().last().unwrap_or_default();
    if cause.starts_with(|first: char| first.is_ascii_digit()) {
        cause = cause.split_once(": ").map_or(cause, |(_, rest)| rest);
    }
    // The quoted remote holds colons of its own.
    if cause.starts_with("Failed to create file system for ") {
        cause = cause.split_once("\": ").map_or(cause, |(_, rest)| rest);
    }
    if let Some((_, rest)) = cause.split_once("error in ListJSON: ") {
        cause = rest;
    }
    while cause.len() > 48 {
        let Some((_, rest)) = cause.split_once(": ") else {
            break;
        };
        cause = rest;
    }
    cause
}

type Report = thread::JoinHandle<String>;

// Read to the end: a full pipe would block rclone, and the reason it gave up comes last.
fn report(child: &mut Child) -> Option<Report> {
    const KEPT: usize = 4096;
    let mut errors = child.stderr.take()?;
    Some(thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buffer = [0; 1024];
        while let Ok(length @ 1..) = errors.read(&mut buffer) {
            kept.extend_from_slice(&buffer[..length]);
            kept.drain(..kept.len().saturating_sub(KEPT));
        }
        String::from_utf8_lossy(&kept).trim().to_owned()
    }))
}
