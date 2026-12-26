use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs;
use std::hash::{DefaultHasher, Hasher};
use std::io::{self, BufRead, BufReader};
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
use crate::engine::{Stop, milliseconds};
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
    // Otherwise a file gets the date it was sent at, or none at all.
    keeps_dates: bool,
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
            keeps_dates: (answer["Precision"].as_u64())
                .is_some_and(|precision| precision < NOT_KEPT),
            has_hashes: (answer["Hashes"].as_array()).is_some_and(|hashes| !hashes.is_empty()),
            name: text("Name"),
            root: text("Root"),
        }
    }

    // Otherwise rclone takes what it read of a file for its content as long as the size is the same.
    pub fn shows_changes(&self) -> bool {
        self.keeps_dates || self.has_hashes
    }

    // Only while nothing is in rclone's queue: during an upload its notes may say that all was sent.
    pub fn has_sent_all(cache: &Path) -> bool {
        let mut folders = vec![cache.join("vfsMeta")];
        while let Some(folder) = folders.pop() {
            let items = match fs::read_dir(&folder) {
                Ok(items) => items,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => return false,
            };
            for item in items {
                let Ok(item) = item else {
                    return false;
                };
                let path = item.path();
                if item.file_type().is_ok_and(|kind| kind.is_dir()) {
                    folders.push(path);
                } else if is_dirty(&path) != Some(false) {
                    return false;
                }
            }
        }
        true
    }

    // Where rclone keeps the files of this remote.
    pub fn held(&self, cache: &Path) -> PathBuf {
        let remote = cache.join("vfs").join(&self.name);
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
    // The content each file was sent with, by its path and the date it was seen with then.
    contents: Mutex<HashMap<(PathBuf, i64), u64>>,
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
            contents: Mutex::default(),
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

    pub fn has_sent(&self) -> bool {
        !lock(&self.sent).is_empty()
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
        // rclone forgets a folder holding an unsent file, and those above, only if given one of its files.
        let mut files = serde_json::Map::new();
        {
            let mut sent = lock(&self.sent);
            sent.extend(queued.unwrap_or_default());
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

    fn remember_contents(&self, path: &Path) {
        let mut pending = vec![path.to_owned()];
        let mut files = Vec::new();
        while let Some(path) = pending.pop() {
            let Ok(found) = fs::symlink_metadata(&path) else {
                continue;
            };
            if found.is_dir() {
                let items = fs::read_dir(&path).into_iter().flatten().flatten();
                pending.extend(items.map(|item| item.path()));
            } else if found.is_file()
                && let Ok(modified) = found.modified()
            {
                files.push((path, milliseconds(modified)));
            }
        }
        // Dates are all read first: an upload may change one while other files are read.
        for (path, modified) in files {
            if let Ok(content) = digest(&path) {
                lock(&self.contents).insert((path, modified), content);
            }
        }
    }

    fn holds_what_was_sent(&self, path: &Path, shown: i64) -> bool {
        let sent = lock(&self.contents).get(&(path.to_owned(), shown)).copied();
        sent.is_some_and(|sent| digest(path).is_ok_and(|now| now == sent))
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

// Only a remote can leave a file operation without an answer.
pub(crate) fn is_any_open() -> bool {
    !lock(&OPEN).is_empty()
}

pub(crate) fn is_remote(path: &Path) -> bool {
    find(path).is_some()
}

// To show: as the user typed the remote, not where it is mounted.
pub(crate) fn name(path: &Path) -> String {
    let Some(connection) = find(path) else {
        return text::name(path.as_os_str());
    };
    let mut typed = OsString::from(&connection.label);
    if let Some(below) = connection.below(path)
        && !below.as_os_str().is_empty()
    {
        if !connection.label.ends_with([':', '/']) {
            typed.push("/");
        }
        typed.push(below);
    }
    text::name(&typed)
}

pub(crate) fn mark_sent(path: &Path) {
    if let Some(connection) = find(path)
        && let Some(below) = connection.below(path)
    {
        lock(&connection.sent).insert(below.to_owned());
        if connection.server.keeps_dates {
            connection.remember_contents(path);
        }
    }
}

// Milliseconds. A server that keeps no given date sets its own on a file sent from here.
pub(crate) fn same_date(path: &Path, shown: i64, now: i64) -> bool {
    if shown == now {
        return true;
    }
    let Some(connection) = find(path) else {
        return false;
    };
    // Once a file is sent, rclone may show another date than before, even the replaced file's.
    if connection.server.keeps_dates {
        return connection.holds_what_was_sent(path, shown);
    }
    // rclone lists these to the second only.
    shown == now - now.rem_euclid(1_000)
        || connection.has_floating_dates.load(Ordering::Relaxed)
        || connection.below(path).is_some_and(|below| {
            let sent = lock(&connection.sent);
            below.ancestors().any(|above| sent.contains(above))
        })
}

// rclone gives the present time to a file whose date the server does not say.
pub(super) fn judge_dates(root: &Path, has_present_date: bool) {
    if let Some(connection) = find(root)
        && has_present_date
    {
        connection.has_floating_dates.store(true, Ordering::Relaxed);
    }
}

fn digest(path: &Path) -> io::Result<u64> {
    let mut file = BufReader::with_capacity(1 << 20, fs::File::open(path)?);
    let mut digest = DefaultHasher::new();
    loop {
        let read = file.fill_buf()?;
        if read.is_empty() {
            return Ok(digest.finish());
        }
        digest.write(read);
        let length = read.len();
        file.consume(length);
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
