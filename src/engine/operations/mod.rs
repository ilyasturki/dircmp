mod files;
mod history;
mod operation;
mod plan;
mod trash;

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};

use history::History;
use trash::Trash;

pub use operation::{Operation, Removal};

use super::{Matcher, Pair, Stop, Task};

const STAGING: &str = ".dircmp-";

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
    outcomes: Receiver<(Outcome, u32)>,
    pending: VecDeque<Task>,
    swaps: u32,
    worker: Option<JoinHandle<()>>,
}

impl Operations {
    pub fn start(cache: PathBuf) -> Self {
        let (requests, received) = channel();
        let (sender, outcomes) = channel();
        let worker = thread::spawn(move || {
            let mut history = History::new(Trash::open(&cache));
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
                let _ = sender.send((effect, swaps));
            }
        });
        Self {
            requests: Some(requests),
            outcomes,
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
        self.send(Request::SwapSides);
    }

    pub fn cancel(&self) {
        self.pending.iter().for_each(Task::cancel);
    }

    pub fn are_pending(&self) -> bool {
        !self.pending.is_empty()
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

    fn receive(&mut self, answer: Option<(Outcome, u32)>) -> Option<Outcome> {
        let (mut outcome, swaps) = answer?;
        self.pending.pop_front();
        if let Some(change) = &mut outcome.pair
            && (self.swaps - swaps) % 2 == 1
        {
            change.pair.swap();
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
}

impl Drop for Operations {
    fn drop(&mut self) {
        self.cancel();
        self.requests = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub(crate) fn is_staging(name: &OsStr) -> bool {
    name.to_str()
        .and_then(|name| name.strip_prefix(STAGING)?.split_once('-'))
        .is_some_and(|(process, _)| process == std::process::id().to_string())
}
