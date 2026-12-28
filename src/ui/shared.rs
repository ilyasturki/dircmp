use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::programs::{self, Copy};
use super::third::Third;
use super::{Job, Jobs};
use crate::engine::{
    self, Kept, Matcher, OldVersions, Operation, Operations, Outcome, Pair, Request, ScanOptions,
    Setting, Steps, Stop,
};
use crate::format::{self, DateFormat};
use crate::model::{Comparison, Filter, Kind, Margin, NodeId, Patch, Root, Scope, Sort, Stale};
use crate::remote;
use crate::settings::{Config, IgnorePatterns, Keymap, Overrides, PairFile, Paths, home};
use crate::side::{Side, Sides};
use crate::text;

const TOAST: Duration = Duration::from_secs(4);
// A copy or a delete that runs longer than this says so.
pub(super) const SLOW: Duration = Duration::from_millis(300);

// Answers with what to say once the clipboard has it.
type Yanked = Result<Option<String>, String>;
type Yank = (Arc<Vec<u8>>, Range<usize>, Option<String>);

#[derive(Clone, Debug)]
pub struct Launch {
    pub roots: Sides<Root>,
    pub third: Option<Root>,
    pub ignore: bool,
    pub extra_ignore: Vec<String>,
    pub follow_links: bool,
}

pub struct Shared {
    pub paths: Paths,
    pub config: Config,
    pub keymap: Keymap,
    /// What keybindings.json last held when it could be read.
    pub overrides: Overrides,
    pub dates: DateFormat,
    pub jobs: Jobs,
    pub focus: Side,
    pub filter: Filter,
    pub sort: Sort,
    pub ignore_on: bool,
    pub ignore: IgnorePatterns,
    pub pairs: Vec<Pair>,
    pub comparison: Option<Arc<Comparison>>,
    pub error: Option<String>,
    pub(super) roots: Sides<Arc<Root>>,
    pub(super) third: Option<Third>,
    pub(super) pair_file: PairFile,
    extra_ignore: Vec<String>,
    follow_links: bool,
    edited: bool,
    // Shown one after the other, once the first scan is done.
    notices: VecDeque<String>,
    // What to print when the app quits, with what was rescued, which a retry may give back.
    kept: Vec<(String, Option<PathBuf>)>,
    toast: Option<(String, Instant)>,
    toast_is_scan: bool,
    yanking: Option<Job<Yanked>>,
    // Not the job's own cancelling, which dropping it does: quitting leaves the program running.
    yank_stop: Arc<AtomicBool>,
    // The last one asked while another ran: started after it, so that it wins.
    yank_next: Option<Yank>,
    pub(super) scan: Option<Scan>,
    refresh: VecDeque<Job<Result<Patch, Stop>>>,
    operations: Operations,
    // What each operation not yet answered is doing, oldest first.
    doing: VecDeque<Option<String>>,
    busy_since: Option<Instant>,
    slow: bool,
    unsettled: Vec<Operation>,
    // Of remote files, until the app quits.
    copies: Vec<Copy>,
    disk_version: u64,
    // Why the last operation failed, if it did.
    refusal: Option<String>,
    quitting: bool,
}

pub(super) struct Scan {
    job: Job<Result<Comparison, Stop>>,
    started: Instant,
    announced: bool,
}

impl Shared {
    pub fn new(paths: Paths, launch: Launch) -> Self {
        let config = Config::load(&paths);
        let pair_file = PairFile::new(&paths, launch.roots.as_ref().map(Root::lasting_name));
        let notices = Overrides::unreadable(&paths)
            .map(|path| format!("Default keys are used. Cannot read: {}", path.display()))
            .into_iter()
            .collect();
        let overrides = Overrides::load(&paths);
        Self {
            keymap: Keymap::new(&overrides),
            overrides,
            notices,
            kept: Vec::new(),
            filter: Filter::default(),
            sort: Sort::default(),
            dates: DateFormat::new(config.date_locale.as_deref()),
            ignore: IgnorePatterns::load(&paths, &pair_file),
            jobs: Jobs::default(),
            focus: Side::Left,
            ignore_on: launch.ignore,
            pairs: Vec::new(),
            comparison: None,
            error: None,
            roots: launch.roots.map(Arc::new),
            third: launch.third.map(Third::new),
            pair_file,
            extra_ignore: launch.extra_ignore,
            follow_links: launch.follow_links,
            edited: false,
            toast: None,
            toast_is_scan: false,
            yanking: None,
            yank_stop: Arc::default(),
            yank_next: None,
            scan: None,
            refresh: VecDeque::new(),
            operations: Operations::start(paths.cache.clone(), &paths.data),
            doing: VecDeque::new(),
            busy_since: None,
            slow: false,
            unsettled: Vec::new(),
            copies: Vec::new(),
            disk_version: 0,
            refusal: None,
            quitting: false,
            paths,
            config,
        }
    }

