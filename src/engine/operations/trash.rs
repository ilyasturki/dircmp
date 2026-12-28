use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
#[cfg(unix)]
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::mpsc::Sender;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use super::files::{self, Stamp};
use super::location::Location;
use super::sync::Syncs;
use crate::engine::Stop;
use crate::engine::reason::failed;
use crate::remote::{self, Unsent};

// A session's mark: a later start keeps what a dead one left `busy`, or `kept` for a message.
const IDLE: &str = "idle";
const BUSY: &str = "busy";
const KEPT: &str = "kept";
// Written in that file once its session holds a lock on it.
#[cfg(unix)]
const LOCKED: &[u8] = b"locked";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    // Left by a session stopped in the middle of an operation.
    Interrupted(PathBuf),
    // What an operation of this one could not put back.
    Rescued(PathBuf),
    // Rescued there, and no longer to be taken back.
    Released(PathBuf),
}

pub(super) struct Trash {
    root: PathBuf,
    session: Option<Session>,
    slots: u64,
    operations: u64,
    rescued: Vec<PathBuf>,
    // What is in the recovered folders, as it got there.
    as_rescued: Vec<(PathBuf, Stamp)>,
    kept: Sender<Kept>,
}

struct Session {
    path: PathBuf,
    name: String,
    mark: &'static str,
    // Something a message named could not leave it.
    is_kept: bool,
    #[cfg(unix)]
    _lock: File,
}

// What was there before each change, for as long as a remote may not have received it.
pub(super) struct Replaced {
    session: Session,
    files: Vec<(PathBuf, PathBuf)>,
}

impl Replaced {
    // The answer is where the old versions of what was not sent are kept.
    pub fn settle(self, unsent: &[Unsent]) -> Option<PathBuf> {
        let Self {
            mut session,
            mut files,
        } = self;
        files.retain(|(path, held)| {
            held.starts_with(&session.path) && unsent.iter().any(|unsent| unsent.concerns(path))
        });
        if files.is_empty() && !session.is_kept {
            files::remove_own(&session.path);
            return None;
        }
        if !session.is_kept {
            for slot in names(&session.path).map(|name| session.path.join(name)) {
                if slot.is_dir() && !files.iter().any(|(_, held)| held.starts_with(&slot)) {
                    files::remove_own(&slot);
                }
            }
        }
        let _ = session.mark(KEPT);
        match files.as_slice() {
            [] => None,
            [(_, held)] => Some(held.clone()),
            _ => Some(session.path),
        }
    }
}

impl Session {
    fn mark(&mut self, mark: &'static str) -> io::Result<()> {
        if self.mark != mark {
            fs::rename(self.path.join(self.mark), self.path.join(mark))?;
            self.mark = mark;
        }
        Ok(())
    }
}

impl Trash {
    pub fn open(cache: &Path, kept: Sender<Kept>) -> Self {
        let root = cache.join("trash");
        for interrupted in purge_orphans(&root) {
            let _ = kept.send(Kept::Interrupted(interrupted));
        }
        Self {
            root,
            session: None,
            slots: 0,
            operations: 0,
            rescued: Vec::new(),
            as_rescued: Vec::new(),
            kept,
        }
    }

