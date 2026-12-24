#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::files::{self, Stamp};
use super::operation::{Spot, Work};
use super::plan::{Plan, Step};
use super::trash::Trash;
use super::{Operation, Outcome, PairChange, STAGING, Setting};
use crate::engine::reason::{failed, refused};
use crate::engine::{Pair, Stop, Task};
use crate::side::{Side, Sides};
use crate::text;

const LIMIT: usize = 50;

pub(super) struct History {
    trash: Trash,
    done: Vec<Entry>,
    undone: Vec<Entry>,
}

enum Entry {
    Files {
        target: PathBuf,
        exchanges: Vec<Exchange>,
    },
    Pair {
        pair: Pair,
        added: bool,
    },
}

struct Exchange {
    path: PathBuf,
    held: Option<PathBuf>,
    shown: Stamp,
}

impl Outcome {
    fn of(entry: &Entry, undone: bool, result: Result<(), Stop>) -> Self {
        match entry {
            Entry::Files { target, .. } => Self {
                touched: Some(target.clone()),
                pair: None,
                result,
                reversed: None,
            },
            Entry::Pair { pair, added } => Self {
                touched: None,
                pair: result.is_ok().then(|| PairChange {
                    pair: pair.clone(),
                    added: *added != undone,
                }),
                result,
                reversed: None,
            },
        }
    }

    fn nothing(message: &str) -> Self {
        Self {
            touched: None,
            pair: None,
            result: Err(Stop::Failed(message.to_owned())),
            reversed: None,
        }
    }
}

impl History {
    pub fn new(trash: Trash) -> Self {
        Self {
            trash,
            done: Vec::new(),
            undone: Vec::new(),
        }
    }

    pub fn run(&mut self, operation: Operation, setting: &Setting, task: &Task) -> Outcome {
        let announced = operation.files;
        let (target, exchanges, what) = match operation.work {
            Work::Pair(pair) => return self.record(Entry::Pair { pair, added: true }),
            Work::Unpair(pair) => return self.record(Entry::Pair { pair, added: false }),
            Work::Copy { spots, to } => {
                let result = self.copy(&spots, to, announced, setting, task);
                (spots[to].path(), result, "Not copied")
            }
            Work::Clear(spot) => {
                let result = self.clear(&spot, setting, task);
                (spot.path(), result, "Not deleted")
            }
            Work::Delete(spot) => {
                let result = self.delete(&spot, announced, setting, task);
                (spot.path(), result, "Not deleted")
            }
            Work::Write {
                source,
                path,
                expected,
                splice,
            } => {
                let result = unchanged(&source, &splice.source)
                    .and_then(|()| self.write(&path, &expected, &splice.apply(&expected)));
                (path, result, "Not saved")
            }
        };
        match exchanges {
            Ok(exchanges) if !exchanges.is_empty() => {
                self.record(Entry::Files { target, exchanges })
            }
            result => Outcome {
                touched: Some(target),
                pair: None,
                result: result.map(drop).map_err(|stop| explain(what, stop)),
                reversed: None,
            },
        }
    }

    pub fn undo(&mut self, task: &Task) -> Outcome {
        let Some(mut entry) = self.done.pop() else {
            return Outcome::nothing("Nothing to undo");
        };
        let result = self
            .reverse(&mut entry, task)
            .map_err(|stop| explain("Not undone", stop));
        let mut outcome = Outcome::of(&entry, true, result);
        outcome.reversed = Some("Undone");
        match outcome.result {
            Ok(()) => self.undone.push(entry),
            Err(_) => self.done.push(entry),
        }
        outcome
    }

    pub fn redo(&mut self, task: &Task) -> Outcome {
        let Some(mut entry) = self.undone.pop() else {
            return Outcome::nothing("Nothing to redo");
        };
        let result = self
            .reverse(&mut entry, task)
            .map_err(|stop| explain("Not redone", stop));
        let mut outcome = Outcome::of(&entry, false, result);
        outcome.reversed = Some("Redone");
        match outcome.result {
            Ok(()) => self.done.push(entry),
            Err(_) => self.undone.push(entry),
        }
        outcome
    }

