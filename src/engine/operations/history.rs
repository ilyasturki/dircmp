use std::ffi::OsStr;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::directory::Directory;
use super::files::{self, Stamp};
use super::location::{At, Location, Opened};
use super::operation::{Spot, Work};
use super::plan::{Plan, Scanned, Step};
use super::staging::{Staging, Stagings};
use super::trash::Trash;
use super::{Operation, Outcome, PairChange, Setting};
use crate::engine::folder::FileType;
use crate::engine::reason::{failed, refused};
use crate::engine::{Pair, Stop, Task};
use crate::side::{Side, Sides};
use crate::text;

const LIMIT: usize = 50;
const CHANGED_SINCE: &str = "It changed since";

pub(super) struct History {
    trash: Trash,
    stagings: Stagings,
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
    location: Location,
    held: Option<Location>,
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
    pub fn new(trash: Trash, stagings: Stagings) -> Self {
        Self {
            trash,
            stagings,
            done: Vec::new(),
            undone: Vec::new(),
        }
    }

    pub fn run(&mut self, operation: Operation, setting: &Setting, task: &Task) -> Outcome {
        let announced = operation.files;
        let shown = operation.shown.map(|shown| shown.map(Scanned::new));
        let (target, exchanges, what) = match operation.work {
            Work::Pair(pair) => return self.record(Entry::Pair { pair, added: true }),
            Work::Unpair(pair) => return self.record(Entry::Pair { pair, added: false }),
            Work::Copy { spots, to } => {
                let result = planned(&shown, to, setting, task)
                    .and_then(|plan| self.copy(&spots, to, announced, plan, task));
                (spots[to].path(), result, "Not copied")
            }
            Work::Clear(spot, side) => {
                let result = planned(&shown, side, setting, task).and_then(|mut plan| {
                    plan.clear(&spot.relative)?;
                    self.exchange(plan.steps)
                });
                (spot.path(), result, "Not deleted")
            }
            Work::Delete(spot, side) => {
                let result = planned(&shown, side, setting, task).and_then(|mut plan| {
                    plan.delete(&spot.relative)?;
                    plan.refuse_more_than(announced, &spot.path())?;
                    self.exchange(plan.steps)
                });
                (spot.path(), result, "Not deleted")
            }
            Work::Write {
                paths,
                to,
                real,
                expected,
                splice,
            } => {
                let path = &paths[to];
                let result = refuse_links_above(shown.as_ref(), &paths)
                    .and_then(|()| unchanged(&paths[to.other()], &splice.source))
                    .and_then(|()| self.write(path, &real, &expected, &splice.apply(&expected)));
                (path.clone(), result, "Not saved")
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
        mut plan: Plan,
        task: &Task,
    ) -> Result<Vec<Exchange>, Stop> {
        let (source, target) = (spots[to.other()].path(), spots[to].path());
        plan.refuse_links(&spots[to.other()].relative, &spots[to].relative)?;
        refuse_overlap(&source, &target)?;
        plan.copy(&spots[to.other()].relative, &spots[to].relative)?;
        plan.refuse_more_than(announced, &target)?;
        self.stage_and_exchange(plan.steps, |exchange, from, staged| {
            if exchange.location.path() == target {
                stage_with_parents(exchange, from, staged, task)
            } else {
                from.copy_to(staged, task)
            }
        })
    }

    fn write(
        &mut self,
        path: &Path,
        real: &Path,
        expected: &[u8],
        content: &[u8],
    ) -> Result<Vec<Exchange>, Stop> {
        let leads_to = path.canonicalize().map_err(|error| failed(path, &error))?;
        if leads_to != real {
            return Err(refused(path, "It leads elsewhere since it was opened"));
        }
        let location = Location::real(real);
        let opened = location
            .open()?
            .ok_or_else(|| refused(path, "No longer there"))?;
        let shown = Stamp::read(opened.at());
        let found = files::find(opened.at())?;
        if found.is_none_or(|found| found.file_type != FileType::File) {
            return Err(refused(path, "No longer a file"));
        }
        let (current, permissions) = files::read(opened.at())?;
        if current != expected {
            return Err(refused(path, "It changed on disk"));
        }
        if current == content {
            return Ok(Vec::new());
        }
        let step = Step {
            source: Some(location.clone()),
            location,
            shown,
        };
        self.stage_and_exchange(vec![step], |_, _, staged| {
            files::write(staged, content, permissions.clone())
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
        stage: impl Fn(&mut Exchange, &Location, At) -> Result<(), Stop>,
    ) -> Result<Vec<Exchange>, Stop> {
        let Some(first) = steps.iter().find(|step| step.source.is_some()) else {
            return self.exchange(steps);
        };
        let staging: Staging = self.stagings.near(&first.location, &mut self.trash)?;
        let mut exchanges = Vec::with_capacity(steps.len());
        for (index, mut step) in steps.into_iter().enumerate() {
            let source = step.source.take();
            let path = step.location.path();
            let mut exchange = Exchange::new(step);
            if let Some(source) = source {
                let held = Location {
                    relative: staging.location.relative.join(index.to_string()),
                    ..staging.location.clone()
                };
                let staged = open(&held)?;
                let staged = At {
                    path: &path,
                    ..staged.at()
                };
                stage(&mut exchange, &source, staged)?;
                exchange.held = Some(held);
            }
            exchanges.push(exchange);
        }
        exchange_all(&mut exchanges, &mut self.trash)?;
        Ok(exchanges)
    }
}

fn planned<'a>(
    shown: &'a Option<Sides<Scanned>>,
    to: Side,
    setting: &'a Setting,
    task: &'a Task,
) -> Result<Plan<'a>, Stop> {
    let shown = shown.as_ref().ok_or(Stop::Cancelled)?;
    Ok(Plan::new(shown, to, setting, task))
}

fn refuse_links_above(shown: Option<&Sides<Scanned>>, paths: &Sides<PathBuf>) -> Result<(), Stop> {
    let Some(shown) = shown else {
        return Ok(());
    };
    for side in Side::ALL {
        if let Some(location) = shown[side].below(&paths[side]) {
            location.nearest()?;
        }
    }
    Ok(())
}

fn open(location: &Location) -> Result<Opened, Stop> {
    location
        .open()?
        .ok_or_else(|| refused(&location.path(), "No longer there"))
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
    source: &Location,
    staged: At,
    task: &Task,
) -> Result<(), Stop> {
    let target = &exchange.location;
    let (_, reached) = target.nearest()?;
    let folder = target.relative.parent().unwrap_or(Path::new(""));
    let missing: Vec<&OsStr> = folder
        .strip_prefix(&reached)
        .unwrap_or(Path::new(""))
        .iter()
        .collect();
    let Some(topmost) = missing.first() else {
        return source.copy_to(staged, task);
    };
    let unmade = |error| failed(staged.path, &error);
    let names = std::iter::once(staged.name).chain(missing[1..].iter().copied());
    let mut folders: Vec<Directory> = Vec::with_capacity(missing.len());
    for name in names {
        let above = folders.last().unwrap_or(staged.folder);
        above.create_folder(name, false).map_err(unmade)?;
        let made = above.inside(name).map_err(unmade)?;
        folders.push(made);
    }
    if let Some(folder) = folders.last() {
        let copied = At {
            folder,
            name: target.relative.file_name().unwrap_or_default(),
            path: staged.path,
        };
        source.copy_to(copied, task)?;
    }
    let source = source.path();
    for (made, source) in folders.iter().rev().zip(source.ancestors().skip(1)) {
        if let Ok(found) = std::fs::metadata(source) {
            made.finish(None, found.permissions());
        }
    }
    exchange.location = Location {
        relative: reached.join(topmost),
        ..target.clone()
    };
    exchange.shown = Stamp::Absent;
    Ok(())
}

impl Entry {
    fn discard(self) {
        if let Entry::Files { exchanges, .. } = self {
            for held in exchanges
                .iter()
                .filter_map(|exchange| exchange.held.as_ref())
            {
                Trash::discard(&held.path());
            }
        }
    }
}

impl Exchange {
    fn new(step: Step) -> Self {
        Self {
            location: step.location,
            held: None,
            shown: step.shown,
        }
    }

    fn run(&mut self, trash: &mut Trash) -> Result<(), Stop> {
        let opened = match &self.held {
            Some(_) => self.location.open_or_create()?,
            None => open(&self.location)?,
        };
        let taken = match self.shown {
            Stamp::Absent => None,
            _ => Some(self.take(opened.at(), trash)?),
        };
        if let Some(held) = &self.held
            && let Err(stop) = place(held, opened.at())
        {
            return Err(match &taken {
                Some(slot) => put_back(slot, opened.at(), stop, trash),
                None => stop,
            });
        }
        self.held = taken;
        self.shown = Stamp::read(opened.at());
        Ok(())
    }

    fn take(&self, at: At, trash: &mut Trash) -> Result<Location, Stop> {
        let slot = Location::own(&trash.slot(at.path)?);
        let to = open(&slot)?;
        match files::relocate(at, to.at(), at.path) {
            // It may have been replaced since it was checked.
            Ok(true) if Stamp::read(to.at()) != self.shown => {
                Err(put_back(&slot, at, refused(at.path, CHANGED_SINCE), trash))
            }
            Ok(_) => Ok(slot),
            Err(stop) => Err(rescue_after(stop, &slot, trash)),
        }
    }
}

fn put_back(slot: &Location, at: At, stop: Stop, trash: &mut Trash) -> Stop {
    let back = open(slot).and_then(|held| files::relocate(held.at(), at, at.path));
    match back {
        Ok(_) => stop,
        Err(_) => rescue_after(stop, slot, trash),
    }
}

fn rescue_after(stop: Stop, held: &Location, trash: &mut Trash) -> Stop {
    if held.stamp() == Ok(Stamp::Absent) {
        return stop;
    }
    let safe = trash.rescue(&held.path());
    Stop::Failed(format!(
        "{stop}. What was there is in {}",
        text::name(safe.as_os_str())
    ))
}

fn place(held: &Location, at: At) -> Result<(), Stop> {
    if files::find(at)?.is_some() {
        let why = match files::is_listed(at) {
            true => "Something else is there now",
            false => files::SPELLED_ALIKE,
        };
        return Err(refused(at.path, why));
    }
    files::relocate(open(held)?.at(), at, at.path).map(drop)
}

fn exchange_all(exchanges: &mut [Exchange], trash: &mut Trash) -> Result<(), Stop> {
    for exchange in exchanges.iter() {
        if exchange.location.stamp()? != exchange.shown {
            return Err(refused(&exchange.location.path(), CHANGED_SINCE));
        }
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
        let path = exchange.location.path();
        let found = std::fs::symlink_metadata(&path);
        if found.is_ok_and(|found| Some(found.dev()) != elsewhere)
            && let Some(special) = exchange.shown.find_special(&path)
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