    pub fn root(&self, side: Side) -> &Root {
        &self.roots[side]
    }

    pub fn title(&self, side: Side) -> String {
        let root = self.root(side);
        let shown = match (&root.label, root.path.strip_prefix(home())) {
            (Some(label), _) => label.clone(),
            (None, Ok(inside)) if inside.as_os_str().is_empty() => "~".to_owned(),
            (None, Ok(inside)) => format!("~/{}", inside.display()),
            (None, Err(_)) => root.path.display().to_string(),
        };
        text::escape(&shown).into_owned()
    }

    pub fn pair_file(&self) -> &PairFile {
        &self.pair_file
    }

    pub fn is_scanning(&self) -> bool {
        self.scan.is_some()
    }

    pub fn toast(&self) -> Option<&str> {
        self.toast.as_ref().map(|(message, _)| message.as_str())
    }

    pub fn toast_beyond_scan(&self) -> Option<&str> {
        self.toast().filter(|_| !self.toast_is_scan)
    }

    /// What has been running long enough to say so.
    pub fn activity(&self) -> Option<&str> {
        self.doing.front()?.as_deref().filter(|_| self.slow)
    }

    pub(super) fn announce(&mut self, now: Instant) -> bool {
        let due = self.busy_since.is_some_and(|since| now >= since + SLOW);
        due && !std::mem::replace(&mut self.slow, true)
    }

    fn start_doing(&mut self, doing: Option<String>) {
        if self.doing.is_empty() {
            // An older message would hide what is running.
            self.toast = None;
            self.busy_since = Some(Instant::now());
        }
        self.doing.push_back(doing);
    }

    pub fn show_toast(&mut self, message: impl Into<String>) {
        self.toast_is_scan = false;
        self.toast = Some((message.into(), Instant::now() + TOAST));
    }

    /// A file that cannot be read keeps the current keys.
    pub fn reload_keys(&mut self) {
        match Overrides::unreadable(&self.paths) {
            Some(path) => {
                let path = path.display();
                self.show_toast(format!("Current keys are kept. Cannot read: {path}"));
            }
            None => self.set_keys(Overrides::load(&self.paths)),
        }
    }

    pub fn set_keys(&mut self, overrides: Overrides) {
        self.keymap = Keymap::new(&overrides);
        self.overrides = overrides;
    }

    pub fn yank(&mut self, source: Arc<Vec<u8>>, range: Range<usize>, said: Option<String>) {
        let next = (source, range, said);
        match self.yanking {
            Some(_) => {
                self.yank_stop.store(true, Ordering::Relaxed);
                self.yank_next = Some(next);
            }
            None => self.start_yank(next),
        }
    }

    fn start_yank(&mut self, (source, range, said): Yank) {
        self.yank_stop = Arc::default();
        let stop = self.yank_stop.clone();
        self.yanking = Some(
            self.jobs
                .start(move |_| programs::clipboard(&source[range], &stop).map(|()| said)),
        );
    }

    /// The clipboard program gets all of the last copy before the app leaves, unless it takes too
    /// long. The answer is why it did not.
    pub(super) fn finish_yank(&mut self, most: Duration) -> Option<String> {
        let deadline = Instant::now() + most;
        loop {
            let job = self.yanking.take()?;
            let result = job.wait(deadline.saturating_duration_since(Instant::now()));
            match (self.yank_next.take(), result) {
                (Some(next), Some(_)) => self.start_yank(next),
                (None, Some(result)) => return result.err(),
                (_, None) => return Some("The copy to the clipboard did not finish".to_owned()),
            }
        }
    }

