use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value, json};

use super::mount::is_mounted;
use super::uploads::Uploads;
use crate::engine::Stop;
use crate::text;

// How long what a mount shows is trusted while a long operation goes on.
const OLD: Duration = Duration::from_secs(5);
// rclone never says that it is done with a signal.
const SIGNAL_HEARD: Duration = Duration::from_millis(100);
const FORGET_LIMIT: Duration = Duration::from_secs(30);

static OPEN: Mutex<Vec<Arc<Connection>>> = Mutex::new(Vec::new());

// What rclone says of the server.
#[derive(Default)]
pub(super) struct Server {
    // None: a file gets the date it was sent at, or none at all.
    precision_ms: Option<u64>,
    has_hashes: bool,
    name: String,
    root: String,
}

impl Server {
    pub fn ask(spec: &str, uploads: Option<&Uploads>) -> Self {
        let answer = match uploads {
            Some(uploads) => uploads
                .ask("operations/fsinfo", &json!({ "fs": spec }))
                .ok(),
            None => Command::new("rclone")
                .args(["backend", "features", "--", spec])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()
                .and_then(|answer| serde_json::from_slice(&answer.stdout).ok()),
        };
        let answer = answer.unwrap_or_default();
        // A hundred years, when dates are not kept.
        const NOT_KEPT: u64 = 100 * 365 * 24 * 3_600 * 1_000_000_000;
        let text = |name: &str| answer[name].as_str().unwrap_or_default().to_owned();
        Self {
            precision_ms: answer["Precision"]
                .as_u64()
                .filter(|&precision| precision < NOT_KEPT)
                .map(|precision| precision.div_ceil(1_000_000)),
            has_hashes: (answer["Hashes"].as_array()).is_some_and(|hashes| !hashes.is_empty()),
            name: text("Name"),
            root: text("Root"),
        }
    }

    // Otherwise rclone takes what it read of a file for its content as long as the size is the same.
    pub fn shows_changes(&self) -> bool {
        self.precision_ms.is_some() || self.has_hashes
    }

    // The files a dead rclone still holds. None: there is no telling.
    pub fn unsent(&self, cache: &Path) -> Option<Vec<PathBuf>> {
        if self.name.is_empty() {
            return None;
        }
        let notes = self.held(cache, "vfsMeta");
        let mut unsent = Vec::new();
        let mut folders = vec![notes.clone()];
        while let Some(folder) = folders.pop() {
            let items = match fs::read_dir(&folder) {
                Ok(items) => items,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => return None,
            };
            for item in items {
                let path = item.ok()?.path();
                if fs::symlink_metadata(&path).ok()?.is_dir() {
                    folders.push(path);
                } else if is_dirty(&path)?
                    && let Ok(below) = path.strip_prefix(&notes)
                {
                    unsent.push(below.to_owned());
                }
            }
        }
        unsent.sort();
        Some(unsent)
    }

    // Where rclone keeps the files of this remote, or its notes on each of them.
    pub fn held(&self, cache: &Path, what: &str) -> PathBuf {
        let remote = cache.join(what).join(&self.name);
        remote.join(self.root.trim_start_matches('/'))
    }
}

pub(super) struct Connection {
    label: String,
    point: PathBuf,
    uploads: Option<Uploads>,
    rclone: Pid,
    server: Server,
    has_floating_dates: AtomicBool,
    // Below the mount point, folders for all there is in them.
    sent: Mutex<BTreeSet<PathBuf>>,
    renewed: Mutex<Instant>,
}

impl Connection {
    pub fn open(
        label: String,
        point: PathBuf,
        uploads: Option<Uploads>,
        rclone: Pid,
        server: Server,
    ) -> Arc<Self> {
        let connection = Arc::new(Self {
            label,
            point,
            uploads,
            rclone,
            server,
            has_floating_dates: AtomicBool::new(false),
            sent: Mutex::default(),
            renewed: Mutex::new(Instant::now()),
        });
        lock(&OPEN).push(Arc::clone(&connection));
        connection
    }

    pub fn close(self: &Arc<Self>) {
        lock(&OPEN).retain(|open| !Arc::ptr_eq(open, self));
    }

