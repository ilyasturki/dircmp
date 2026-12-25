use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::thread::{self, Builder};

use crate::engine::Stop;
use crate::engine::reason::failed;

// A sync cannot be interrupted: a slow disk is never given more than this to write at once.
const MOST_UNSYNCED: u64 = 256 * 1024 * 1024;

// What was written, to a disk that may only say when asked that it could not hold it.
// Each file is synced itself: syncing its disk would wait for what other programs wrote there.
#[derive(Default)]
pub(super) struct Syncs {
    written: Vec<(File, PathBuf)>,
    unsynced: u64,
}

impl Syncs {
    pub fn wrote(&mut self, file: &File, path: &Path, bytes: u64) -> Result<(), Stop> {
        self.unsynced += bytes;
        if self.unsynced < MOST_UNSYNCED {
            return Ok(());
        }
        sync(file).map_err(|error| failed(path, &error))?;
        self.finish()
    }

    pub fn add(&mut self, file: File, path: &Path) -> Result<(), Stop> {
        self.written.push((file, path.to_owned()));
        if self.written.len() < together() {
            return Ok(());
        }
        self.finish()
    }

    pub fn finish(&mut self) -> Result<(), Stop> {
        self.unsynced = 0;
        let written = std::mem::take(&mut self.written);
        thread::scope(|threads| {
            let started: Vec<_> = written
                .iter()
                .map(|(file, path)| {
                    let work = move || sync(file).map_err(|error| failed(path, &error));
                    Builder::new()
                        .stack_size(128 * 1024)
                        .spawn_scoped(threads, work)
                        .map_err(|_| work())
                })
                .collect();
            started
                .into_iter()
                .map(|thread| match thread {
                    Ok(thread) => thread
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                    Err(result) => result,
                })
                .fold(Ok(()), Result::and)
        })?;
        // `sync` leaves it in the drive's own memory there.
        #[cfg(target_vendor = "apple")]
        if let Some((file, _)) = written.last() {
            let _ = file.sync_all();
        }
        Ok(())
    }
}

// How many are synced at once: the more there are, the fewer times the disk is waited for.
// Each is kept open meanwhile, and up to three such lists live at once.
fn together() -> usize {
    const MOST: usize = 256;
    #[cfg(unix)]
    let open = rustix::process::getrlimit(rustix::process::Resource::Nofile).current;
    #[cfg(not(unix))]
    let open: Option<u64> = None;
    open.map_or(MOST, |open| (open / 4).clamp(1, MOST as u64) as usize)
}

pub(super) fn sync(file: &File) -> io::Result<()> {
    #[cfg(target_vendor = "apple")]
    let synced = rustix::fs::fsync(file).map_err(io::Error::from);
    #[cfg(not(target_vendor = "apple"))]
    let synced = file.sync_all();
    match synced {
        Err(error) if cannot_sync(&error) => Ok(()),
        synced => synced,
    }
}

#[cfg(unix)]
fn cannot_sync(error: &io::Error) -> bool {
    use rustix::io::Errno;

    [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP]
        .iter()
        .any(|refusal| error.raw_os_error() == Some(refusal.raw_os_error()))
}

#[cfg(not(unix))]
fn cannot_sync(error: &io::Error) -> bool {
    const INVALID_FUNCTION: i32 = 1;

    error.kind() == io::ErrorKind::Unsupported || error.raw_os_error() == Some(INVALID_FUNCTION)
}