    pub fn swap_sides(&mut self) {
        for entry in self.done.iter_mut().chain(&mut self.undone) {
            if let Entry::Pair { pair, .. } = entry {
                pair.swap();
            }
        }
    }

    fn record(&mut self, entry: Entry) -> Outcome {
        let outcome = Outcome::of(&entry, false, Ok(()));
        self.undone.drain(..).for_each(Entry::discard);
        self.done.push(entry);
        if self.done.len() > LIMIT {
            self.done.remove(0).discard();
        }
        outcome
    }

    fn reverse(&mut self, entry: &mut Entry, task: &Task) -> Result<(), Stop> {
        task.check()?;
        match entry {
            Entry::Files { exchanges, .. } => exchange_all(exchanges, &mut self.trash),
            Entry::Pair { .. } => Ok(()),
        }
    }

    fn copy(
        &mut self,
        spots: &Sides<Spot>,
        to: Side,
        announced: u32,
        setting: &Setting,
        task: &Task,
    ) -> Result<Vec<Exchange>, Stop> {
        let (source, target) = (spots[to.other()].path(), spots[to].path());
        refuse_overlap(&source, &target)?;
        let mut plan = Plan::new(
            spots.as_ref().map(|spot| spot.root.as_path()),
            to,
            setting,
            task,
        );
        plan.copy(&spots[to.other()].relative, &spots[to].relative)?;
        plan.refuse_more_than(announced, &target)?;
        self.stage_and_exchange(plan.steps, |exchange, from, staged| {
            if exchange.path == target {
                stage_with_parents(exchange, &source, staged, task)
            } else {
                files::copy(from, staged, task)
            }
        })
    }

    fn clear(
        &mut self,
        spot: &Spot,
        setting: &Setting,
        task: &Task,
    ) -> Result<Vec<Exchange>, Stop> {
        let mut plan = Plan::new(
            Sides::from_fn(|_| spot.root.as_path()),
            Side::Left,
            setting,
            task,
        );
        plan.remove(&spot.relative)?;
        if plan.steps.is_empty() {
            let why = match files::metadata(&spot.path())? {
                Some(_) => "It holds only ignored files",
                None => "No longer there",
            };
            return Err(refused(&spot.path(), why));
        }
        self.exchange(plan.steps)
    }

    fn delete(
        &mut self,
        spot: &Spot,
        announced: u32,
        setting: &Setting,
        task: &Task,
    ) -> Result<Vec<Exchange>, Stop> {
        let path = spot.path();
        let mut plan = Plan::new(
            Sides::from_fn(|_| spot.root.as_path()),
            Side::Left,
            setting,
            task,
        );
        plan.delete(&spot.relative)?;
        plan.refuse_more_than(announced, &path)?;
        self.exchange(plan.steps)
    }

    fn write(
        &mut self,
        path: &Path,
        expected: &[u8],
        content: &[u8],
    ) -> Result<Vec<Exchange>, Stop> {
        let path = path.canonicalize().map_err(|error| failed(path, &error))?;
        let shown = Stamp::read(&path);
        let found = std::fs::metadata(&path).map_err(|error| failed(&path, &error))?;
        if !found.is_file() {
            return Err(refused(&path, "No longer a file"));
        }
        let current = std::fs::read(&path).map_err(|error| failed(&path, &error))?;
        if current != expected {
            return Err(refused(&path, "It changed on disk"));
        }
        if current == content {
            return Ok(Vec::new());
        }
        let step = Step {
            source: Some(path.clone()),
            path,
            shown,
        };
        self.stage_and_exchange(vec![step], |_, _, staged| {
            files::write(staged, content, found.permissions())
        })
    }

