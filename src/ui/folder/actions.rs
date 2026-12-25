use std::path::Path;
use std::process::Command as Program;
use std::sync::Arc;

use crate::model::NodeId;
use crate::side::Side;
use crate::ui::{Action, Context, programs};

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
    let path = path.into_os_string().into_encoded_bytes();
    let length = path.len();
    context.shared.yank(Arc::new(path), 0..length, None);
}

pub(super) fn edit(id: NodeId, context: &mut Context) {
    if let Some(path) = present(id, context) {
        programs::edit(&path, Some(id), context);
    }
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