    // It may not exist yet.
    #[cfg(unix)]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn session(&mut self) -> Result<&mut Session, Stop> {
        let session = match self.session.take() {
            Some(session) => session,
            None => {
                let started = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis();
                let name = format!("{}-{started}-{}", std::process::id(), machine());
                let path = self.root.join(&name);
                let mark = create_private(&path)
                    .and_then(|()| File::create(path.join(IDLE)))
                    .map_err(|error| failed(&path, &error))?;
                #[cfg(unix)]
                claim(&mark);
                #[cfg(not(unix))]
                drop(mark);
                Session {
                    path,
                    name,
                    mark: IDLE,
                    is_kept: false,
                    #[cfg(unix)]
                    _lock: mark,
                }
            }
        };
        Ok(self.session.insert(session))
    }

    pub fn slot(&mut self, path: &Path) -> Result<PathBuf, Stop> {
        self.slots += 1;
        let number = self.slots.to_string();
        let slot = self.session()?.path.join(number);
        fs::create_dir(&slot).map_err(|error| failed(&slot, &error))?;
        Ok(slot.join(path.file_name().unwrap_or(path.as_os_str())))
    }

    // Until `end`, a death keeps the session. `takes`: it will hold something it does not yet.
    pub fn begin(&mut self, takes: bool) -> Result<(), Stop> {
        self.operations += 1;
        self.session.take_if(|session| !session.path.exists());
        if !takes && self.session.is_none() {
            return Ok(());
        }
        let session = self.session()?;
        let path = session.path.clone();
        session.mark(BUSY).map_err(|error| failed(&path, &error))
    }

    // The mark reaches the disk with what it is about, which leaves another one.
    pub fn sync_mark(&self, syncs: &mut Syncs) -> Result<(), Stop> {
        let Some(session) = &self.session else {
            return Ok(());
        };
        let mark = session.path.join(session.mark);
        for path in [&mark, &session.path, &self.root] {
            if let Ok(file) = File::open(path) {
                syncs.add(file, path)?;
            }
        }
        Ok(())
    }

    pub fn end(&mut self) {
        if let Some(session) = &mut self.session {
            // Left as busy, it is kept: the safe side.
            let _ = session.mark(if session.is_kept { KEPT } else { IDLE });
        }
    }

    // What a message named is there too, though no longer in the session.
    pub fn holds(&self, held: &Location) -> bool {
        held.path().starts_with(&self.root)
    }

    pub fn discard(&self, held: &Location) {
        if let Some(slot) = self.slot_of(&held.path()) {
            files::remove_own(slot);
        }
    }

    // None for what a message named, which stays.
    fn slot_of<'a>(&self, held: &'a Path) -> Option<&'a Path> {
        let session = self.session.as_ref()?;
        held.parent()
            .filter(|slot| slot.parent() == Some(&session.path))
    }

    // Moves it where quitting leaves it, for `explain` to name.
    pub fn rescue(&mut self, held: Location) -> Location {
        let stamp = held.stamp();
        if stamp == Ok(Stamp::Absent) {
            return held;
        }
        let path = held.path();
        let safe = match self.keep(&path) {
            Some(safe) => {
                self.as_rescued
                    .extend(stamp.ok().map(|stamp| (safe.clone(), stamp)));
                safe
            }
            None => path,
        };
        let _ = self.kept.send(Kept::Rescued(safe.clone()));
        self.rescued.push(safe.clone());
        Location::own(&safe)
    }

    fn keep(&mut self, held: &Path) -> Option<PathBuf> {
        let slot = self.slot_of(held)?;
        let folder = self.recovered()?;
        let session = self.session.as_mut()?;
        let safe = folder.join(slot.file_name()?);
        let moved = create_private(&folder).and_then(|()| fs::rename(slot, &safe));
        session.is_kept |= moved.is_err();
        moved.ok()?;
        Some(safe.join(held.file_name()?))
    }

    // Where what this operation rescues goes.
    fn recovered(&self) -> Option<PathBuf> {
        let session = self.session.as_ref()?;
        let name = format!("recovered-{}-{}", session.name, self.operations);
        Some(self.root.join(name))
    }

    // None if this operation rescued nothing.
    pub fn set_aside(&self) -> Option<PathBuf> {
        self.recovered().filter(|folder| folder.is_dir())
    }

    fn is_as_rescued(&self, held: &Location) -> bool {
        let path = held.path();
        self.as_rescued.iter().any(|(rescued, stamp)| {
            *rescued == path
                && held
                    .stamp()
                    .is_ok_and(|now| stamp.find_change(&now, &path).is_none())
        })
    }

    // After a successful retry, `held` is plain history again, unless the folder has anything else.
    pub fn release(&mut self, folder: &Path, held: &mut [&mut Location]) {
        let is_held = |path: PathBuf| held.iter().any(|held| held.path() == path);
        let mut slots = names(folder).map(|slot| folder.join(slot));
        let is_edited = held
            .iter()
            .any(|held| held.path().starts_with(folder) && !self.is_as_rescued(held));
        if is_edited || !slots.all(|slot| names(&slot).all(|name| is_held(slot.join(name)))) {
            return;
        }
        for held in held {
            let path = held.path();
            if !path.starts_with(folder) {
                continue;
            }
            let Ok(slot) = self.slot(&path) else {
                return;
            };
            let slot = Location::own(&slot);
            let (Ok(Some(from)), Ok(Some(to))) = (held.open(), slot.open()) else {
                return;
            };
            if files::rename(from.at(), to.at()).is_err() {
                return;
            }
            **held = slot;
        }
        for slot in names(folder) {
            let _ = fs::remove_dir(folder.join(slot));
        }
        if fs::remove_dir(folder).is_ok() {
            let _ = self.kept.send(Kept::Released(folder.to_owned()));
        }
    }

    // Marked busy: a death before the uploads are over keeps it.
    pub fn hand_over(&mut self, files: Vec<(PathBuf, PathBuf)>) -> Option<Replaced> {
        let mut session = self.session.take_if(|session| session.mark != BUSY)?;
        // One a message named stays where it said.
        if !session.is_kept {
            let _ = session.mark(BUSY);
        }
        Some(Replaced { session, files })
    }

    pub fn explain(&mut self, stop: Stop) -> Stop {
        let rescued = std::mem::take(&mut self.rescued);
        let folder = rescued
            .first()
            .and_then(|path| path.parent()?.parent())
            .filter(|folder| rescued.iter().all(|path| path.starts_with(folder)));
        let places = match (rescued.as_slice(), folder) {
            ([], _) => return stop,
            ([_, _, ..], Some(folder)) => remote::name(folder),
            (paths, _) => paths
                .iter()
                .map(|path| remote::name(path))
                .collect::<Vec<_>>()
                .join(", "),
        };
        Stop::Failed(format!("{stop}. What was there is in {places}"))
    }
}

