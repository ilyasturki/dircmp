use std::borrow::Cow;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as Program, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};
use std::{panic, thread};

use super::{Action, Context};
use crate::engine::{Operation, Stop, create_private, failed, milliseconds, refused};
use crate::model::{Comparison, NodeId};
use crate::remote;
use crate::side::Side;
use crate::text;

pub struct Opened {
    pub path: PathBuf,
    pub shown: Shown,
}

/// What the screen says of a file, for another version not to be opened in its place.
pub enum Shown {
    Listed { size: u64, modified_ms: i64 },
    Read(Arc<Vec<u8>>),
    Nothing,
}

impl Opened {
    pub fn listed(comparison: &Comparison, id: NodeId, side: Side) -> Self {
        let tree = comparison.tree(side);
        Self {
            path: comparison.absolute_path(id, side),
            shown: comparison
                .entry(id, side)
                .map_or(Shown::Nothing, |entry| Shown::Listed {
                    size: tree.size(entry),
                    modified_ms: tree.modified_ms(entry),
                }),
        }
    }

    /// What a program opens in place of a remote file, which it would write over unseen.
    pub(super) fn fetch(&self, cache: &Path) -> Result<Copy, Stop> {
        let path = &self.path;
        let unread = |error| failed(path, &error);
        let changed = || refused(path, "It changed on the server, look at it again first");
        remote::renew([path.as_path()])?;
        let real = path.canonicalize().map_err(unread)?;
        let found = fs::metadata(path).map_err(unread)?;
        if !found.is_file() {
            return Err(refused(path, "Only the files of a server can be opened"));
        }
        if let Shown::Listed { size, modified_ms } = self.shown {
            let now = found.modified().map_err(unread)?;
            if size != found.len() || !remote::same_date(path, modified_ms, milliseconds(now)) {
                return Err(changed());
            }
        }
        let content = fs::read(path).map_err(unread)?;
        let is_other = matches!(&self.shown, Shown::Read(shown) if **shown != content);
        if is_other || content.len() as u64 != found.len() {
            return Err(changed());
        }
        let folder = create_folder(&cache.join("edited"))?;
        let copy = folder.join(path.file_name().unwrap_or(path.as_os_str()));
        let unwritten = |error| failed(&copy, &error);
        fs::write(&copy, &content).map_err(unwritten)?;
        Ok(Copy {
            stamp: stamp(&copy).map_err(unwritten)?,
            remote: path.clone(),
            real,
            path: copy,
            content: Arc::new(content),
        })
    }
}

pub(super) struct Copy {
    pub path: PathBuf,
    stamp: Stamp,
    remote: PathBuf,
    real: PathBuf,
    content: Arc<Vec<u8>>,
}

type Stamp = (u64, SystemTime);

fn stamp(path: &Path) -> io::Result<Stamp> {
    let found = fs::metadata(path)?;
    Ok((found.len(), found.modified()?))
}

impl Copy {
    pub(super) fn send(&self) -> Option<Operation> {
        (stamp(&self.path).ok()? != self.stamp).then(|| {
            Operation::send(
                self.remote.clone(),
                self.real.clone(),
                self.path.clone(),
                Arc::clone(&self.content),
            )
        })
    }

    // An editor that did not wait may have saved since. What was sent is no longer there.
    pub(super) fn finish(self) -> Option<String> {
        if stamp(&self.path).ok()? != self.stamp {
            return Some(format!(
                "Not sent to {}, your version is in {}",
                remote::name(&self.remote),
                text::name(self.path.as_os_str())
            ));
        }
        let _ = fs::remove_file(&self.path);
        // Not all of it: an editor that was killed leaves there what was not saved.
        let _ = fs::remove_dir(self.path.parent()?);
        None
    }
}

fn create_folder(parent: &Path) -> Result<PathBuf, Stop> {
    let started = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let folder = parent.join(format!("{}-{}", std::process::id(), started.as_nanos()));
    create_private(&folder).map_err(|error| failed(&folder, &error))?;
    Ok(folder)
}

// Blocks until the program has taken all of it, or is stopped.
pub(super) fn clipboard(content: &[u8], stop: &AtomicBool) -> Result<(), String> {
    let (program, arguments): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("pbcopy", &[])
    } else if cfg!(windows) {
        ("clip", &[])
    } else if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty()) {
        ("wl-copy", &["--type", "text/plain"])
    } else {
        ("xclip", &["-selection", "clipboard"])
    };
    let failed = |error: &dyn std::fmt::Display| format!("Failed to run: {program} ({error})");
    // clip reads plain bytes in the console's code page, but takes UTF-16LE without a BOM.
    let content: Cow<[u8]> = match std::str::from_utf8(content) {
        Ok(text) if cfg!(windows) && !text.is_ascii() => {
            text.encode_utf16().flat_map(u16::to_le_bytes).collect()
        }
        _ => content.into(),
    };
    let mut child = Program::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| failed(&error))?;
    let input = child.stdin.take();
    let content = content.into_owned();
    // A program that no longer reads must still be stoppable.
    let writer = thread::spawn(move || input.map_or(Ok(()), |mut input| input.write_all(&content)));
    let status = loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(());
        }
        if let Some(status) = child.try_wait().map_err(|error| failed(&error))? {
            break status;
        }
        thread::sleep(Duration::from_millis(10));
    };
    if !status.success() {
        return Err(failed(&status));
    }
    writer
        .join()
        .unwrap_or_else(|panic| panic::resume_unwind(panic))
        .map_err(|error| failed(&error))
}

// False: no editor is set, which a message says.
pub(super) fn edit(file: Opened, node: Option<NodeId>, context: &mut Context) -> bool {
    let editor = ["EDITOR", "VISUAL"]
        .into_iter()
        .filter_map(|variable| std::env::var(variable).ok())
        .find(|editor| !editor.trim().is_empty());
    let mut words = editor.as_deref().unwrap_or_default().split_whitespace();
    let Some(program) = words.next() else {
        context
            .shared
            .show_toast("No editor set: $EDITOR and $VISUAL are empty");
        return false;
    };
    let mut program = Program::new(program);
    program.args(words);
    context.push(Action::Edit {
        program,
        files: vec![file],
        node,
        report: true,
    });
    true
}
