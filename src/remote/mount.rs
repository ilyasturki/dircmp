use std::ffi::OsStr;
use std::sync::Arc;

use super::address;
use crate::model::Root;

#[cfg(unix)]
pub use unix::Mounts;
#[cfg(unix)]
pub(super) use unix::is_mounted;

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

    #[cfg(not(unix))]
    pub fn settle(&self) {}

    #[cfg(not(unix))]
    pub fn finish(&self, _: bool) -> Vec<super::Unsent> {
        Vec::new()
    }
}

#[cfg(unix)]
mod unix {
    use std::fs;
    use std::io;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use rustix::process::{Pid, Signal, kill_process};
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    use signal_hook::iterator::{Handle, Signals};

    use super::super::connection::{Connection, Server};
    use super::super::listing;
    use super::super::uploads::{State, Uploads};
    use super::super::{Remote, Report, Unsent, cause, refusal, report};
    use crate::settings::Paths;

    const MOUNT_LIMIT: Duration = Duration::from_secs(30);
    const UNMOUNT_LIMIT: Duration = Duration::from_secs(5);
    const INTERRUPTED_LIMIT: Duration = Duration::from_secs(5);
    // rclone waits 10 s, then 20 s, before it tries a failed upload again.
    const STALLED_LIMIT: Duration = Duration::from_secs(30);
    const END_LIMIT: Duration = Duration::from_millis(500);
    const QUIET_UPLOAD: Duration = Duration::from_secs(1);
    const POLL: Duration = Duration::from_millis(10);

    #[derive(Default)]
    pub struct Mounts {
        active: Arc<Mutex<Vec<Mount>>>,
        signals: OnceLock<Handle>,
        interrupted: Arc<AtomicBool>,
    }

    struct Mount {
        folder: PathBuf,
        point: PathBuf,
        // The local folder the remote is mounted over.
        covered: fs::File,
        cache: PathBuf,
        uploads: Option<Uploads>,
        connection: Option<Arc<Connection>>,
        rclone: Child,
        report: Option<Report>,
        interrupted: Arc<AtomicBool>,
        // Nothing is left for rclone to send.
        is_settled: bool,
        is_named_as_kept: bool,
    }

    #[derive(Clone, Copy)]
    struct Way {
        // Through the control socket, which tells what is still to send.
        queued: bool,
        // What was read of a file is kept, for the next time it is read.
        keeps_reads: bool,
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
            let mut way = Way {
                queued: true,
                keeps_reads: true,
            };
            let mut point = self.start(spec, label, way)?;
            eprintln!("Mounting {label}...");
            // Locked, so that a signal finds the listing this starts, or stops it from starting.
            let remote = {
                let _mounts = lock(&self.active);
                Remote::new(spec.to_owned(), label.to_owned())
            };

            let mut started = Instant::now();
            loop {
                let progress = lock(&self.active)
                    .iter_mut()
                    .find(|mount| mount.point == point)
                    .map_or(Progress::Waiting, Mount::progress);
                match progress {
                    Progress::Ready => {
                        let uploads = way.queued.then(|| Uploads::beside(&point));
                        let server = Server::ask(spec, uploads.as_ref());
                        if way.keeps_reads && !server.shows_changes() {
                            way.keeps_reads = false;
                            started = Instant::now();
                            point = self.start_again(spec, label, way, &point)?;
                            continue;
                        }
                        let mut mounts = lock(&self.active);
                        if let Some(mount) = mounts.iter_mut().find(|mount| mount.point == point) {
                            mount.connect(label, server);
                        }
                        return Ok((point, remote));
                    }
                    // An rclone from before 1.61 has no such socket.
                    Progress::Ended(why) if why.contains("start remote control") && way.queued => {
                        way.queued = false;
                        point = self.start_again(spec, label, way, &point)?;
                    }
                    Progress::Ended(why) => return Err(failed(why)),
                    Progress::Waiting if started.elapsed() > MOUNT_LIMIT => {
                        return Err(failed("Timed out waiting for rclone".to_owned()));
                    }
                    Progress::Waiting => thread::sleep(POLL),
                }
            }
        }

        fn start_again(
            &self,
            spec: &str,
            label: &str,
            way: Way,
            previous: &Path,
        ) -> Result<PathBuf, String> {
            lock(&self.active).retain(|mount| mount.point != previous);
            self.start(spec, label, way)
        }

