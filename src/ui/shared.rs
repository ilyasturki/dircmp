use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Job, Jobs};
use crate::engine::{self, Matcher, Pair, Request, ScanOptions, Stop};
use crate::format::{self, DateFormat};
use crate::model::{Comparison, NodeId, Patch, Root};
use crate::settings::{Config, IgnorePatterns, Keymap, Overrides, PairFile, Paths};
use crate::side::{Side, Sides};

const TOAST: Duration = Duration::from_secs(4);

#[derive(Clone, Debug)]
pub struct Launch {
    pub roots: Sides<Root>,
    pub ignore: bool,
    pub extra_ignore: Vec<String>,
    pub follow_links: bool,
}

pub struct Shared {
    pub paths: Paths,
    pub config: Config,
    pub keymap: Keymap,
    pub dates: DateFormat,
    pub jobs: Jobs,
    pub focus: Side,
    pub ignore_on: bool,
    pub ignore: IgnorePatterns,
    pub pairs: Vec<Pair>,
    pub comparison: Option<Comparison>,
    pub error: Option<String>,
    roots: Sides<Arc<Root>>,
    pair_file: PairFile,
    extra_ignore: Vec<String>,
    follow_links: bool,
    edited: bool,
    toast: Option<(String, Instant)>,
    scan: Option<(Job<Result<Comparison, Stop>>, Instant)>,
    refresh: Vec<Job<Result<Patch, Stop>>>,
}

impl Shared {
    pub fn new(paths: Paths, launch: Launch) -> Self {
        let config = Config::load(&paths);
        let pair_file = PairFile::new(
            &paths,
            launch.roots.as_ref().map(|root| root.path.as_path()),
        );
        Self {
            keymap: Keymap::new(&Overrides::load(&paths)),
            dates: DateFormat::new(config.date_locale.as_deref()),
            ignore: IgnorePatterns::load(&paths, &pair_file),
            jobs: Jobs::default(),
            focus: Side::Left,
            ignore_on: launch.ignore,
            pairs: Vec::new(),
            comparison: None,
            error: None,
            roots: launch.roots.map(Arc::new),
            pair_file,
            extra_ignore: launch.extra_ignore,
            follow_links: launch.follow_links,
            edited: false,
            toast: None,
            scan: None,
            refresh: Vec::new(),
            paths,
            config,
        }
    }

    pub fn root(&self, side: Side) -> &Root {
        &self.roots[side]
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

    pub fn show_toast(&mut self, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now() + TOAST));
    }

    pub fn rescan(&mut self) {
        self.ignore = IgnorePatterns::load(&self.paths, &self.pair_file);
        self.refresh.clear();
        let request = self.request();
        let job = self.jobs.start(move |task| engine::run(&request, task));
        self.scan = Some((job, Instant::now()));
    }

    pub fn refresh(&mut self, id: NodeId) {
        let scope = self
            .comparison
            .as_ref()
            .and_then(|comparison| comparison.scope(id));
        let Some(scope) = scope else {
            return self.rescan();
        };
        let request = self.request();
        self.refresh.push(
            self.jobs
                .start(move |task| engine::refresh(&request, scope, task)),
        );
    }

    pub fn swap_sides(&mut self) {
        let restart = self.is_scanning() || !self.refresh.is_empty();
        self.roots.swap();
        self.pairs.iter_mut().for_each(Pair::swap);
        if let Some(comparison) = &mut self.comparison {
            comparison.swap_sides();
            self.edited = true;
        }
        if restart {
            self.rescan();
        }
    }

    pub fn save_config(&mut self, change: impl FnOnce(&mut Config)) {
        let before = self.config.clone();
        change(&mut self.config);
        self.dates = DateFormat::new(self.config.date_locale.as_deref());
        if before.compare_contents != self.config.compare_contents {
            self.rescan();
        } else if let Some(comparison) = &mut self.comparison
            && before.compare_dates != self.config.compare_dates
        {
            comparison.set_compare_dates(self.config.compare_dates);
        }
        self.edited = true;
        if let Err(error) = self.config.save(&self.paths) {
            self.show_toast(format!("Failed to save preferences: {error}"));
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.toast.as_ref().map(|(_, end)| *end)
    }

    pub(super) fn expire_toast(&mut self, now: Instant) -> bool {
        self.toast.take_if(|(_, end)| *end <= now).is_some()
    }

    pub(super) fn poll_comparison(&mut self) -> Option<Change> {
        if std::mem::take(&mut self.edited) {
            return Some(Change::Edited);
        }
        if let Some((job, started)) = &self.scan {
            let result = job.poll()?;
            let elapsed = started.elapsed();
            self.scan = None;
            match result {
                Ok(mut comparison) => {
                    comparison.set_compare_dates(self.config.compare_dates);
                    self.error = None;
                    self.show_toast(format!("Scanned in {}", format::duration(elapsed)));
                    return Some(Change::Scanned(self.comparison.replace(comparison)));
                }
                Err(Stop::Cancelled) => return None,
                Err(Stop::Failed(error)) if self.comparison.is_some() => self.show_toast(error),
                Err(Stop::Failed(error)) => self.error = Some(error),
            }
            return Some(Change::Failed);
        }
        let (index, result) = self
            .refresh
            .iter()
            .enumerate()
            .find_map(|(index, job)| Some((index, job.poll()?)))?;
        self.refresh.remove(index);
        let applied = match (result, &mut self.comparison) {
            (Ok(patch), Some(comparison)) => comparison.apply(patch).is_some(),
            _ => false,
        };
        if !applied {
            self.rescan();
        }
        Some(Change::Edited)
    }

    fn request(&self) -> Request {
        let patterns = self.ignore_on.then(|| {
            self.ignore
                .iter()
                .chain(self.extra_ignore.iter().map(String::as_str))
        });
        Request {
            roots: self.roots.clone(),
            scan: ScanOptions {
                ignore: Arc::new(patterns.map_or_else(Matcher::none, Matcher::new)),
                follow_links: self.follow_links,
            },
            pairs: self.pairs.clone(),
            compare: self.config.compare_options(),
        }
    }
}

pub(super) enum Change {
    Scanned(Option<Comparison>),
    Edited,
    Failed,
}
