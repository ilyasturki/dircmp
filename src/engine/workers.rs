use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, Builder, Scope};

use super::Stop;

// Two files per worker are open at once, which must fit in a limit of 64.
const MOST_WORKERS: usize = 16;

fn worker_limit() -> usize {
    thread::available_parallelism()
        .map_or(1, usize::from)
        .min(MOST_WORKERS)
}

pub(super) struct Visited<T> {
    pub found: T,
    pub first_below: usize,
}

type Step<J, T> = Result<(T, Vec<J>), Stop>;

struct Queue<J> {
    waiting: Vec<(usize, J)>,
    known: usize,
    visiting: usize,
    workers: usize,
    stopped: Option<Stop>,
}

struct Walk<J, T, F> {
    queue: Mutex<Queue<J>>,
    changed: Condvar,
    visited: Mutex<Vec<(usize, Visited<T>)>>,
    visit: F,
    limit: usize,
}

pub(super) fn walk<J, T, F>(top: (T, Vec<J>), visit: F) -> Result<Vec<Visited<T>>, Stop>
where
    J: Send,
    T: Send,
    F: Fn(J) -> Step<J, T> + Sync,
{
    let (found, below) = top;
    let walk = Walk {
        queue: Mutex::new(Queue {
            known: 1 + below.len(),
            waiting: below
                .into_iter()
                .enumerate()
                .map(|(index, job)| (index + 1, job))
                .collect(),
            visiting: 0,
            workers: 1,
            stopped: None,
        }),
        changed: Condvar::new(),
        visited: Mutex::new(Vec::new()),
        visit,
        limit: worker_limit(),
    };
    thread::scope(|threads| walk.work(threads));
    if let Some(stop) = walk.queue().stopped.take() {
        return Err(stop);
    }
    let mut visited = walk
        .visited
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    visited.push((
        0,
        Visited {
            found,
            first_below: 1,
        },
    ));
    visited.sort_unstable_by_key(|(index, _)| *index);
    Ok(visited.into_iter().map(|(_, visited)| visited).collect())
}

impl<J, T, F> Walk<J, T, F>
where
    J: Send,
    T: Send,
    F: Fn(J) -> Step<J, T> + Sync,
{
    fn queue(&self) -> MutexGuard<'_, Queue<J>> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work<'scope>(&'scope self, threads: &'scope Scope<'scope, '_>) {
        let mut visited = Vec::new();
        let mut queue = self.queue();
        while queue.stopped.is_none() {
            let Some((index, job)) = queue.waiting.pop() else {
                if queue.visiting == 0 {
                    break;
                }
                queue = self
                    .changed
                    .wait(queue)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            queue.visiting += 1;
            if !queue.waiting.is_empty() && queue.workers < self.limit {
                queue.workers += 1;
                // Where the system refuses more threads, those at work are enough.
                let _ = Builder::new().spawn_scoped(threads, || self.work(threads));
            }
            drop(queue);
            let result = panic::catch_unwind(AssertUnwindSafe(|| (self.visit)(job)));
            queue = self.queue();
            queue.visiting -= 1;
            let result = result.unwrap_or_else(|panic| {
                queue.stopped = Some(Stop::Cancelled);
                self.changed.notify_all();
                panic::resume_unwind(panic)
            });
            match result {
                Ok((found, below)) => {
                    let first_below = queue.known;
                    queue.known += below.len();
                    for (offset, job) in below.into_iter().enumerate() {
                        queue.waiting.push((first_below + offset, job));
                    }
                    visited.push((index, Visited { found, first_below }));
                }
                Err(stop) => queue.stopped = Some(stop),
            }
            self.changed.notify_all();
        }
        drop(queue);
        self.changed.notify_all();
        self.visited
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .append(&mut visited);
    }
}

pub fn for_each<S>(
    count: usize,
    start: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, usize) -> Result<(), Stop> + Sync,
) -> Result<(), Stop> {
    let next = AtomicUsize::new(0);
    let run = || {
        let mut state = start();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= count {
                return Ok(());
            }
            work(&mut state, index)?;
        }
    };
    thread::scope(|threads| {
        let helpers: Vec<_> = (1..worker_limit().min(count))
            .map_while(|_| Builder::new().spawn_scoped(threads, run).ok())
            .collect();
        let mut result = run();
        for helper in helpers {
            let theirs = helper
                .join()
                .unwrap_or_else(|panic| panic::resume_unwind(panic));
            result = result.and(theirs);
        }
        result
    })
}