        // Locked from the folder's creation on, so that a signal finds all there is to remove.
        fn start(&self, spec: &str, label: &str, way: Way) -> Result<PathBuf, String> {
            let mut mounts = lock(&self.active);
            let failed = |error: io::Error| format!("Failed to mount {label}: {error}");
            // A file to save is known by its real path.
            let folder = std::env::temp_dir()
                .canonicalize()
                .and_then(|temporary| create_folder(&temporary))
                .map_err(failed)?;
            let mount =
                Mount::start(spec, folder.clone(), way, &self.interrupted).map_err(|error| {
                    let _ = fs::remove_dir_all(&folder);
                    refusal(&error)
                })?;
            let point = mount.point.clone();
            mounts.push(mount);
            Ok(point)
        }

        pub fn leave_signals(&self) {
            if let Some(signals) = self.signals.get() {
                signals.close();
            }
        }

        // Waits for the uploads, not for long when `hurried`, or once a signal comes.
        pub fn finish(&self, hurried: bool) -> Vec<Unsent> {
            // Forgets a Ctrl+C meant for a program the app opened.
            self.interrupted.store(hurried, Ordering::SeqCst);
            let mounts = std::mem::take(&mut *lock(&self.active));
            listing::end_all();
            thread::scope(|threads| {
                let ending: Vec<_> = mounts
                    .into_iter()
                    .map(|mount| threads.spawn(|| mount.end()))
                    .collect();
                ending
                    .into_iter()
                    .filter_map(|mount| mount.join().ok().flatten())
                    .collect()
            })
        }

        // What was read since a signal may come from a mount being removed: never returns then.
        // The flag is set before the unmounting starts.
        pub fn settle(&self) {
            while self.interrupted.load(Ordering::SeqCst) {
                thread::park();
            }
        }