    pub fn server(&self) -> &Server {
        &self.server
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    fn refuse_unmounted(&self) -> Result<(), Stop> {
        // Not even that is answered once rclone died.
        let answers = fs::metadata(&self.point).is_ok();
        match answers && is_mounted(&self.point) {
            true => Ok(()),
            false => Err(self.refused("is no longer mounted")),
        }
    }

    fn refused(&self, why: &str) -> Stop {
        Stop::Failed(format!("{} {why}", text::escape(&self.label)))
    }

    fn renew(&self, asked: &[&Path]) -> Result<(), Stop> {
        self.refuse_unmounted()?;
        let started = Instant::now();
        let Some(uploads) = &self.uploads else {
            let _ = kill_process(self.rclone, Signal::HUP);
            thread::sleep(SIGNAL_HEARD);
            *lock(&self.renewed) = started;
            return Ok(());
        };
        let queued = uploads.queued();
        // rclone keeps a folder that holds a file it has not sent, and all those above, unless told
        // to forget one of its files.
        let mut files = serde_json::Map::new();
        {
            let mut sent = lock(&self.sent);
            sent.extend(queued.into_iter().map(PathBuf::from));
            let below = asked.iter().filter_map(|path| self.below(path));
            let folders: BTreeSet<&Path> = sent
                .iter()
                .map(PathBuf::as_path)
                .chain(below)
                .flat_map(Path::ancestors)
                .collect();
            for (index, folder) in folders.iter().enumerate() {
                let file = folder.join("any").to_string_lossy().into_owned();
                files.insert(format!("file{index}"), Value::String(file));
            }
        }
        for what in [json!({}), Value::Object(files)] {
            let answer = uploads.ask_within(FORGET_LIMIT, "vfs/forget", &what);
            if !answer.is_ok_and(|answer| answer["forgotten"].is_array()) {
                self.refuse_unmounted()?;
                return Err(self.refused("does not answer"));
            }
        }
        *lock(&self.renewed) = started;
        Ok(())
    }

    fn below<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        path.strip_prefix(&self.point).ok()
    }
}

// To call before reading what another machine may have changed.
pub(crate) fn renew<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Result<(), Stop> {
    let paths: Vec<&Path> = paths.into_iter().collect();
    let open = lock(&OPEN).clone();
    open.iter()
        .filter(|connection| paths.iter().any(|path| connection.below(path).is_some()))
        .try_for_each(|connection| connection.renew(&paths))
}

// The answer is whether what was read before may no longer hold.
pub(crate) fn renew_if_old(path: &Path) -> Result<bool, Stop> {
    let Some(connection) = find(path) else {
        return Ok(false);
    };
    if lock(&connection.renewed).elapsed() < OLD {
        return connection.refuse_unmounted().map(|()| false);
    }
    connection.renew(&[path]).map(|()| true)
}

pub(crate) fn mark_sent(path: &Path) {
    if let Some(connection) = find(path)
        && let Some(below) = connection.below(path)
    {
        lock(&connection.sent).insert(below.to_owned());
    }
}

// In milliseconds. A server that does not keep the dates it is given sets another one to a file
// sent from here.
pub(crate) fn same_date(path: &Path, shown: i64, now: i64) -> bool {
    if shown == now {
        return true;
    }
    let Some(connection) = find(path) else {
        return false;
    };
    match connection.server.precision_ms {
        Some(precision) => shown.abs_diff(now) <= precision,
        None => {
            // rclone lists these to the second only.
            shown == now - now.rem_euclid(1_000)
                || connection.has_floating_dates.load(Ordering::Relaxed)
                || connection.below(path).is_some_and(|below| {
                    let sent = lock(&connection.sent);
                    below.ancestors().any(|above| sent.contains(above))
                })
        }
    }
}

// rclone gives the present time to a file whose date the server does not say.
pub(super) fn judge_dates(root: &Path, newest: i64, asked: i64) {
    if let Some(connection) = find(root)
        && newest >= asked
    {
        connection.has_floating_dates.store(true, Ordering::Relaxed);
    }
}

fn is_dirty(note: &Path) -> Option<bool> {
    let note: Value = serde_json::from_slice(&fs::read(note).ok()?).ok()?;
    note["Dirty"].as_bool()
}

fn find(path: &Path) -> Option<Arc<Connection>> {
    lock(&OPEN)
        .iter()
        .find(|connection| connection.below(path).is_some())
        .cloned()
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}