    pub(super) fn poll_yank(&mut self) -> bool {
        let Some(result) = self.yanking.as_ref().and_then(Job::poll) else {
            return false;
        };
        self.yanking = None;
        if let Some(next) = self.yank_next.take() {
            self.start_yank(next);
            return false;
        }
        match result {
            Ok(Some(message)) | Err(message) => self.show_toast(message),
            Ok(None) => {}
        }
        true
    }

    pub fn rescan(&mut self) {
        self.scan_again(true);
    }

    pub(super) fn scan_again(&mut self, announced: bool) {
        self.ignore = IgnorePatterns::load(&self.paths, &self.pair_file);
        self.refresh.clear();
        self.error = None;
        let request = self.request();
        let beside = self.start_third_again();
        let job = self.jobs.start(move |task| {
            let comparison = engine::run(&request, task)?;
            Ok(match beside {
                Some(beside) => Margin::around(Arc::new(comparison), beside, Stale::All),
                None => comparison,
            })
        });
        self.scan = Some(Scan {
            job,
            started: Instant::now(),
            announced,
        });
    }

    pub fn refresh(&mut self, id: NodeId) {
        let scope = self
            .comparison
            .as_ref()
            .and_then(|comparison| comparison.scope(id));
        let Some(scope) = scope else {
            return self.rescan();
        };
        self.refresh_scope(scope);
    }

    fn refresh_scope(&mut self, mut scope: Scope) {
        if self.third.is_some() {
            return self.refresh_with_third(scope);
        }
        if let Some(comparison) = &self.comparison {
            let linked: Vec<Sides<OsString>> = self
                .pairs
                .iter()
                .filter_map(pair_scope)
                .filter(|pair| pair.parent == scope.parent)
                .filter_map(|pair| {
                    let [left, right] = <[OsString; 2]>::try_from(pair.names).ok()?;
                    Some(Sides::new(left, right))
                })
                .collect();
            comparison.widen(&mut scope, &linked);
        }
        let request = self.request();
        self.refresh.push_back(
            self.jobs
                .start(move |task| engine::refresh(&request, scope, task)),
        );
    }

    /// `doing` is what the status bar says if it takes a while. False: the same one is not settled yet.
    pub fn operate(&mut self, operation: Operation, doing: Option<String>) -> bool {
        if self.unsettled.contains(&operation) {
            return false;
        }
        self.unsettled.push(operation.outline());
        let setting = Setting {
            ignore: self.matcher(),
            pairs: self.pairs.clone(),
        };
        self.start_doing(doing);
        self.operations.run(operation, setting);
        true
    }

    /// Looks, off this thread, for the ignored files that deleting would take with them.
    pub fn find_ignored(&self, operation: &Operation) -> Option<Job<Vec<PathBuf>>> {
        let folder = operation.removes()?.kind == Kind::Folder;
        (folder && self.ignore_on).then(|| {
            let setting = Setting {
                ignore: self.matcher(),
                pairs: Vec::new(),
            };
            let operation = operation.clone();
            self.jobs
                .start(move |task| operation.find_ignored(&setting, task))
        })
    }

    pub fn undo(&mut self) {
        if self.quitting {
            return;
        }
        self.unsettled.clear();
        self.start_doing(Some("Undoing…".to_owned()));
        self.operations.undo();
    }

    pub fn redo(&mut self) {
        if self.quitting {
            return;
        }
        self.unsettled.clear();
        self.start_doing(Some("Redoing…".to_owned()));
        self.operations.redo();
    }

    pub fn steps(&self) -> &Steps {
        self.operations.steps()
    }

    pub fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    pub fn disk_version(&self) -> u64 {
        self.disk_version
    }

    pub fn is_operating(&self) -> bool {
        self.operations.are_pending()
    }

    pub fn swap_sides(&mut self) {
        let restart = self.is_scanning() || !self.refresh.is_empty();
        self.roots.swap();
        self.pairs.iter_mut().for_each(Pair::swap);
        self.operations.swap_sides();
        if let Some(comparison) = &mut self.comparison {
            Arc::make_mut(comparison).swap_sides();
            self.edited = true;
        }
        if restart {
            self.rescan();
        }
    }

