use std::io::Write;
use std::path::Path;
use std::process::{Command as Program, Stdio};

use crate::model::NodeId;
use crate::side::Side;
use crate::ui::{Action, Context};

/// The path of `id` on the focused side, with a message when that side lacks it.
fn present(id: NodeId, context: &mut Context) -> Option<std::path::PathBuf> {
    let comparison = context.shared.comparison.as_ref()?;
    let side = context.shared.focus;
    if comparison.entry(id, side).is_some() {
        return Some(comparison.absolute_path(id, side));
    }
    let other: Side = side.other();
    context
        .shared
        .show_toast(format!("Only exists on {}", other.label()));
    None
}

pub(super) fn yank(id: NodeId, context: &mut Context) {
    let Some(path) = present(id, context) else {
        return;
    };
    if let Err((program, error)) = copy_to_clipboard(&path) {
        context
            .shared
            .show_toast(format!("Failed to run: {program} ({error})"));
    }
}

fn copy_to_clipboard(path: &Path) -> Result<(), (&'static str, std::io::Error)> {
    let (program, arguments): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("pbcopy", &[])
    } else if cfg!(windows) {
        ("clip", &[])
    } else if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty()) {
        ("wl-copy", &[])
    } else {
        ("xclip", &["-selection", "clipboard"])
    };
    let mut child = Program::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| (program, error))?;
    if let Some(mut input) = child.stdin.take() {
        input
            .write_all(path.as_os_str().as_encoded_bytes())
            .map_err(|error| (program, error))?;
    }
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub(super) fn edit(id: NodeId, context: &mut Context) {
    let Some(path) = present(id, context) else {
        return;
    };
    let editor = ["EDITOR", "VISUAL"]
        .into_iter()
        .filter_map(|variable| std::env::var(variable).ok())
        .find(|editor| !editor.trim().is_empty());
    let mut words = editor.as_deref().unwrap_or_default().split_whitespace();
    let Some(program) = words.next() else {
        return context
            .shared
            .show_toast("No editor set: $EDITOR and $VISUAL are empty".to_owned());
    };
    let mut program = Program::new(program);
    program.args(words).arg(path);
    context.push(Action::Edit {
        program,
        node: Some(id),
        report: true,
    });
}

/// `diffCommand` on the two files, or `false` when none is set.
pub(super) fn diff(paths: [&Path; 2], node: Option<NodeId>, context: &mut Context) -> bool {
    let command = context.shared.config.diff_command.as_deref();
    let mut words = command.unwrap_or_default().split_whitespace();
    let Some(program) = words.next() else {
        return false;
    };
    let mut program = Program::new(program);
    program.args(words).args(paths);
    context.push(Action::Edit {
        program,
        node,
        report: false,
    });
    true
}