    fn exchange(&mut self, steps: Vec<Step>) -> Result<Vec<Exchange>, Stop> {
        let mut exchanges: Vec<Exchange> = steps.into_iter().map(Exchange::new).collect();
        exchange_all(&mut exchanges, &mut self.trash)?;
        Ok(exchanges)
    }

    fn stage_and_exchange(
        &mut self,
        steps: Vec<Step>,
        stage: impl Fn(&mut Exchange, &Path, &Path) -> Result<(), Stop>,
    ) -> Result<Vec<Exchange>, Stop> {
        let Some(first) = steps.iter().find(|step| step.source.is_some()) else {
            return self.exchange(steps);
        };
        let staging = Staging::near(&first.path, &mut self.trash)?;
        let mut exchanges = Vec::with_capacity(steps.len());
        for (index, step) in steps.into_iter().enumerate() {
            let source = step.source.clone();
            let mut exchange = Exchange::new(step);
            if let Some(source) = source {
                let staged = staging.0.join(index.to_string());
                stage(&mut exchange, &source, &staged)?;
                exchange.held = Some(staged);
            }
            exchanges.push(exchange);
        }
        exchange_all(&mut exchanges, &mut self.trash)?;
        Ok(exchanges)
    }
}

// The lines to copy come from the file as it was shown.
fn unchanged(source: &Path, shown: &[u8]) -> Result<(), Stop> {
    let found = std::fs::metadata(source).map_err(|error| failed(source, &error))?;
    if !found.is_file() {
        return Err(refused(source, "No longer a file"));
    }
    let current = std::fs::read(source).map_err(|error| failed(source, &error))?;
    if current != shown {
        return Err(refused(source, "It changed on disk"));
    }
    Ok(())
}

struct Staging(PathBuf);

impl Staging {
    fn near(path: &Path, trash: &mut Trash) -> Result<Self, Stop> {
        static COUNT: AtomicU64 = AtomicU64::new(0);

        let folder = path.ancestors().skip(1).find(|folder| folder.is_dir());
        let name = format!(
            "{STAGING}{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        if let Some(staging) = folder.map(|folder| folder.join(name))
            && std::fs::create_dir(&staging).is_ok()
        {
            return Ok(Self(staging));
        }
        let staging = trash.slot(Path::new("staging"))?;
        std::fs::create_dir(&staging).map_err(|error| failed(&staging, &error))?;
        Ok(Self(staging))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = files::remove(&self.0);
    }
}

fn refuse_overlap(source: &Path, target: &Path) -> Result<(), Stop> {
    let real = |path: &Path| {
        let (folder, below) = path.ancestors().skip(1).find_map(|folder| {
            Some((folder.canonicalize().ok()?, path.strip_prefix(folder).ok()?))
        })?;
        Some(folder.join(below))
    };
    let (Some(from), Some(to)) = (real(source), real(target)) else {
        return Ok(());
    };
    if from == to {
        return Err(refused(source, "Both sides are the same one"));
    }
    if to.starts_with(&from) || from.starts_with(&to) {
        return Err(refused(source, "One side is inside the other"));
    }
    Ok(())
}

fn stage_with_parents(
    exchange: &mut Exchange,
    source: &Path,
    staged: &Path,
    task: &Task,
) -> Result<(), Stop> {
    let target = exchange.path.clone();
    let missing: Vec<(&Path, &Path)> = target
        .ancestors()
        .zip(source.ancestors())
        .skip(1)
        .take_while(|(target, _)| !target.exists())
        .collect();
    let Some((topmost, _)) = missing.last() else {
        return files::copy(source, staged, task);
    };
    let mut folder = staged.join(target.strip_prefix(topmost).unwrap_or(Path::new("")));
    folder.pop();
    std::fs::create_dir_all(&folder).map_err(|error| failed(&folder, &error))?;
    let name = target.file_name().unwrap_or_default();
    files::copy(source, &folder.join(name), task)?;
    for (_, source) in &missing {
        if let Ok(found) = std::fs::metadata(source) {
            let _ = std::fs::set_permissions(&folder, found.permissions());
        }
        folder.pop();
    }
    exchange.path = topmost.to_path_buf();
    exchange.shown = Stamp::read(topmost);
    Ok(())
}

impl Entry {
    fn discard(self) {
        if let Entry::Files { exchanges, .. } = self {
            for held in exchanges
                .iter()
                .filter_map(|exchange| exchange.held.as_ref())
            {
                Trash::discard(held);
            }
        }
    }
}

impl Exchange {
    fn new(step: Step) -> Self {
        Self {
            path: step.path,
            held: None,
            shown: step.shown,
        }
    }

