use std::ffi::OsStr;
use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::directory::Directory;
use super::files::{self, CHANGED_SINCE, Stamp};
use super::location::{At, Location, Opened};
use super::operation::{Spot, Work};
use super::plan::{Plan, Scanned, Step};
use super::staging::{Staging, Stagings};
use super::steps::{Act, Change, Step as Past, Steps};
use super::sync::Syncs;
use super::trash::{Replaced, Trash};
use super::{Operation, Outcome, PairChange, Setting};
use crate::engine::folder::FileType;
use crate::engine::reason::{failed, refused};
use crate::engine::{Pair, Stop, Task};
use crate::remote;
use crate::side::{Side, Sides};
use crate::text;

const LIMIT: usize = 50;

pub(super) struct History {
    trash: Trash,
    stagings: Stagings,
    done: Vec<Entry>,
    undone: Vec<Entry>,
    // Seen while connected: the connections may be closed by the time `finish` runs.
    has_remote: bool,
}

enum Entry {
    Files {
        change: Change,
        target: PathBuf,
        exchanges: Vec<Exchange>,
        // Where undos and redos that failed set things aside.
        set_aside: Vec<PathBuf>,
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
    // Already reversed, by an undo or a redo that failed further on and could not be taken back.
    is_ahead: bool,
    // What was at `location`, left vacant because it could not be put back there.
    displaced: Option<Location>,
}

// Copies made ahead, while nothing has moved yet, for what changes disk.
#[derive(Default)]
struct Ready {
    // Of what is there, in the trash.
    saved: Option<Location>,
    // Of what is held, beside where it goes.
    fresh: Option<Location>,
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
            has_remote: false,
        }
    }

    pub fn run(&mut self, operation: Operation, setting: &Setting, task: &Task) -> Outcome {
        let (announced, within) = (operation.files, operation.within);
        let shown = operation.shown.map(|shown| shown.map(Scanned::new));
        let kept_in: String;
        let (change, target, exchanges, what) = match operation.work {
            Work::Pair(pair) => return self.record(Entry::Pair { pair, added: true }),
            Work::Unpair(pair) => return self.record(Entry::Pair { pair, added: false }),
            Work::Copy { spots, to } => {
                let result = renew(&Side::ALL.map(|side| spots[side].path()))
                    .and_then(|()| planned(&shown, to, setting, task))
                    .and_then(|plan| self.copy(&spots, to, announced, plan, task));
                let change = Change {
                    from: Some(spots[to.other()].root.clone()),
                    ..spots[to].change(Act::Copy, within)
                };
                (change, spots[to].path(), result, "Not copied")
            }
            Work::Clear(spot, side) => {
                let result = renew(&[spot.path()])
                    .and_then(|()| planned(&shown, side, setting, task))
                    .and_then(|mut plan| {
                        plan.clear(&spot.relative)?;
                        self.exchange(plan.steps, task)
                    });
                let change = spot.change(Act::Delete, within);
                (change, spot.path(), result, "Not deleted")
            }
            Work::Delete(spot, side) => {
                let result = renew(&[spot.path()])
                    .and_then(|()| planned(&shown, side, setting, task))
                    .and_then(|mut plan| {
                        plan.delete(&spot.relative, &operation.ignored)?;
                        plan.refuse_more_than(announced, &spot.path())?;
                        self.exchange(plan.steps, task)
                    });
                let change = spot.change(Act::Delete, within);
                (change, spot.path(), result, "Not deleted")
            }
            Work::Write {
                paths,
                to,
                real,
                expected,
                splice,
            } => {
                let path = &paths[to];
                let [from, change] = [to.other(), to].map(|side| {
                    let below = shown
                        .as_ref()
                        .and_then(|shown| shown[side].below(&paths[side]));
                    let (root, path) = below.map_or_else(
                        || (paths[side].clone(), PathBuf::new()),
                        |location| (location.root, location.relative),
                    );
                    Change::below(Act::Hunk, root, path, None)
                });
                let change = Change {
                    from: Some(from.root),
                    ..change
                };
                let result = renew(&Side::ALL.map(|side| paths[side].clone()))
                    .and_then(|()| refuse_links_above(shown.as_ref(), &paths))
                    .and_then(|()| unchanged(&paths[to.other()], &splice.source))
                    .and_then(|()| {
                        self.write(path, &real, &expected, &splice.apply(&expected), task)
                    });
                (change, path.clone(), result, "Not saved")
            }
            Work::Send {
                path,
                real,
                copy,
                expected,
            } => {
                let result = renew(std::slice::from_ref(&path))
                    .and_then(|()| std::fs::read(&copy).map_err(|error| failed(&copy, &error)))
                    .and_then(|content| match content == *expected {
                        true => Ok(Vec::new()),
                        false => self.write(&path, &real, &expected, &content, task),
                    });
                if result.is_ok()
                    && let Some(folder) = copy.parent()
                {
                    files::remove_own(folder);
                }
                kept_in = format!(
                    "Not sent, your version is in {}",
                    text::name(copy.as_os_str())
                );
                let change = Change::below(Act::Edit, path.clone(), PathBuf::new(), None);
                (change, path, result, kept_in.as_str())
            }
        };
        match exchanges {
            Ok(exchanges) if !exchanges.is_empty() => self.record(Entry::Files {
                change,
                target,
                exchanges,
                set_aside: Vec::new(),
            }),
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

    pub fn finish(mut self) -> Option<Replaced> {
        if !self.has_remote {
            return None;
        }
        let mut files = Vec::new();
        for entry in self.done.iter().chain(&self.undone) {
            if let Entry::Files { exchanges, .. } = entry {
                files.extend(exchanges.iter().filter_map(|exchange| {
                    let held = exchange.held.as_ref()?;
                    Some((exchange.location.path(), held.path()))
                }));
            }
        }
        self.trash.hand_over(files)
    }

    pub fn steps(&self) -> Steps {
        let steps = |entries: &[Entry]| entries.iter().map(Entry::step).collect();
        Steps {
            done: steps(&self.done),
            undone: steps(&self.undone),
        }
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
        if let Entry::Files { exchanges, .. } = &entry {
            let mut paths = exchanges.iter().map(|exchange| exchange.location.path());
            self.has_remote |= paths.any(|path| remote::is_remote(&path));
        }
        let undone = std::mem::take(&mut self.undone);
        undone.iter().for_each(|entry| entry.discard(&self.trash));
        self.done.push(entry);
        if self.done.len() > LIMIT {
            self.done.remove(0).discard(&self.trash);
        }
        outcome
    }

    fn reverse(&mut self, entry: &mut Entry, task: &Task) -> Result<(), Stop> {
        task.check()?;
        match entry {
            Entry::Files {
                exchanges,
                set_aside,
                ..
            } => {
                let paths = exchanges.iter().map(|exchange| exchange.location.path());
                renew(&paths.collect::<Vec<_>>())?;
                exchange_all(exchanges, &mut self.trash, &self.stagings, task, set_aside)
            }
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
        self.stage_and_exchange(plan.steps, task, |exchange, from, staged, syncs| {
            if exchange.location.path() == target {
                stage_with_parents(exchange, from, staged, task, syncs)
            } else {
                from.copy_to(staged, task, syncs)
            }
        })
    }

    fn write(
        &mut self,
        path: &Path,
        real: &Path,
        expected: &[u8],
        content: &[u8],
        task: &Task,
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
        self.stage_and_exchange(vec![step], task, |_, _, staged, _| {
            files::write(staged, content, permissions.clone())
        })
    }

    fn exchange(&mut self, steps: Vec<Step>, task: &Task) -> Result<Vec<Exchange>, Stop> {
        let mut exchanges: Vec<Exchange> = steps.into_iter().map(Exchange::new).collect();
        let stagings = &self.stagings;
        exchange_all(
            &mut exchanges,
            &mut self.trash,
            stagings,
            task,
            &mut Vec::new(),
        )?;
        Ok(exchanges)
    }

    fn stage_and_exchange(
        &mut self,
        steps: Vec<Step>,
        task: &Task,
        stage: impl Fn(&mut Exchange, &Location, At, &mut Syncs) -> Result<(), Stop>,
    ) -> Result<Vec<Exchange>, Stop> {
        let Some(first) = steps.iter().find(|step| step.source.is_some()) else {
            return self.exchange(steps, task);
        };
        let staging: Staging = self.stagings.near(&first.location, &mut self.trash)?;
        let mut exchanges = Vec::with_capacity(steps.len());
        let mut syncs = Syncs::default();
        for (index, mut step) in steps.into_iter().enumerate() {
            let source = step.source.take();
            let path = step.location.path();
            let mut exchange = Exchange::new(step);
            if let Some(source) = source {
                let held = staging.entry(index);
                let staged = open(&held)?;
                let staged = At {
                    path: &path,
                    ..staged.at()
                };
                stage(&mut exchange, &source, staged, &mut syncs)?;
                exchange.held = Some(held);
            }
            exchanges.push(exchange);
        }
        syncs.finish()?;
        let stagings = &self.stagings;
        exchange_all(
            &mut exchanges,
            &mut self.trash,
            stagings,
            task,
            &mut Vec::new(),
        )?;
        Ok(exchanges)
    }
}

fn renew(paths: &[PathBuf]) -> Result<(), Stop> {
    remote::renew(paths.iter().map(PathBuf::as_path))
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
    syncs: &mut Syncs,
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
        return source.copy_to(staged, task, syncs);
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
        source.copy_to(copied, task, syncs)?;
    }
    let source = source.path();
    for (made, source) in folders.iter().rev().zip(source.ancestors().skip(1)) {
        let handle = made.handle();
        if let Ok(found) = std::fs::metadata(source) {
            made.finish(None, found.permissions());
        }
        if let Some(handle) = handle {
            syncs.add(handle, staged.path)?;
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
    fn step(&self) -> Past {
        match self {
            Entry::Files { change, .. } => Past::Files(change.clone()),
            Entry::Pair { pair, added } => Past::Pair(PairChange {
                pair: pair.clone(),
                added: *added,
            }),
        }
    }

    fn discard(&self, trash: &Trash) {
        if let Entry::Files { exchanges, .. } = self {
            for exchange in exchanges {
                let held = [&exchange.held, &exchange.displaced];
                held.into_iter()
                    .flatten()
                    .for_each(|held| trash.discard(held));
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
            is_ahead: false,
            displaced: None,
        }
    }

    fn run(&mut self, ready: Ready, trash: &mut Trash) -> Result<(), Stop> {
        let opened = match &self.held {
            Some(_) => self.location.open_or_create()?,
            None => open(&self.location)?,
        };
        let taken = match self.shown {
            Stamp::Absent => None,
            _ => Some(self.take(opened.at(), ready.saved, trash)?),
        };
        if let Some(held) = &self.held
            && let Err(stop) = place(ready.fresh.as_ref().unwrap_or(held), opened.at())
        {
            if let Some(slot) = taken
                && put_back(&slot, opened.at()).is_err()
            {
                self.displaced = Some(trash.rescue(slot));
                self.shown = Stamp::Absent;
            }
            return Err(stop);
        }
        self.held = taken.or_else(|| self.displaced.take());
        self.shown = Stamp::read(opened.at());
        remote::mark_sent(&self.location.path());
        Ok(())
    }

    fn take(&self, at: At, saved: Option<Location>, trash: &mut Trash) -> Result<Location, Stop> {
        let changed = |now: &Stamp| {
            let changed = self.shown.find_change(now, at.path);
            changed.map(|path| refused(&path, CHANGED_SINCE))
        };
        let slot = match saved {
            Some(slot) => slot,
            None => {
                let slot = Location::own(&trash.slot(at.path)?);
                let to = open(&slot)?;
                match files::rename(at, to.at()) {
                    // It may have been replaced since it was checked.
                    Ok(()) => {
                        let Some(stop) = changed(&Stamp::read(to.at())) else {
                            return Ok(slot);
                        };
                        if put_back(&slot, at).is_err() {
                            trash.rescue(slot);
                        }
                        return Err(stop);
                    }
                    Err(error) if error.kind() == ErrorKind::CrossesDevices => {
                        let mut syncs = Syncs::default();
                        files::copy_plain(at, to.at(), &Task::default(), &mut syncs)
                            .and_then(|()| syncs.finish())
                            .inspect_err(|_| trash.discard(&slot))?;
                    }
                    Err(error) => {
                        trash.discard(&slot);
                        return Err(files::unmoved(at.path, &error));
                    }
                }
                slot
            }
        };
        // Copying takes time: what was saved there meanwhile is not in the copy.
        if let Some(stop) = changed(&Stamp::read(at)) {
            trash.discard(&slot);
            return Err(stop);
        }
        if let Err(stop) = files::remove_known(at, &self.shown) {
            match open(&slot).and_then(|copy| files::complete(copy.at(), at)) {
                Ok(()) => trash.discard(&slot),
                Err(_) => drop(trash.rescue(slot)),
            }
            return Err(stop);
        }
        Ok(slot)
    }

    // Whether what it last put at its location is there.
    fn is_settled(&self) -> bool {
        let found = self.location.stamp();
        self.displaced.is_none()
            && self.shown != Stamp::Unknown
            && found.is_ok_and(|now| {
                let changed = self.shown.find_change(&now, &self.location.path());
                changed.is_none()
            })
    }

    // After it ran, and running it again to take it back failed.
    fn stay_ahead(&mut self, trash: &mut Trash) {
        self.held = self.held.take().map(|held| trash.rescue(held));
        match self.displaced.take() {
            Some(displaced) => self.displaced = self.held.replace(displaced),
            None => self.is_ahead = true,
        }
    }
}

fn put_back(slot: &Location, at: At) -> Result<(), Stop> {
    files::give_back(open(slot)?.at(), at)
}

fn place(held: &Location, at: At) -> Result<(), Stop> {
    if files::find(at)?.is_some() {
        let why = match files::is_listed(at) {
            true => "Something else is there now",
            false => files::SPELLED_ALIKE,
        };
        return Err(refused(at.path, why));
    }
    files::give_back(open(held)?.at(), at)
}

fn exchange_all(
    exchanges: &mut [Exchange],
    trash: &mut Trash,
    stagings: &Stagings,
    task: &Task,
    set_aside: &mut Vec<PathBuf>,
) -> Result<(), Stop> {
    // What is ahead is not run again, so what it put there has to be there still.
    for done in exchanges.iter().filter(|exchange| exchange.is_ahead) {
        let path = done.location.path();
        remote::renew_if_old(&path)?;
        if let Some(missing) = done.shown.find_missing(&done.location.stamp()?, &path) {
            return Err(refused(&missing, "No longer there"));
        }
    }
    let mut left: Vec<&mut Exchange> = exchanges
        .iter_mut()
        .filter(|exchange| !exchange.is_ahead)
        .collect();
    for exchange in &left {
        remote::renew_if_old(&exchange.location.path())?;
        if let Some(changed) = exchange
            .shown
            .find_change(&exchange.location.stamp()?, &exchange.location.path())
        {
            return Err(refused(&changed, CHANGED_SINCE));
        }
    }
    #[cfg(unix)]
    refuse_unmovable(&left, trash)?;
    trash.begin(left.iter().any(|exchange| exchange.shown != Stamp::Absent))?;
    let result = run_all(&mut left, trash, stagings, task);
    trash.end();
    let is_on_disk = result.map_err(|stop| {
        set_aside.extend(trash.set_aside());
        trash.explain(stop)
    })?;
    for exchange in exchanges.iter_mut() {
        exchange.is_ahead = false;
    }
    let folders = std::mem::take(set_aside);
    if is_on_disk && !folders.is_empty() && exchanges.iter().all(Exchange::is_settled) {
        let held = exchanges.iter_mut().filter_map(|done| done.held.as_mut());
        let mut held: Vec<&mut Location> = held.collect();
        for folder in folders {
            trash.release(&folder, &mut held);
        }
    }
    Ok(())
}

fn run_all(
    exchanges: &mut [&mut Exchange],
    trash: &mut Trash,
    stagings: &Stagings,
    task: &Task,
) -> Result<bool, Stop> {
    let (ready, _staging) = prepare(exchanges, trash, stagings, task)?;
    let mut spent = Vec::new();
    let mut folders = Syncs::default();
    let mut last_folder = None;
    for (index, ready) in ready.into_iter().enumerate() {
        let changes_disk = ready.saved.is_some() || ready.fresh.is_some();
        if ready.fresh.is_some() {
            spent.extend(exchanges[index].held.clone());
        }
        let result = remote::renew_if_old(&exchanges[index].location.path())
            .and_then(|_| exchanges[index].run(ready, trash));
        if let Err(stop) = result {
            for done in exchanges[..index].iter_mut().rev() {
                let taken_back = prepare(&[done], trash, stagings, &Task::default()).and_then(
                    |(mut ready, _staging)| done.run(ready.pop().unwrap_or_default(), trash),
                );
                if taken_back.is_err() {
                    done.stay_ahead(trash);
                }
            }
            return Err(stop);
        }
        let path = exchanges[index].location.path();
        let folder = path.parent();
        if changes_disk && folder != last_folder.as_deref() {
            sync_folder(&exchanges[index].location, &mut folders);
            last_folder = folder.map(Path::to_owned);
        }
    }
    // Until the disk holds what came, what it came from stays.
    let is_on_disk = folders.finish().is_ok();
    if is_on_disk {
        spent.iter().for_each(|held| trash.discard(held));
    }
    Ok(is_on_disk)
}

fn sync_folder(location: &Location, syncs: &mut Syncs) {
    if let Ok((folder, _)) = location.nearest()
        && let Some(handle) = folder.handle()
    {
        let _ = syncs.add(handle, &location.path());
    }
}

// The staging folder goes with the answer.
fn prepare(
    exchanges: &[&mut Exchange],
    trash: &mut Trash,
    stagings: &Stagings,
    task: &Task,
) -> Result<(Vec<Ready>, Option<Staging>), Stop> {
    let mut ready: Vec<Ready> = Vec::with_capacity(exchanges.len());
    let mut staging = None;
    let mut fill = || {
        let (mut in_trash, mut in_place) = (Syncs::default(), Syncs::default());
        for (index, exchange) in exchanges.iter().enumerate() {
            ready.push(Ready::default());
            let path = exchange.location.path();
            if exchange.shown != Stamp::Absent && is_apart(&path, trash) {
                let slot = Location::own(&trash.slot(&path)?);
                ready[index].saved = Some(slot.clone());
                let from = open(&exchange.location)?;
                files::copy_plain(from.at(), open(&slot)?.at(), task, &mut in_trash)?;
            }
            if let Some(held) = exchange.held.as_ref().filter(|held| trash.holds(held))
                && is_apart(&path, trash)
            {
                if staging.is_none() {
                    staging = Some(stagings.beside(&exchange.location)?);
                }
                if let Some(Some(staging)) = &staging {
                    let fresh = staging.entry(index);
                    let to = open(&fresh)?;
                    let to = At {
                        path: &path,
                        ..to.at()
                    };
                    files::copy_plain(open(held)?.at(), to, task, &mut in_place)?;
                    ready[index].fresh = Some(fresh);
                }
            }
        }
        if ready.iter().any(|ready| ready.saved.is_some()) {
            trash.sync_mark(&mut in_trash)?;
        }
        in_trash.finish()?;
        in_place.finish()
    };
    if let Err(stop) = fill() {
        for saved in ready.iter().filter_map(|ready| ready.saved.as_ref()) {
            trash.discard(saved);
        }
        return Err(stop);
    }
    Ok((ready, staging.flatten()))
}

// Whether going to the trash, or coming from it, is copying.
#[cfg(unix)]
fn is_apart(path: &Path, trash: &Trash) -> bool {
    device(path.parent().unwrap_or(path)) != device(trash.root())
}

// Found out by trying.
#[cfg(not(unix))]
fn is_apart(_: &Path, _: &Trash) -> bool {
    false
}

// The disk of a path that may not exist yet.
#[cfg(unix)]
fn device(path: &Path) -> Option<u64> {
    let found = path
        .ancestors()
        .find_map(|folder| std::fs::metadata(folder).ok());
    found.map(|found| found.dev())
}

// Moving to another disk is copying, which a socket or a pipe does not survive: found halfway,
// what had moved would have to come back.
#[cfg(unix)]
fn refuse_unmovable(exchanges: &[&mut Exchange], trash: &Trash) -> Result<(), Stop> {
    let elsewhere = device(trash.root());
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
