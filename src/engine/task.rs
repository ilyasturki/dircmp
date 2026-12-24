use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Cancelled,
    Failed(String),
}

impl fmt::Display for Stop {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stop::Cancelled => out.write_str("Cancelled"),
            Stop::Failed(reason) => out.write_str(reason),
        }
    }
}

#[derive(Debug, Default)]
struct Shared {
    cancelled: AtomicBool,
    scanned: AtomicU64,
    compared: AtomicU64,
}

#[derive(Clone, Debug, Default)]
pub struct Task(Arc<Shared>);

impl Task {
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn check(&self) -> Result<(), Stop> {
        if self.0.cancelled.load(Ordering::Relaxed) {
            Err(Stop::Cancelled)
        } else {
            Ok(())
        }
    }

    pub fn add_scanned(&self, entries: u64) {
        self.0.scanned.fetch_add(entries, Ordering::Relaxed);
    }

    pub fn add_compared(&self, files: u64) {
        self.0.compared.fetch_add(files, Ordering::Relaxed);
    }

    pub fn scanned(&self) -> u64 {
        self.0.scanned.load(Ordering::Relaxed)
    }

    pub fn compared(&self) -> u64 {
        self.0.compared.load(Ordering::Relaxed)
    }
}