    fn run(&mut self, trash: &mut Trash) -> Result<(), Stop> {
        let taken = match self.shown {
            Stamp::Absent => None,
            _ => {
                let slot = trash.slot(&self.path)?;
                if let Err(stop) = files::relocate(&self.path, &slot) {
                    return Err(rescue_after(stop, &slot, trash));
                }
                Some(slot)
            }
        };
        if let Some(held) = &self.held
            && let Err(stop) = place(held, &self.path)
        {
            return Err(match &taken {
                Some(slot) => match files::relocate(slot, &self.path) {
                    Ok(()) => stop,
                    Err(_) => rescue_after(stop, slot, trash),
                },
                None => stop,
            });
        }
        self.held = taken;
        self.shown = Stamp::read(&self.path);
        Ok(())
    }
}

fn rescue_after(stop: Stop, held: &Path, trash: &mut Trash) -> Stop {
    if files::metadata(held).is_ok_and(|found| found.is_none()) {
        return stop;
    }
    let safe = trash.rescue(held);
    Stop::Failed(format!(
        "{stop}. What was there is in {}",
        text::name(safe.as_os_str())
    ))
}

fn place(held: &Path, path: &Path) -> Result<(), Stop> {
    if files::metadata(path)?.is_some() {
        let why = match files::is_listed(path) {
            true => "Something else is there now",
            false => files::SPELLED_ALIKE,
        };
        return Err(refused(path, why));
    }
    if let Some(parent) = path.parent()
        && !parent.exists()
    {
        std::fs::create_dir_all(parent).map_err(|error| failed(parent, &error))?;
    }
    files::relocate(held, path)
}

fn exchange_all(exchanges: &mut [Exchange], trash: &mut Trash) -> Result<(), Stop> {
    if let Some(changed) = exchanges
        .iter()
        .find(|exchange| Stamp::read(&exchange.path) != exchange.shown)
    {
        return Err(refused(&changed.path, "It changed since"));
    }
    #[cfg(unix)]
    refuse_unmovable(exchanges, trash)?;
    for index in 0..exchanges.len() {
        if let Err(mut stop) = exchanges[index].run(trash) {
            for done in exchanges[..index].iter_mut().rev() {
                if done.run(trash).is_err()
                    && let Some(held) = done.held.take()
                {
                    stop = rescue_after(stop, &held, trash);
                }
            }
            return Err(stop);
        }
    }
    Ok(())
}

// Moving to another disk is copying, which a socket or a pipe does not survive: found halfway,
// what had moved would have to come back.
#[cfg(unix)]
fn refuse_unmovable(exchanges: &[Exchange], trash: &Trash) -> Result<(), Stop> {
    let elsewhere = trash.device();
    for exchange in exchanges {
        let found = std::fs::symlink_metadata(&exchange.path);
        if found.is_ok_and(|found| Some(found.dev()) != elsewhere)
            && let Some(special) = files::find_special(&exchange.path)?
        {
            let why = "A socket or a pipe cannot be moved to the trash on another disk";
            return Err(refused(&special, why));
        }
    }
    Ok(())
}

fn explain(what: &str, stop: Stop) -> Stop {
    match stop {
        Stop::Failed(why) => Stop::Failed(format!("{what}. {why}")),
        Stop::Cancelled => Stop::Cancelled,
    }
}
