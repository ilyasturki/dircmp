use std::borrow::Cow;
use std::io::Write;
use std::path::Path;
use std::process::{Command as Program, Stdio};

use super::{Action, Context};
use crate::model::NodeId;

// Blocks until the program has taken all of it.
pub(super) fn clipboard(content: &[u8]) -> Result<(), String> {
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
    let written = child
        .stdin
        .take()
        .map_or(Ok(()), |mut input| input.write_all(&content));
    let status = child.wait().map_err(|error| failed(&error))?;
    if !status.success() {
        return Err(failed(&status));
    }
    written.map_err(|error| failed(&error))
}

// False: no editor is set, which a message says.
pub(super) fn edit(path: &Path, node: Option<NodeId>, context: &mut Context) -> bool {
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
    program.args(words).arg(path);
    context.push(Action::Edit {
        program,
        node,
        report: true,
    });
    true
}