    /// False: it could not be written, which a message says.
    pub fn save_config(&mut self, change: impl FnOnce(&mut Config)) -> bool {
        let before = self.config.clone();
        change(&mut self.config);
        self.dates = DateFormat::new(self.config.date_locale.as_deref());
        let redated = before.compare_dates != self.config.compare_dates;
        if before.compare_contents != self.config.compare_contents
            || redated && self.third.is_some()
        {
            self.rescan();
        } else if redated && let Some(comparison) = &mut self.comparison {
            Arc::make_mut(comparison).set_compare_dates(self.config.compare_dates);
        }
        self.edited = true;
        let saved = self.config.save(&before, &self.paths);
        if let Err(error) = &saved {
            self.show_toast(format!("Failed to save preferences: {error}"));
            // "Scanned in" would take the message's place.
            if let Some(scan) = &mut self.scan {
                scan.announced = false;
            }
        }
        saved.is_ok()
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.toast.as_ref().map(|(_, end)| *end)
    }

    pub(super) fn expire_toast(&mut self, now: Instant) -> bool {
        let expired = self.toast.take_if(|(_, end)| *end <= now).is_some();
        if expired {
            self.show_notice();
        }
        expired
    }

    fn show_notice(&mut self) {
        if !self.is_scanning()
            && self.toast_beyond_scan().is_none()
            && let Some(message) = self.notices.pop_front()
        {
            self.show_toast(message);
        }
    }

    fn poll_kept(&mut self) -> bool {
        let before = self.kept.len();
        while let Some(kept) = self.operations.poll_kept() {
            match kept {
                Kept::Interrupted(path) => {
                    let path = text::name(path.as_os_str());
                    let message = format!("Recovered from an interrupted session: {path}");
                    self.notices.push_back(message.clone());
                    self.kept.push((message, None));
                }
                Kept::Rescued(path) => {
                    let name = remote::name(&path);
                    let message = format!("Kept from an operation that failed: {name}");
                    self.kept.push((message, Some(path)));
                }
                Kept::Released(folder) => {
                    let is_there = |path: &Option<PathBuf>| {
                        path.as_ref().is_none_or(|path| !path.starts_with(&folder))
                    };
                    self.kept.retain(|(_, rescued)| is_there(rescued));
                }
            }
        }
        let found = self.kept.len() > before;
        if found {
            self.show_notice();
        }
        found
    }

    pub(super) fn is_opening_trash(&self) -> bool {
        !self.operations.is_open()
    }

    /// What the trash keeps for the user, then what was not sent to a remote.
    pub(super) fn finish_operations(&mut self) -> (Vec<String>, Vec<String>, Option<OldVersions>) {
        let (finished, old_versions) = self.operations.finish();
        let unfinished = (!finished)
            .then(|| "The last file operation was not finished, the server did not answer".into());
        self.poll_kept();
        let kept = (self.kept.drain(..))
            .filter(|(_, rescued)| !rescued.as_deref().is_some_and(is_given_back))
            .map(|(message, _)| message)
            .collect();
        let copies = self.copies.drain(..).filter_map(Copy::finish);
        (kept, copies.chain(unfinished).collect(), old_versions)
    }

    // False: nothing was saved.
    pub(super) fn send_edited(&mut self, copies: Vec<Copy>) -> bool {
        let mut sent = false;
        for copy in copies {
            if let Some(operation) = copy.send() {
                sent |= self.operate(operation, Some("Sending what was edited…".to_owned()));
            }
            self.copies.push(copy);
        }
        sent
    }

    /// What runs is finished, but no further undo or redo starts.
    pub(super) fn start_quitting(&mut self) {
        self.quitting = true;
    }

    pub(super) fn cancel_operations(&self) {
        self.operations.cancel();
    }

    pub(super) fn poll_comparison(&mut self) -> Option<Change> {
        let mut finished = self.poll_kept();
        while let Some(outcome) = self.operations.poll() {
            self.finish(outcome);
            finished = true;
        }
        let change = self.poll_scan();
        self.start_step();
        if !self.is_operating()
            && !self.is_scanning()
            && self.refresh.is_empty()
            && !self.is_working_on_third()
        {
            self.unsettled.clear();
        }
        change.or(finished.then_some(Change::Unchanged))
    }