        fn unmount_on_signals(&self) {
            self.signals.get_or_init(|| {
                for signal in [SIGHUP, SIGINT, SIGTERM] {
                    signal_hook::flag::register(signal, Arc::clone(&self.interrupted))
                        .expect("these signals can all be caught");
                }
                let mut signals = Signals::new([SIGHUP, SIGINT, SIGTERM])
                    .expect("these signals can all be caught");
                let handle = signals.handle();
                let mounts = Arc::clone(&self.active);
                thread::spawn(move || {
                    if let Some(signal) = signals.forever().next() {
                        // Nothing is ever written before the app opens, and it handles its own.
                        let mut mounts = lock(&mounts);
                        end(&mut mounts, Mount::abandon);
                        std::process::exit(128 + signal);
                    }
                });
                handle
            });
        }
    }

    impl Drop for Mounts {
        fn drop(&mut self) {
            end(&mut lock(&self.active), drop);
        }
    }

    fn end(mounts: &mut Vec<Mount>, how: fn(Mount)) {
        listing::end_all();
        thread::scope(|threads| {
            for mount in mounts.drain(..) {
                threads.spawn(move || how(mount));
            }
        });
    }

    fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
        shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    impl Mount {
        fn start(
            spec: &str,
            folder: PathBuf,
            way: Way,
            interrupted: &Arc<AtomicBool>,
        ) -> io::Result<Self> {
            let point = folder.join("mount");
            fs::create_dir(&point)?;
            let covered = fs::File::open(&point)?;
            // A shared cache would resend what a past run gave up, even over a newer version.
            let cache = Paths::from_env().cache;
            fs::create_dir_all(&cache)?;
            let cache = create_folder(&cache)?;
            let uploads = way.queued.then(|| Uploads::beside(&point));
            let mut command = Command::new("rclone");
            command.args(["mount", "--vfs-cache-mode"]);
            command.arg(if way.keeps_reads { "full" } else { "writes" });
            // Otherwise the system goes on showing a file as it was for a second.
            command.args(["--attr-timeout", "0s"]);
            // Each retry slows the whole remote, up to 2 s a request: a file that grew cost 20 s.
            command.args(["--low-level-retries", "3", "--cache-dir"]);
            command.arg(&cache);
            match &uploads {
                Some(uploads) => command.args(uploads.options()),
                None => command.args(["--vfs-write-back", "0s"]),
            };
            let mut rclone = command
                .args(["--", spec])
                .arg(&point)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                // Ctrl+C in an editor opened from the app would unmount under it.
                .process_group(0)
                .spawn()
                .inspect_err(|_| drop(fs::remove_dir(&cache)))?;
            Ok(Self {
                folder,
                point,
                covered,
                cache,
                uploads,
                connection: None,
                report: report(&mut rclone),
                rclone,
                interrupted: Arc::clone(interrupted),
                is_settled: false,
                is_named_as_kept: false,
            })
        }

        fn connect(&mut self, label: &str, server: Server) {
            // Once the remote is gone, nothing can be written here in its place.
            let _ = (self.covered).set_permissions(fs::Permissions::from_mode(0o500));
            self.connection = Some(Connection::open(
                label.to_owned(),
                self.point.clone(),
                self.uploads.clone(),
                Pid::from_child(&self.rclone),
                server,
            ));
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
                        // What the last line says first, rclone's whole log after it.
                        Some(said) if cause(&said) == said => said,
                        Some(said) => format!("{}\n{said}", cause(&said)),
                        None => format!(
                            "{how} Check that the remote path is valid and credentials are configured."
                        ),
                    })
                }
                Err(error) => Progress::Ended(error.to_string()),
            }
        }

        fn end(mut self) -> Option<Unsent> {
            let files = self.finish();
            self.stop();
            self.is_settled = files.as_ref().is_some_and(Vec::is_empty);
            if self.is_settled {
                return None;
            }
            let connection = self.connection.as_ref()?;
            self.is_named_as_kept = true;
            let label = connection.label().to_owned();
            let aside = files.and_then(|files| {
                let aside = self.set_aside(&files, connection.server()).ok()?;
                Some((files, aside))
            });
            let (files, kept_in) = match aside {
                Some((files, aside)) => (Some(files), aside),
                None => (None, self.cache.clone()),
            };
            Some(Unsent {
                label,
                files,
                kept_in,
                point: self.point.clone(),
            })
        }

        // Out of what rclone only read.
        fn set_aside(&self, files: &[PathBuf], server: &Server) -> io::Result<PathBuf> {
            let held = server.held(&self.cache);
            let aside = self.cache.join("unsent");
            for file in files {
                let kept = aside.join(file);
                fs::create_dir_all(kept.parent().unwrap_or(&aside))?;
                fs::rename(held.join(file), kept)?;
            }
            for read in ["vfs", "vfsMeta"] {
                let _ = fs::remove_dir_all(self.cache.join(read));
            }
            Ok(aside)
        }

        fn abandon(mut self) {
            self.is_settled = true;
            self.stop();
        }

        // Waits for the uploads. The answer is the files left to send, None when there is no telling.
        fn finish(&mut self) -> Option<Vec<PathBuf>> {
            let connection = self.connection.clone()?;
            let left = match self.rclone.try_wait() {
                Ok(None) if self.uploads.is_some() => self.finish_uploads(),
                Ok(None) => self.finish_unasked(),
                Ok(Some(_)) | Err(_) => None,
            };
            left.or_else(|| (!connection.has_sent()).then(Vec::new))
        }

        fn finish_uploads(&self) -> Option<Vec<PathBuf>> {
            let uploads = self.uploads.as_ref()?;
            self.catch_up();
            let mut wait = Wait::new(&self.interrupted);
            // A file just closed may not be in the queue yet, but its note says it is to be sent.
            let has_sent_all = || Server::has_sent_all(&self.cache);
            let mut empty = 0;
            loop {
                let state = uploads.state()?;
                if state.pending > 0 {
                    uploads.hurry();
                }
                if state.pending == 0 && has_sent_all() {
                    empty += 1;
                } else {
                    empty = 0;
                }
                if empty == 2 {
                    return Some(Vec::new());
                }
                if !wait.goes_on(Some(state)) {
                    let queued = uploads.queued()?;
                    return (!queued.is_empty() || has_sent_all()).then_some(queued);
                }
            }
        }

        // Unmounted first, rclone finishes what it is writing, then ends by itself.
        fn finish_unasked(&mut self) -> Option<Vec<PathBuf>> {
            let point = self.point.clone();
            if within(UNMOUNT_LIMIT, move || unmount(&point, false)) != Some(true) {
                return None;
            }
            let mut wait = Wait::new(&self.interrupted);
            while matches!(self.rclone.try_wait(), Ok(None)) {
                if !wait.goes_on(None) {
                    return None;
                }
            }
            Server::has_sent_all(&self.cache).then(Vec::new)
        }

        // Requests are read in turn: once this one is answered, rclone knows of every file closed.
        fn catch_up(&self) {
            let point = self.point.clone();
            within(END_LIMIT, move || drop(fs::File::open(point)));
        }

        // Its end frees the reads it has not answered, which nothing else interrupts.
        fn stop(&mut self) {
            if self.has_ended(Duration::ZERO) {
                return;
            }
            let _ = kill_process(Pid::from_child(&self.rclone), Signal::TERM);
            if !self.has_ended(END_LIMIT) {
                let _ = self.rclone.kill();
                let _ = self.rclone.wait();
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
            if let Some(connection) = &self.connection {
                connection.close();
            }
            self.stop();
            if is_mounted(&self.point) {
                unmount(&self.point, true);
            }
            // Otherwise it may hold the only copy of a file.
            let has_sent =
                (self.connection.as_ref()).is_some_and(|connection| connection.has_sent());
            if self.is_settled || !(has_sent || self.is_named_as_kept) {
                let _ = fs::remove_dir_all(&self.cache);
            }
            // Never recursive: a folder still mounted is the remote itself.
            if fs::remove_dir(&self.point).is_ok() {
                let _ = fs::remove_dir_all(&self.folder);
            }
        }
    }

    struct Wait<'a> {
        interrupted: &'a AtomicBool,
        since: Option<Instant>,
        started: Instant,
        last: Option<(State, Instant)>,
        told: bool,
    }

    impl<'a> Wait<'a> {
        fn new(interrupted: &'a AtomicBool) -> Self {
            Self {
                interrupted,
                since: None,
                started: Instant::now(),
                last: None,
                told: false,
            }
        }

        // `state` is None when rclone does not tell how far it is.
        fn goes_on(&mut self, state: Option<State>) -> bool {
            if self.interrupted.load(Ordering::Relaxed)
                && self.since.get_or_insert_with(Instant::now).elapsed() > INTERRUPTED_LIMIT
            {
                return false;
            }
            match (state, self.last) {
                (Some(now), Some((last, since))) if now == last => {
                    if since.elapsed() > STALLED_LIMIT {
                        return false;
                    }
                }
                (now, _) => self.last = now.map(|now| (now, Instant::now())),
            }
            if !self.told
                && state.is_none_or(|state| state.pending > 0)
                && self.started.elapsed() > QUIET_UPLOAD
            {
                eprintln!("Waiting for rclone to finish uploading (Ctrl+C to give up)...");
                self.told = true;
            }
            thread::sleep(POLL);
            true
        }
    }

    // For what a stuck mount may never answer, the start of a program included.
    fn within<T: Send + 'static>(
        limit: Duration,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let (sender, answer) = mpsc::channel();
        thread::spawn(move || sender.send(work()));
        answer.recv_timeout(limit).ok()
    }

    fn create_folder(parent: &Path) -> io::Result<PathBuf> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        loop {
            let count = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("dircmp-rclone-{}-{count}", std::process::id());
            let point = parent.join(name);
            match fs::DirBuilder::new().mode(0o700).create(&point) {
                Ok(()) => return Ok(point),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    pub fn is_mounted(point: &Path) -> bool {
        let device = |path: &Path| fs::metadata(path).map(|found| found.dev());
        match (device(point), point.parent().map(device)) {
            (Ok(own), Some(Ok(around))) => own != around,
            // A mount whose rclone died answers "not connected".
            (Err(error), _) => error.kind() != io::ErrorKind::NotFound,
            _ => false,
        }
    }

    fn unmount(point: &Path, forced: bool) -> bool {
        let (fuse, system): (_, &[&str]) = match forced {
            true => ("-uz", &["-f"]),
            false => ("-u", &[]),
        };
        [
            ("fusermount3", [fuse].as_slice()),
            ("fusermount", &[fuse]),
            ("umount", system),
        ]
        .iter()
        .any(|(tool, options)| {
            let done = Command::new(tool)
                .args(*options)
                .arg(point)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            done.is_ok_and(|status| status.success())
        })
    }
}
