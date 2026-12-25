use std::collections::HashMap;
use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use serde_json::Value;

use super::{Report, cause, report};
use crate::engine::{Matcher, Stop, Task, is_staging};
use crate::model::{Kind, NewEntry};

const CANCEL_CHECK: Duration = Duration::from_millis(20);

pub(super) type Folders = HashMap<String, Vec<NewEntry>>;

type Running = Arc<Mutex<Child>>;

static RUNNING: Mutex<Vec<Running>> = Mutex::new(Vec::new());

#[derive(Debug)]
pub(super) struct Listing {
    pub asked_ms: i64,
    child: Running,
    output: Receiver<io::Result<Vec<u8>>>,
    report: Option<Report>,
}

impl Listing {
    pub fn start(spec: &str) -> io::Result<Self> {
        let asked_ms = jiff::Timestamp::now().as_millisecond();
        let mut running = lock(&RUNNING);
        let mut child = Command::new("rclone")
            .args(["lsjson", "--recursive", "--no-mimetype", "--", spec])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let report = report(&mut child);
        let (sender, output) = mpsc::channel();
        if let Some(mut stdout) = child.stdout.take() {
            thread::spawn(move || {
                let mut listed = Vec::new();
                let result = stdout.read_to_end(&mut listed).map(|_| listed);
                let _ = sender.send(result);
            });
        }
        let child = Arc::new(Mutex::new(child));
        running.push(Arc::clone(&child));
        Ok(Self {
            asked_ms,
            child,
            output,
            report,
        })
    }

    pub fn wait(mut self, ignore: &Matcher, task: &Task) -> Result<Folders, Stop> {
        let failed = Stop::Failed;
        let output = loop {
            task.check()?;
            match self.output.recv_timeout(CANCEL_CHECK) {
                Ok(output) => break output.map_err(|error| failed(error.to_string()))?,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(failed("no answer".to_owned())),
            }
        };
        let status = lock(&self.child)
            .wait()
            .map_err(|error| failed(error.to_string()))?;
        if !status.success() {
            let report = self.report.take().and_then(|report| report.join().ok());
            let report = report.unwrap_or_default();
            return Err(failed(cause(&report).to_owned()));
        }
        let listed: Vec<Value> =
            serde_json::from_slice(&output).map_err(|error| failed(error.to_string()))?;
        sort_out(&listed, ignore, task)
    }
}

impl Drop for Listing {
    fn drop(&mut self) {
        lock(&RUNNING).retain(|running| !Arc::ptr_eq(running, &self.child));
        end(&self.child);
    }
}

// A listing left to a thread that never ends would outlive the program.
#[cfg(unix)]
pub(super) fn end_all() {
    lock(&RUNNING).iter().for_each(end);
}

fn end(running: &Running) {
    let mut child = lock(running);
    let _ = child.kill();
    let _ = child.wait();
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn sort_out(listed: &[Value], ignore: &Matcher, task: &Task) -> Result<Folders, Stop> {
    let mut folders = Folders::new();
    for entry in listed {
        task.check()?;
        let Some(path) = entry["Path"]
            .as_str()
            .map(|path| path.trim_end_matches('/'))
        else {
            continue;
        };
        let is_folder = entry["IsDir"] == true;
        if path.is_empty() || ignore.is_ignored(path.as_ref(), is_folder) {
            continue;
        }
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        if is_staging(name.as_ref()) {
            continue;
        }
        folders
            .entry(parent.to_owned())
            .or_default()
            .push(NewEntry {
                name: name.into(),
                kind: if is_folder { Kind::Folder } else { Kind::File },
                size: match is_folder {
                    true => 0,
                    false => entry["Size"].as_u64().unwrap_or_default(),
                },
                modified_ms: entry["ModTime"]
                    .as_str()
                    .and_then(|time| time.parse::<jiff::Timestamp>().ok())
                    .map_or(0, jiff::Timestamp::as_millisecond),
                link: None,
                read: None,
                followed: None,
                error: None,
            });
    }
    Ok(folders)
}
