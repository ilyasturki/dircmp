mod directory;
mod files;
mod history;
mod location;
mod operation;
mod plan;
mod staging;
mod steps;
mod sync;
mod trash;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use history::History;
use staging::Stagings;
use trash::{Replaced, Trash};

pub use operation::{Operation, Removal};
pub(crate) use staging::is_staging;
pub use steps::{Act, Change, Step, Steps};
pub use trash::Kept;
pub(crate) use trash::create_private;

use super::{Matcher, Pair, Stop, Task};
use crate::remote::{self, Unsent};

pub(crate) const UNANSWERED: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(5);

#[derive(Clone, Debug)]
pub struct Setting {
    pub ignore: Arc<Matcher>,
    pub pairs: Vec<Pair>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairChange {
    pub pair: Pair,
    pub added: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub touched: Option<PathBuf>,
    pub pair: Option<PairChange>,
    pub result: Result<(), Stop>,
    // "Undone" or "Redone", on the outcome of an undo or a redo.
    pub reversed: Option<&'static str>,
}

enum Request {
    Run(Box<Operation>, Setting, Task),
    Undo(Task),
    Redo(Task),
    SwapSides,
}

pub struct Operations {
    requests: Option<Sender<Request>>,
    outcomes: Receiver<(Outcome, Steps, u32)>,
    steps: Steps,
    pending: VecDeque<Task>,
    kept: Receiver<Kept>,
    is_open: Arc<AtomicBool>,
    swaps: u32,
    worker: Option<JoinHandle<Option<Replaced>>>,
}

/// What the files changed were before, until the uploads are over.
pub struct OldVersions(JoinHandle<Option<Replaced>>);

impl OldVersions {
    /// Kept for what was not sent, and the answer is where. The rest is emptied.
    pub fn settle(self, unsent: &[Unsent]) -> Option<PathBuf> {
        if !has_ended(&self.0) {
            return None;
        }
        self.0.join().ok()??.settle(unsent)
    }
}

// Not for long when it waits for a remote.
fn has_ended<T>(worker: &JoinHandle<T>) -> bool {
    let started = Instant::now();
    while !worker.is_finished() {
        if remote::is_any_open() && started.elapsed() > UNANSWERED {
            return false;
        }
        thread::sleep(POLL);
    }
    true
}

impl Operations {
    pub fn start(cache: PathBuf, data: &Path) -> Self {
        let mut stagings = Stagings::open(data);
        let (requests, received) = channel();
        let (sender, outcomes) = channel();
        let (keeper, kept) = channel();
        let is_open = Arc::new(AtomicBool::new(false));
        let opened = Arc::clone(&is_open);
        let worker = thread::spawn(move || {
            let trash = Trash::open(&cache, keeper);
            opened.store(true, Ordering::Release);
            stagings.remove_left_behind();
            let mut history = History::new(trash, stagings);
            let mut swaps = 0;
            for request in received {
                let effect = match request {
                    Request::Run(operation, setting, task) => {
                        history.run(*operation, &setting, &task)
                    }
                    Request::Undo(task) => history.undo(&task),
                    Request::Redo(task) => history.redo(&task),
                    Request::SwapSides => {
                        history.swap_sides();
                        swaps += 1;
                        continue;
                    }
                };
                let _ = sender.send((effect, history.steps(), swaps));
            }
            history.finish()
        });
        Self {
            requests: Some(requests),
            outcomes,
            steps: Steps::default(),
            kept,
            is_open,
            pending: VecDeque::new(),
            swaps: 0,
            worker: Some(worker),
        }
    }

    pub fn run(&mut self, operation: Operation, setting: Setting) {
        self.ask(|task| Request::Run(Box::new(operation), setting, task));
    }

    pub fn undo(&mut self) {
        self.ask(Request::Undo);
    }

    pub fn redo(&mut self) {
        self.ask(Request::Redo);
    }

    pub fn swap_sides(&mut self) {
        self.swaps += 1;
        self.steps.swap_sides();
        self.send(Request::SwapSides);
    }

    pub fn cancel(&self) {
        self.pending.iter().for_each(Task::cancel);
    }

    /// As they were when the last outcome came.
    pub fn steps(&self) -> &Steps {
        &self.steps
    }

    pub fn are_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    // Until then, `poll_kept` may still have more to say of earlier sessions.
    pub fn is_open(&self) -> bool {
        self.is_open.load(Ordering::Acquire)
    }

    // What was left in the trash for the user to take back, each once.
    pub fn poll_kept(&self) -> Option<Kept> {
        self.kept.try_recv().ok()
    }

    pub fn poll(&mut self) -> Option<Outcome> {
        let answer = self.outcomes.try_recv().ok();
        self.receive(answer)
    }

    pub fn wait(&mut self) -> Option<Outcome> {
        let answer = self
            .are_pending()
            .then(|| self.outcomes.recv().ok())
            .flatten();
        self.receive(answer)
    }

    fn receive(&mut self, answer: Option<(Outcome, Steps, u32)>) -> Option<Outcome> {
        let (mut outcome, steps, swaps) = answer?;
        self.steps = steps;
        self.pending.pop_front();
        if (self.swaps - swaps) % 2 == 1 {
            self.steps.swap_sides();
            if let Some(change) = &mut outcome.pair {
                change.pair.swap();
            }
        }
        Some(outcome)
    }

    fn ask(&mut self, request: impl FnOnce(Task) -> Request) {
        let task = Task::default();
        self.pending.push_back(task.clone());
        self.send(request(task));
    }

    fn send(&self, request: Request) {
        if let Some(requests) = &self.requests {
            let _ = requests.send(request);
        }
    }

    // False: one still waits for a remote that does not answer, until its rclone is ended.
    pub fn finish(&mut self) -> (bool, Option<OldVersions>) {
        self.cancel();
        self.requests = None;
        let Some(worker) = self.worker.take() else {
            return (true, None);
        };
        (has_ended(&worker), Some(OldVersions(worker)))
    }
}

impl Drop for Operations {
    fn drop(&mut self) {
        self.finish();
    }
}
