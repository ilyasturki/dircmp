mod address;
mod listing;
mod mount;
#[cfg(unix)]
mod uploads;

use std::io::{self, Read};
use std::process::Child;
use std::sync::{Mutex, PoisonError};
use std::thread;

pub use mount::Mounts;

use listing::Listing;

use crate::engine::{Matcher, Stop, Task};
use crate::model::{Kind, NewEntry, Tree};

const MISSING: &str = "rclone is required for remote paths but was not found.\nInstall it from https://rclone.org/install/";

#[derive(Debug)]
pub struct Remote {
    spec: String,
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
    fn new(spec: String) -> Self {
        let first = Listing::start(&spec).ok();
        Self {
            spec,
            first_listing: Mutex::new(first),
        }
    }

    pub(crate) fn fill(&self, tree: &mut Tree, ignore: &Matcher, task: &Task) -> Result<(), Stop> {
        let first = self
            .first_listing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let listing = match first {
            Some(listing) => listing,
            None => Listing::start(&self.spec).map_err(|error| Stop::Failed(refusal(&error)))?,
        };
        let mut folders = listing.wait(ignore, task)?;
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
