use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::files;
use crate::engine::Stop;
use crate::engine::reason::failed;

#[derive(Debug)]
pub(super) struct Trash {
    root: PathBuf,
    session: Option<PathBuf>,
    slots: u64,
}

impl Trash {
    pub fn open(cache: &Path) -> Self {
        let root = cache.join("trash");
        purge_orphans(&root);
        Self {
            root,
            session: None,
            slots: 0,
        }
    }

    // The disk of the trash, which may not exist yet.
    #[cfg(unix)]
    pub fn device(&self) -> Option<u64> {
        let found = self
            .root
            .ancestors()
            .find_map(|folder| fs::metadata(folder).ok());
        found.map(|found| std::os::unix::fs::MetadataExt::dev(&found))
    }

    pub fn slot(&mut self, path: &Path) -> Result<PathBuf, Stop> {
        let session = match &self.session {
            Some(session) => session,
            None => {
                let started = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis();
                let session = self.root.join(format!("{}-{started}", std::process::id()));
                create_private(&session).map_err(|error| failed(&session, &error))?;
                self.session.insert(session)
            }
        };
        self.slots += 1;
        let slot = session.join(self.slots.to_string());
        fs::create_dir(&slot).map_err(|error| failed(&slot, &error))?;
        Ok(slot.join(path.file_name().unwrap_or(path.as_os_str())))
    }

    pub fn discard(held: &Path) {
        if let Some(slot) = held.parent() {
            files::remove_own(slot);
        }
    }

    pub fn rescue(&self, held: &Path) -> PathBuf {
        let safe = self
            .root
            .join(format!("recovered-{}-{}", std::process::id(), self.slots));
        match held.parent().map(|slot| fs::rename(slot, &safe)) {
            Some(Ok(())) => safe.join(held.file_name().unwrap_or_default()),
            _ => held.to_owned(),
        }
    }
}

impl Drop for Trash {
    fn drop(&mut self) {
        if let Some(session) = &self.session {
            files::remove_own(session);
        }
    }
}

pub(super) fn create_private(folder: &Path) -> io::Result<()> {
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

fn purge_orphans(root: &Path) {
    for name in names(root) {
        let owner = name.to_str().and_then(|name| {
            let (process, started) = name.split_once('-')?;
            started.parse::<u64>().ok()?;
            process.parse::<i32>().ok()
        });
        let session = root.join(name);
        if owner.is_some_and(|process| is_orphan(process, &session)) {
            files::remove_own(&session);
        }
    }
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
