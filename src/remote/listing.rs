use std::collections::HashMap;
use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use serde_json::Value;

use super::{Report, report};
use crate::engine::{Matcher, Stop, Task, is_staging};
use crate::model::{Kind, NewEntry};

const CANCEL_CHECK: Duration = Duration::from_millis(20);

pub(super) type Folders = HashMap<String, Vec<NewEntry>>;

#[derive(Debug)]
pub(super) struct Listing {
    child: Child,
    output: Receiver<io::Result<Vec<u8>>>,
    report: Option<Report>,
}

impl Listing {
    pub fn start(spec: &str) -> io::Result<Self> {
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
        Ok(Self {
            child,
            output,
            report,
        })
    }

    pub fn wait(mut self, ignore: &Matcher, task: &Task) -> Result<Folders, Stop> {
        let failed = |why: String| Stop::Failed(format!("rclone could not list the files: {why}"));
        let output = loop {
            task.check()?;
            match self.output.recv_timeout(CANCEL_CHECK) {
                Ok(output) => break output.map_err(|error| failed(error.to_string()))?,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(failed("no answer".to_owned())),
            }
        };
        let status = self
            .child
            .wait()
            .map_err(|error| failed(error.to_string()))?;
        if !status.success() {
            let report = self.report.take().and_then(|report| report.join().ok());
            let report = report.unwrap_or_default();
            return Err(failed(report.lines().last().unwrap_or_default().to_owned()));
        }
        let listed: Vec<Value> =
            serde_json::from_slice(&output).map_err(|error| failed(error.to_string()))?;
        sort_out(&listed, ignore, task)
    }
}

impl Drop for Listing {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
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
                error: None,
            });
    }
    Ok(folders)
}
