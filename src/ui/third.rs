use std::collections::{BTreeSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::Job;
use super::shared::{Change, Shared};
use crate::engine::{self, Beside, Request, Stop, Task};
use crate::model::{Comparison, Margin, Root, Scope, Stale};
use crate::settings::{IgnorePatterns, PairFile};
use crate::side::{Side, Sides};
use crate::text;

/// The folder in the margin, and the work that keeps its words true.
pub(super) struct Third {
    root: Arc<Root>,
    error: Option<String>,
    steps: VecDeque<Step>,
    running: Option<(Step, Job<Result<Comparison, Stop>>)>,
    // Slow on a far folder, so beside the steps. It holds what they refreshed meanwhile.
    reading: Option<Reading>,
    scans_after: bool,
}

type Reading = (Job<Result<Beside, Stop>>, BTreeSet<PathBuf>);

#[derive(Clone)]
enum Step {
    Refresh(BTreeSet<PathBuf>),
    Adopt(Beside, BTreeSet<PathBuf>),
    Exchange,
    Swap,
    Redate,
}

impl Third {
    pub fn new(root: Root) -> Self {
        Self {
            root: Arc::new(root),
            error: None,
            steps: VecDeque::new(),
            running: None,
            reading: None,
            scans_after: false,
        }
    }

    // Puts `step` before the refreshes, one already running included.
    fn hurry(&mut self, step: Step) {
        self.reading = None;
        if let Some((interrupted, _)) = self.running.take() {
            self.steps.push_front(interrupted);
        }
        let first = self
            .steps
            .iter()
            .position(|step| matches!(step, Step::Refresh(_)))
            .unwrap_or(self.steps.len());
        self.steps.insert(first, step);
    }

    fn queued(&self) -> BTreeSet<PathBuf> {
        let refreshed = self.steps.iter().filter_map(|step| match step {
            Step::Refresh(paths) => Some(paths),
            _ => None,
        });
        refreshed.flatten().cloned().collect()
    }
}

impl Shared {
    pub fn third(&self) -> Option<&Root> {
        self.third.as_ref().map(|third| &*third.root)
    }

    pub fn third_error(&self) -> Option<&str> {
        self.third.as_ref()?.error.as_deref()
    }

    /// Shows the folder in the margin on the right, and the right one in the margin.
    pub fn exchange(&mut self) {
        let has_margin = self
            .comparison
            .as_ref()
            .is_some_and(|comparison| comparison.margin().is_some());
        let Some(third) = &mut self.third else {
            return self.show_toast("There is no other folder: dircmp takes a third one");
        };
        if has_margin && third.error.is_none() {
            third.scans_after |= self.scan.take().is_some();
            return third.hurry(Step::Exchange);
        }
        let message = match (&third.error, third.root.clone()) {
            (Some(error), _) => format!("{error} (r to read it again)"),
            (None, root) => format!("Still reading {}", self.short_name(&root)),
        };
        self.show_toast(message);
    }

    pub fn exchange_files(&mut self) {
        if let Some(third) = &mut self.third {
            std::mem::swap(&mut self.roots[Side::Right], &mut third.root);
        }
    }

    /// Why nothing is copied where only the folder or file in the margin differs.
    pub fn only_third_differs(&self, key: &str) -> Option<String> {
        let third = self.short_name(self.third()?);
        let key = self.keymap.help_key(key);
        Some(format!(
            "Only {third} differs here: press {key} to show it on the right"
        ))
    }

    /// A folder's own name, with the one above it when another of the three has the same.
    pub fn short_name(&self, root: &Root) -> String {
        if let Some(label) = &root.label {
            return text::escape(label).into_owned();
        }
        let all = [self.root(Side::Left), self.root(Side::Right)];
        let is_shared = all
            .into_iter()
            .chain(self.third())
            .filter(|other| {
                other.label.is_none() && other.path.file_name() == root.path.file_name()
            })
            .count()
            > 1;
        let name = match (root.path.file_name(), root.path.parent()) {
            (Some(name), Some(above)) if is_shared => {
                Path::new(above.file_name().unwrap_or_default()).join(name)
            }
            (Some(name), _) => name.into(),
            (None, _) => root.path.clone(),
        };
        text::name(name.as_os_str())
    }

    pub(super) fn is_exchanging(&self) -> bool {
        self.third.as_ref().is_some_and(|third| {
            let running = third.running.iter().map(|(step, _)| step);
            running
                .chain(&third.steps)
                .any(|step| matches!(step, Step::Exchange | Step::Swap))
        })
    }

    pub(super) fn is_working_on_third(&self) -> bool {
        self.third
            .as_ref()
            .is_some_and(|third| third.running.is_some() || !third.steps.is_empty())
    }

    // What is known of the third stays on screen, marked as late, while everything is read again.
    pub(super) fn start_third_again(&mut self) -> Option<Beside> {
        let third = self.third.as_mut()?;
        third.error = None;
        third.reading = None;
        third.running = None;
        third.steps.clear();
        Some(self.comparison.as_ref()?.margin()?.apart().clone())
    }

    pub(super) fn swap_with_third(&mut self) -> bool {
        let has_margin = self
            .comparison
            .as_ref()
            .is_some_and(|comparison| comparison.margin().is_some());
        let Some(third) = &mut self.third else {
            return false;
        };
        if has_margin {
            third.scans_after |= self.scan.take().is_some();
            third.hurry(Step::Swap);
            return true;
        }
        if self.is_scanning() || self.is_working_on_third() {
            self.swap_roots();
            if let Some(comparison) = &mut self.comparison {
                Arc::make_mut(comparison).swap_sides();
            }
            self.rescan();
            return true;
        }
        if let Some(third) = &mut self.third {
            third.reading = None;
        }
        false
    }

    fn swap_roots(&mut self) {
        self.roots.swap();
        self.pairs.iter_mut().for_each(Sides::swap);
        self.operations.swap_sides();
    }

    pub(super) fn refresh_with_third(&mut self, scope: Scope) {
        let mut paths = BTreeSet::new();
        for (_, parent) in scope.parent.iter() {
            paths.extend(scope.names.iter().map(|name| parent.join(name)));
        }
        if let Some(third) = &mut self.third {
            if let Some((_, since)) = &mut third.reading {
                since.extend(paths.iter().cloned());
            }
            match third.steps.back_mut() {
                Some(Step::Refresh(queued)) => queued.extend(paths),
                _ => third.steps.push_back(Step::Refresh(paths)),
            }
        }
    }

    pub(super) fn third_scope(&self, path: &Path) -> Option<Scope> {
        let relative = path.strip_prefix(&self.third()?.path).ok()?;
        let parent = relative.parent()?.to_owned();
        Some(Scope {
            parent: Sides::new(parent.clone(), parent),
            names: vec![relative.file_name()?.to_owned()],
        })
    }

    pub(super) fn undone_message(&self, done: &str, path: &Path) -> String {
        let inside = self.third().and_then(|third| {
            let roots = [self.root(Side::Left), self.root(Side::Right), third];
            let holding = roots
                .into_iter()
                .filter(|root| path.starts_with(&root.path))
                .max_by_key(|root| root.path.components().count())?;
            Some((holding, path.strip_prefix(&holding.path).ok()?))
        });
        match inside {
            Some((root, inside)) if inside.as_os_str().is_empty() => {
                format!("{done}: {}", self.short_name(root))
            }
            Some((root, inside)) => format!(
                "{done} in {}: {}",
                self.short_name(root),
                text::name(inside.as_os_str())
            ),
            None => format!("{done}: {}", text::name(path.as_os_str())),
        }
    }

    pub(super) fn poll_third(&mut self) -> Option<Change> {
        self.poll_step().or_else(|| self.poll_reading())
    }

    fn poll_step(&mut self) -> Option<Change> {
        let third = self.third.as_mut()?;
        let result = third.running.as_ref()?.1.poll()?;
        let (step, _) = third.running.take()?;
        let Ok(comparison) = result else {
            self.scan_again(false);
            return Some(Change::Unchanged);
        };
        let previous = self.comparison.replace(Arc::new(comparison));
        match step {
            Step::Exchange => self.exchanged(),
            Step::Swap => {
                self.swap_roots();
                if self.scans_after() {
                    self.scan_again(false);
                }
            }
            Step::Refresh(_) | Step::Adopt(..) | Step::Redate => {}
        }
        Some(Change::Scanned(previous))
    }

    fn exchanged(&mut self) {
        if let Some(third) = &mut self.third {
            std::mem::swap(&mut self.roots[Side::Right], &mut third.root);
        }
        let names = self.roots.as_ref().map(|root| root.lasting_name());
        self.pair_file = PairFile::new(&self.paths, names);
        let ignore = IgnorePatterns::load(&self.paths, &self.pair_file);
        let reads_differently = !self.pairs.is_empty() || self.ignore_on && ignore != self.ignore;
        self.ignore = ignore;
        if !self.pairs.is_empty() {
            self.show_toast("Pairs made by hand do not follow to another folder");
        }
        self.forget_pairs();
        if self.scans_after() || reads_differently {
            self.scan_again(false);
        }
    }

    fn scans_after(&mut self) -> bool {
        self.third
            .as_mut()
            .is_some_and(|third| std::mem::take(&mut third.scans_after))
    }

    fn poll_reading(&mut self) -> Option<Change> {
        let third = self.third.as_mut()?;
        let result = third.reading.as_ref()?.0.poll()?;
        let (_, since) = third.reading.take()?;
        match result {
            Ok(beside) => {
                third.steps.push_front(Step::Adopt(beside, since));
                None
            }
            Err(Stop::Cancelled) => None,
            Err(Stop::Failed(error)) => {
                third.error = Some(error);
                let plain = self
                    .comparison
                    .as_ref()?
                    .margin()
                    .map(Margin::plain)
                    .cloned();
                Some(match plain {
                    Some(plain) => Change::Scanned(self.comparison.replace(plain)),
                    None => Change::Unchanged,
                })
            }
        }
    }

    pub(super) fn start_step(&mut self) {
        let (Some(third), Some(shown)) = (&mut self.third, &self.comparison) else {
            return;
        };
        if self.scan.is_some() || third.running.is_some() {
            return;
        }
        if shown.options().dates != self.config.compare_dates {
            third.steps.push_front(Step::Redate);
        }
        let step = third.steps.pop_front();
        let is_late = shown
            .margin()
            .is_none_or(|margin| *margin.stale() != Stale::NONE);
        if step.is_none() && (!is_late || third.reading.is_some() || third.error.is_some()) {
            return;
        }
        let (root, queued) = (third.root.clone(), third.queued());
        let shown = shown.clone();
        let request = self.request();
        let linked = self.linked();
        let running = step.map(|step| {
            let work = step.clone();
            let job = self.jobs.start({
                let (shown, request) = (shown.clone(), request.clone());
                move |task| work.run(&shown, &request, &linked, &queued, task)
            });
            (step, job)
        });
        let reads = running.is_none();
        let Some(third) = &mut self.third else {
            return;
        };
        third.running = running;
        if reads {
            let job = self
                .jobs
                .start(move |task| engine::read_third(&shown, &root, &request, task));
            third.reading = Some((job, BTreeSet::new()));
        }
    }
}

impl Step {
    fn run(
        self,
        shown: &Comparison,
        request: &Request,
        linked: &[(Sides<PathBuf>, Sides<OsString>)],
        queued: &BTreeSet<PathBuf>,
        task: &Task,
    ) -> Result<Comparison, Stop> {
        let dates = request.compare.dates;
        match (self, shown.margin()) {
            (Step::Refresh(paths), _) => {
                engine::refresh_paths(shown, request, &paths, linked, task)
            }
            (Step::Adopt(beside, late), margin) => {
                let plain = match margin {
                    Some(margin) => margin.plain().clone(),
                    None => Arc::new(shown.clone()),
                };
                let beside = engine::dated(&beside, dates);
                Ok(Margin::around(plain, beside, Stale::Paths(late)))
            }
            (Step::Exchange, Some(margin)) => {
                let stale = match margin.stale() {
                    Stale::All => Stale::All,
                    Stale::Paths(late) => Stale::Paths(late | queued),
                };
                Ok(engine::exchange(margin, stale))
            }
            (Step::Swap, Some(margin)) => Ok(engine::swap(margin)),
            (Step::Redate, Some(margin)) => Ok(engine::redate(margin, dates)),
            (Step::Redate, None) => {
                let mut comparison = shown.clone();
                comparison.set_compare_dates(dates);
                Ok(comparison)
            }
            (Step::Exchange | Step::Swap, None) => Err(Stop::Cancelled),
        }
    }
}
