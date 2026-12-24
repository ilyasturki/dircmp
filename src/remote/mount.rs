use std::ffi::OsStr;
use std::sync::Arc;

use super::address;
use crate::model::Root;

#[cfg(unix)]
pub use unix::Mounts;

#[cfg(not(unix))]
#[derive(Default)]
pub struct Mounts {}

impl Mounts {
    pub fn root(&self, argument: &OsStr) -> Option<Result<Root, String>> {
        let spec = address::parse(argument)?;
        let label = argument.to_string_lossy().into_owned();
        Some(self.mount(&spec, &label).map(|(path, remote)| Root {
            path,
            label: Some(label),
            remote: Some(Arc::new(remote)),
        }))
    }

    #[cfg(not(unix))]
    fn mount(&self, _: &str, label: &str) -> Result<(std::path::PathBuf, super::Remote), String> {
        Err(format!(
            "Failed to mount {label}: not supported on this system"
        ))
    }

    #[cfg(not(unix))]
    pub fn leave_signals(&self) {}
}

#[cfg(unix)]
mod unix {
    use std::fs;
    use std::io;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
    use std::thread;
    use std::time::{Duration, Instant};

    use rustix::process::{Pid, Signal, kill_process};
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    use signal_hook::iterator::{Handle, Signals};

    use super::super::{Remote, Report, refusal, report};

    const MOUNT_LIMIT: Duration = Duration::from_secs(30);
    const UNMOUNT_LIMIT: Duration = Duration::from_secs(5);
    const POLL: Duration = Duration::from_millis(10);

    #[derive(Default)]
    pub struct Mounts {
        active: Arc<Mutex<Vec<Mount>>>,
        signals: OnceLock<Handle>,
    }

    struct Mount {
        point: PathBuf,
        rclone: Child,
        report: Option<Report>,
    }

    enum Progress {
        Ready,
        Waiting,
        Ended(String),
    }

    impl Mounts {
        pub(super) fn mount(&self, spec: &str, label: &str) -> Result<(PathBuf, Remote), String> {
            self.unmount_on_signals();
            let failed = |why: String| format!("Failed to mount {label}: {why}");
            let point = self.start(spec, label)?;
            eprintln!("Mounting {label}...");
            let remote = Remote::new(spec.to_owned());

            let started = Instant::now();
            loop {
                let progress = active(&self.active)
                    .iter_mut()
                    .find(|mount| mount.point == point)
                    .map_or(Progress::Waiting, Mount::progress);
                match progress {
                    Progress::Ready => return Ok((point, remote)),
                    Progress::Ended(why) => return Err(failed(why)),
                    Progress::Waiting if started.elapsed() > MOUNT_LIMIT => {
                        return Err(failed("Timed out waiting for rclone".to_owned()));
                    }
                    Progress::Waiting => thread::sleep(POLL),
                }
            }
        }

        // Locked from the folder's creation on, so that a signal finds all there is to remove.
        fn start(&self, spec: &str, label: &str) -> Result<PathBuf, String> {
            let mut mounts = active(&self.active);
            let point =
                create_point().map_err(|error| format!("Failed to mount {label}: {error}"))?;
            let mount = Mount::start(spec, point.clone()).map_err(|error| {
                let _ = fs::remove_dir(&point);
                refusal(&error)
            })?;
            mounts.push(mount);
            Ok(point)
        }

        pub fn leave_signals(&self) {
            if let Some(signals) = self.signals.get() {
                signals.close();
            }
        }

        fn unmount_on_signals(&self) {
            self.signals.get_or_init(|| {
                let mut signals = Signals::new([SIGHUP, SIGINT, SIGTERM])
                    .expect("these signals can all be caught");
                let handle = signals.handle();
                let mounts = Arc::clone(&self.active);
                thread::spawn(move || {
                    if let Some(signal) = signals.forever().next() {
                        let mut mounts = active(&mounts);
                        mounts.clear();
                        std::process::exit(128 + signal);
                    }
                });
                handle
            });
        }
    }

    impl Drop for Mounts {
        fn drop(&mut self) {
            active(&self.active).clear();
        }
    }

    fn active(mounts: &Mutex<Vec<Mount>>) -> MutexGuard<'_, Vec<Mount>> {
        mounts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    impl Mount {
        fn start(spec: &str, point: PathBuf) -> io::Result<Self> {
            let mut rclone = Command::new("rclone")
                // Any delay, and quitting right after a copy leaves it in rclone's cache.
                .args([
                    "mount",
                    "--vfs-cache-mode",
                    "full",
                    "--vfs-write-back",
                    "0s",
                ])
                .args(["--", spec])
                .arg(&point)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                // Ctrl+C in an editor opened from the app would unmount under it.
                .process_group(0)
                .spawn()?;
            Ok(Self {
                point,
                report: report(&mut rclone),
                rclone,
            })
        }

        fn progress(&mut self) -> Progress {
            if is_mounted(&self.point) {
                return Progress::Ready;
            }
            match self.rclone.try_wait() {
                Ok(None) => Progress::Waiting,
                Ok(Some(status)) => {
                    let said = self.report.take().and_then(|report| report.join().ok());
                    let how = match status.code() {
                        Some(code) => format!("rclone exited with code {code}."),
                        None => "rclone was killed.".to_owned(),
                    };
                    Progress::Ended(match said.filter(|said| !said.is_empty()) {
                        Some(said) => format!("{how}\n{said}"),
                        None => format!(
                            "{how} Check that the remote path is valid and credentials are configured."
                        ),
                    })
                }
                Err(error) => Progress::Ended(error.to_string()),
            }
        }

        fn has_ended(&mut self, limit: Duration) -> bool {
            let started = Instant::now();
            loop {
                match self.rclone.try_wait() {
                    Ok(None) if started.elapsed() < limit => thread::sleep(POLL),
                    Ok(None) => return false,
                    Ok(Some(_)) | Err(_) => return true,
                }
            }
        }
    }

    impl Drop for Mount {
        fn drop(&mut self) {
            let _ = kill_process(Pid::from_child(&self.rclone), Signal::TERM);
            if !self.has_ended(UNMOUNT_LIMIT) {
                unmount(&self.point);
                let _ = self.rclone.kill();
                let _ = self.rclone.wait();
            }
            if is_mounted(&self.point) {
                unmount(&self.point);
            }
            let _ = fs::remove_dir(&self.point);
        }
    }

    fn create_point() -> io::Result<PathBuf> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        loop {
            let count = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("dircmp-rclone-{}-{count}", std::process::id());
            let point = std::env::temp_dir().join(name);
            match fs::DirBuilder::new().mode(0o700).create(&point) {
                Ok(()) => return Ok(point),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    fn is_mounted(point: &Path) -> bool {
        let device = |path: &Path| fs::metadata(path).map(|found| found.dev());
        match (device(point), point.parent().map(device)) {
            (Ok(own), Some(Ok(around))) => own != around,
            // A mount whose rclone died answers "not connected".
            (Err(error), _) => error.kind() != io::ErrorKind::NotFound,
            _ => false,
        }
    }

    fn unmount(point: &Path) {
        for (tool, options) in [
            ("fusermount3", "-uz"),
            ("fusermount", "-uz"),
            ("umount", "-f"),
        ] {
            let done = Command::new(tool)
                .arg(options)
                .arg(point)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if done.is_ok_and(|status| status.success()) {
                return;
            }
        }
    }
}
