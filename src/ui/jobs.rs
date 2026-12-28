use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use crate::engine::Task;

#[derive(Clone, Debug, Default)]
pub struct Jobs {
    running: Arc<AtomicUsize>,
    finished: Arc<AtomicUsize>,
}

#[derive(Debug)]
pub struct Job<T> {
    task: Task,
    answer: Receiver<thread::Result<T>>,
}

impl Jobs {
    pub fn start<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Task) -> T + Send + 'static,
    ) -> Job<T> {
        let task = Task::default();
        let (sender, answer) = channel();
        let (running, finished) = (self.running.clone(), self.finished.clone());
        running.fetch_add(1, Ordering::AcqRel);
        thread::spawn({
            let task = task.clone();
            move || {
                let result = panic::catch_unwind(AssertUnwindSafe(|| work(&task)));
                let _ = sender.send(result);
                finished.fetch_add(1, Ordering::AcqRel);
                running.fetch_sub(1, Ordering::AcqRel);
            }
        });
        Job { task, answer }
    }

    pub(super) fn any_running(&self) -> bool {
        self.running.load(Ordering::Acquire) > 0
    }

    pub(super) fn finished(&self) -> usize {
        self.finished.load(Ordering::Acquire)
    }
}

impl<T> Job<T> {
    pub fn poll(&self) -> Option<T> {
        match self.answer.try_recv().ok()? {
            Ok(answer) => Some(answer),
            Err(panic) => panic::resume_unwind(panic),
        }
    }

    /// `None` if it takes longer than `most`.
    pub fn wait(&self, most: Duration) -> Option<T> {
        match self.answer.recv_timeout(most).ok()? {
            Ok(answer) => Some(answer),
            Err(panic) => panic::resume_unwind(panic),
        }
    }

    pub fn task(&self) -> &Task {
        &self.task
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.task.cancel();
    }
}
