use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::thread::{self, Builder};

use crate::engine::Stop;
use crate::engine::reason::failed;

// Kept open meanwhile, which must fit in a limit of 64 files.
const TOGETHER: usize = 32;
// A sync cannot be interrupted: a slow disk is never given more than this to write at once.
const MOST_UNSYNCED: u64 = 256 * 1024 * 1024;

// What was written, to a disk that may only say when asked that it could not hold it.
#[derive(Default)]
pub(super) struct Syncs {
    written: Vec<(File, PathBuf)>,
    // Syncing thousands of small files one by one takes minutes: past a few, the disk is synced.
    disk: Option<(File, PathBuf)>,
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
        if let Some((disk, _)) = &self.disk
            && is_same_disk(disk, &file)
        {
            return Ok(());
        }
        self.written.push((file, path.to_owned()));
        if self.written.len() < TOGETHER {
            return Ok(());
        }
        // The errors it reports are those since this file was opened, before all the others.
        let first = &self.written[0].0;
        if self.disk.is_none()
            && is_synced_whole(first)
            && self
                .written
                .iter()
                .all(|(file, _)| is_same_disk(first, file))
        {
            self.disk = self.written.drain(..).next();
            return Ok(());
        }
        self.finish()
    }

    pub fn finish(&mut self) -> Result<(), Stop> {
        self.unsynced = 0;
        if let Some((disk, path)) = &self.disk {
            let folder = path.parent().unwrap_or(path);
            sync_disk(disk).map_err(|error| failed(folder, &error))?;
        }
        let written = std::mem::take(&mut self.written);
        thread::scope(|threads| {
            let started: Vec<_> = written
                .iter()
                .map(|(file, path)| {
                    let work = move || sync(file).map_err(|error| failed(path, &error));
                    Builder::new()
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

// A network disk may hold back its errors from anything but a sync of the file itself.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[allow(clippy::unnecessary_cast)]
fn is_synced_whole(file: &File) -> bool {
    const LOCAL: [u32; 11] = [
        0xEF53,      // ext4
        0x5846_5342, // XFS
        0x9123_683E, // Btrfs
        0xF2F5_2010, // F2FS
        0x2FC1_2FC1, // ZFS
        0xCA45_1A4E, // bcachefs
        0x0102_1994, // tmpfs
        0x794C_7630, // overlayfs
        0x4D44,      // FAT
        0x2011_BAB0, // exFAT
        0x7366_746E, // NTFS
    ];

    rustix::fs::fstatfs(file).is_ok_and(|disk| LOCAL.contains(&(disk.f_type as u32)))
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn is_synced_whole(_: &File) -> bool {
    false
}

#[cfg(unix)]
fn is_same_disk(one: &File, other: &File) -> bool {
    use std::os::unix::fs::MetadataExt;

    let disk = |file: &File| file.metadata().map(|found| found.dev()).ok();
    disk(one).is_some_and(|one| disk(other) == Some(one))
}

#[cfg(not(unix))]
fn is_same_disk(_: &File, _: &File) -> bool {
    false
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn sync_disk(file: &File) -> io::Result<()> {
    Ok(rustix::fs::syncfs(file)?)
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn sync_disk(file: &File) -> io::Result<()> {
    sync(file)
}