impl Drop for Trash {
    fn drop(&mut self) {
        if let Some(session) = &self.session
            && session.mark == IDLE
        {
            files::remove_own(&session.path);
        }
    }
}

pub(crate) fn create_private(folder: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

pub(super) fn names(folder: &Path) -> impl Iterator<Item = OsString> {
    let items = fs::read_dir(folder).into_iter().flatten().flatten();
    items.map(|item| item.file_name())
}

// Names this machine in what it leaves in folders another may share.
pub(super) fn machine() -> &'static str {
    static MACHINE: LazyLock<String> = LazyLock::new(|| {
        // Some images share their id, some machines their name.
        let mut hash = Sha256::new_with_prefix(fs::read("/etc/machine-id").unwrap_or_default());
        hash.update(host());
        let hex = hash.finalize().into_iter().take(4);
        hex.map(|byte| format!("{byte:02x}")).collect()
    });
    &MACHINE
}

#[cfg(unix)]
fn host() -> Vec<u8> {
    // The network can rename a Mac, and two can have one name: its hardware tells them apart.
    #[cfg(target_os = "macos")]
    if let Ok(answer) = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
        && let Some(line) = String::from_utf8_lossy(&answer.stdout)
            .lines()
            .find(|line| line.contains("IOPlatformUUID"))
    {
        return line.into();
    }
    rustix::system::uname().nodename().to_bytes().to_vec()
}

#[cfg(not(unix))]
fn host() -> Vec<u8> {
    std::env::var_os("COMPUTERNAME")
        .unwrap_or_default()
        .into_encoded_bytes()
}

// The answer is what was kept, of sessions stopped in the middle of an operation.
fn purge_orphans(root: &Path) -> Vec<PathBuf> {
    let mut interrupted = Vec::new();
    for name in names(root) {
        let owner = name.to_str().and_then(|name| {
            let mut parts = name.split('-');
            let (process, started) = (parts.next()?, parts.next()?);
            // The locks of a shared folder may not reach the machine that holds them.
            if parts.next().is_some_and(|maker| maker != machine()) {
                return None;
            }
            started.parse::<u64>().ok()?;
            process.parse::<i32>().ok()
        });
        let session = root.join(&name);
        if !owner.is_some_and(|process| has_died(process, &session)) || session.join(KEPT).exists()
        {
            continue;
        }
        let holds_something =
            || names(&session).any(|slot| names(&session.join(slot)).next().is_some());
        if !session.join(BUSY).exists() || !holds_something() {
            files::remove_own(&session);
            continue;
        }
        let mut recovered = OsString::from("recovered-");
        recovered.push(&name);
        let recovered = root.join(recovered);
        match fs::rename(&session, &recovered) {
            Ok(()) => {
                let _ = fs::remove_file(recovered.join(BUSY));
                interrupted.push(recovered);
            }
            // Another start may have been first.
            Err(_) if !session.exists() => {}
            Err(_) => interrupted.push(session),
        }
    }
    interrupted
}

// The lock goes with the process that took it, whose number may since be another program's.
#[cfg(unix)]
fn claim(mut mark: &File) {
    use rustix::fs::{FlockOperation, flock};

    if flock(mark, FlockOperation::NonBlockingLockExclusive).is_ok() {
        let _ = mark.write_all(LOCKED);
    }
}

#[cfg(unix)]
fn has_died(process: i32, session: &Path) -> bool {
    use rustix::fs::{FlockOperation, flock};

    let mark = [IDLE, BUSY, KEPT]
        .iter()
        .find_map(|mark| File::open(session.join(mark)).ok());
    if let Some(mut mark) = mark {
        let mut said = Vec::new();
        if mark.read_to_end(&mut said).is_ok() && said == LOCKED {
            return flock(&mark, FlockOperation::NonBlockingLockShared).is_ok();
        }
    }
    is_orphan(process, session)
}

#[cfg(not(unix))]
fn has_died(process: i32, session: &Path) -> bool {
    is_orphan(process, session)
}

#[cfg(unix)]
pub(super) fn is_orphan(process: i32, _session: &Path) -> bool {
    let Some(process) = rustix::process::Pid::from_raw(process) else {
        return false;
    };
    process == rustix::process::getpid()
        || rustix::process::test_kill_process(process) == Err(rustix::io::Errno::SRCH)
}

#[cfg(not(unix))]
pub(super) fn is_orphan(_process: i32, session: &Path) -> bool {
    const LONGEST_SESSION: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);

    fs::metadata(session)
        .and_then(|found| found.modified())
        .is_ok_and(|time| time.elapsed().is_ok_and(|age| age > LONGEST_SESSION))
}
