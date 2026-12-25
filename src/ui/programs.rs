use std::path::Path;
use std::process::Command as Program;

use super::{Action, Context};
use crate::model::NodeId;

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
