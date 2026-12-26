mod compare;
mod contents;
mod folder;
mod ignore;
mod operations;
mod reason;
mod scan;
mod task;
mod third;
mod workers;

use std::sync::Arc;

pub use compare::{Pair, compare};
pub use contents::same_files;
pub use ignore::Matcher;
pub use operations::{
    Act, Change, Kept, OldVersions, Operation, Operations, Outcome, PairChange, Removal, Setting,
    Step, Steps,
};
pub use scan::{ScanOptions, scan, scan_names};
pub use task::{Stop, Task};
pub use third::{Beside, exchange, read_third, refresh_paths};
pub use workers::for_each;

pub(crate) use folder::{Identity, milliseconds};
pub(crate) use operations::{UNANSWERED, create_private, is_staging};
pub(crate) use reason::{failed, refused};

use crate::model::{CompareOptions, Comparison, Patch, Root, Scope};
use crate::side::Sides;

#[derive(Clone, Debug)]
pub struct Request {
    pub roots: Sides<Arc<Root>>,
    pub scan: ScanOptions,
    pub pairs: Vec<Pair>,
    pub compare: CompareOptions,
}

pub fn run(request: &Request, task: &Task) -> Result<Comparison, Stop> {
    let trees = both(|side| scan(&request.roots[side], &request.scan, task))?;
    compare(trees.map(Arc::new), &request.pairs, request.compare, task)
}

pub fn refresh(request: &Request, scope: Scope, task: &Task) -> Result<Patch, Stop> {
    let trees = both(|side| {
        scan_names(
            &request.roots[side],
            &scope.parent[side],
            &scope.names,
            &request.scan,
            task,
        )
    })?;
    let comparison = compare(trees.map(Arc::new), &request.pairs, request.compare, task)?;
    Ok(Patch { scope, comparison })
}

fn both<T: Send>(
    work: impl Fn(crate::side::Side) -> Result<T, Stop> + Sync,
) -> Result<Sides<T>, Stop> {
    std::thread::scope(|threads| {
        let running = Sides::from_fn(|side| {
            let work = &work;
            threads.spawn(move || work(side))
        });
        let mut done = running.map(|thread| match thread.join() {
            Ok(result) => Some(result),
            Err(panic) => std::panic::resume_unwind(panic),
        });
        Sides::try_from_fn(|side| done[side].take().unwrap_or(Err(Stop::Cancelled)))
    })
}