    fn finish(&mut self, outcome: Outcome) {
        self.disk_version += 1;
        self.doing.pop_front();
        if self.doing.is_empty() {
            (self.busy_since, self.slow) = (None, false);
        }
        self.refusal = outcome.result.as_ref().err().map(ToString::to_string);
        match (outcome.result, outcome.reversed, &outcome.touched) {
            (Err(stop), ..) => self.show_toast(stop.to_string()),
            (Ok(()), Some(done), Some(path)) => {
                let said = self.undone_message(done, path);
                self.show_toast(said);
            }
            _ => {}
        }
        let mut touched: Vec<Scope> = Vec::new();
        let mut touch = |scope: Option<Scope>| {
            touched.extend(scope.filter(|scope| !touched.contains(scope)));
        };
        if let Some(change) = outcome.pair {
            self.pairs.retain(|pair| *pair != change.pair);
            touch(pair_scope(&change.pair));
            if change.added {
                self.pairs.push(change.pair);
            }
        }
        if let (Some(path), Some(comparison)) = (outcome.touched, &self.comparison) {
            for side in Side::ALL {
                touch(comparison.scope_at(side, &path));
            }
            touch(self.third_scope(&path));
        }
        if touched.is_empty() {
            return;
        }
        if self.is_scanning() {
            return self.scan_again(false);
        }
        for scope in touched {
            self.refresh_scope(scope);
        }
    }

    fn poll_scan(&mut self) -> Option<Change> {
        if std::mem::take(&mut self.edited) {
            return Some(Change::Edited);
        }
        if let Some(scan) = &self.scan {
            let result = scan.job.poll()?;
            let elapsed = scan.announced.then(|| scan.started.elapsed());
            self.scan = None;
            match result {
                Ok(mut comparison) => {
                    if comparison.margin().is_none() {
                        comparison.set_compare_dates(self.config.compare_dates);
                    }
                    self.error = None;
                    if !self.notices.is_empty() {
                        self.show_notice();
                    } else if let Some(elapsed) = elapsed {
                        self.show_toast(format!("Scanned in {}", format::duration(elapsed)));
                        self.toast_is_scan = true;
                    }
                    return Some(Change::Scanned(
                        self.comparison.replace(Arc::new(comparison)),
                    ));
                }
                Err(Stop::Cancelled) => return None,
                Err(Stop::Failed(error)) => self.error = Some(error),
            }
            return Some(Change::Unchanged);
        }
        if self.third.is_some() {
            return self.poll_third();
        }
        let result = self.refresh.front()?.poll()?;
        self.refresh.pop_front();
        let applied = match (result, &mut self.comparison) {
            (Ok(patch), Some(comparison)) => {
                let comparison = Arc::make_mut(comparison);
                let applied = comparison.apply(patch).is_some();
                // The patch was compared with the setting of when it was asked for.
                comparison.set_compare_dates(self.config.compare_dates);
                applied
            }
            _ => false,
        };
        if !applied {
            self.scan_again(false);
        }
        Some(Change::Edited)
    }

    fn matcher(&self) -> Arc<Matcher> {
        let patterns = self.ignored();
        Arc::new(patterns.map_or_else(Matcher::none, Matcher::new))
    }

    pub fn ignored(&self) -> Option<impl Iterator<Item = &str>> {
        self.ignore_on.then(|| {
            self.ignore
                .iter()
                .chain(self.extra_ignore.iter().map(String::as_str))
        })
    }

    pub(super) fn request(&self) -> Request {
        Request {
            roots: self.roots.clone(),
            scan: ScanOptions {
                ignore: self.matcher(),
                follow_links: self.follow_links,
            },
            pairs: self.pairs.clone(),
            compare: self.config.compare_options(),
        }
    }
}

// Gone from a folder still there: an unplugged disk takes both.
fn is_given_back(rescued: &Path) -> bool {
    matches!(rescued.symlink_metadata(), Err(error) if error.kind() == ErrorKind::NotFound)
        && rescued.parent().is_some_and(Path::is_dir)
}

fn pair_scope(pair: &Pair) -> Option<Scope> {
    let names = Sides::try_from_fn(|side| pair[side].file_name().map(OsStr::to_owned).ok_or(()));
    Some(Scope {
        parent: Sides::from_fn(|side| pair[side].parent().unwrap_or(Path::new("")).to_owned()),
        names: names.ok()?.into_array().into(),
    })
}

pub(super) enum Change {
    Scanned(Option<Arc<Comparison>>),
    Edited,
    Unchanged,
}
