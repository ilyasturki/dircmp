use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::{Line, Span};

use super::sheet::{self, Sheet};
use crate::command::Command;
use crate::model::{Comparison, Kind, NodeId, Status};
use crate::settings::{Keymap, Mode, ShortcutReader, held_ctrl};
use crate::side::Side;
use crate::ui::{Action, Canvas, Context, Shared, View};
use crate::{text, theme};

struct Item {
    label: String,
    shortcut: &'static str,
    command: Command,
}

pub struct ContextMenu {
    title: String,
    node: Option<NodeId>,
    side: Side,
    items: Vec<Item>,
    cursor: usize,
    offset: usize,
    pending_g: bool,
    shortcuts: ShortcutReader,
}

impl ContextMenu {
    pub fn new(comparison: &Comparison, id: NodeId, side: Side) -> Self {
        let shown = if comparison.entry(id, Side::Left).is_some() {
            Side::Left
        } else {
            Side::Right
        };
        let path = comparison.relative_path(id, shown);
        Self {
            title: text::escape(&path.to_string_lossy()).into_owned(),
            node: Some(id),
            side,
            items: items(comparison, id, side),
            cursor: 0,
            offset: 0,
            pending_g: false,
            shortcuts: ShortcutReader::default(),
        }
    }

    fn run(&self, command: Command, context: &mut Context) {
        let offered = self
            .node
            .zip(context.shared.comparison.as_ref())
            .is_some_and(|(id, comparison)| {
                items(comparison, id, self.side)
                    .iter()
                    .any(|item| item.command == command)
            });
        context.push(Action::Close);
        context.push(Action::CommandOn {
            command,
            node: self.node,
            name: self.title.clone(),
            offered,
        });
    }
}

fn items(comparison: &Comparison, id: NodeId, side: Side) -> Vec<Item> {
    let status = comparison.status(id);
    let kind = comparison.kind(id);
    let only_third = comparison.is_only_third(id);
    let one_sided = matches!(status, Status::Only(_));
    let mut items = Vec::new();
    let mut add = |label: String, shortcut, command| {
        items.push(Item {
            label,
            shortcut,
            command,
        });
    };
    if kind == Kind::Folder {
        add("Expand / Collapse".into(), "expandOrOpen", Command::Enter);
    } else if !one_sided && !only_third {
        add("Open diff".into(), "openDiff", Command::OpenFile);
    }
    for (to, shortcut) in [(Side::Right, "copyToRight"), (Side::Left, "copyToLeft")] {
        if status == Status::Modified || status == Status::Only(to.other()) {
            add(
                format!("Copy to {}", to.label()),
                shortcut,
                Command::CopyTo(to),
            );
        }
    }
    if only_third {
        add(
            "Swap with the right folder".into(),
            "otherFolder",
            Command::ExchangeThird,
        );
    }
    if one_sided && comparison.margin().is_none() && matches!(kind, Kind::File | Kind::Folder) {
        let label = if kind == Kind::Folder {
            "Pair directory"
        } else {
            "Pair file (compare)"
        };
        add(label.into(), "markPair", Command::MarkPair);
    }
    if comparison.is_paired(id) {
        add("Unpair directory".into(), "unpair", Command::Unpair);
    }
    if comparison.entry(id, side).is_some() {
        add(
            format!("Delete from {}", side.label()),
            "delete",
            Command::Delete,
        );
    }
    items
}

fn first_key(keymap: &Keymap, id: &str) -> String {
    let keys = keymap.help_key(id);
    match keys.split_once('/') {
        Some((first, _)) if !first.is_empty() => first.to_owned(),
        _ => keys.to_owned(),
    }
}

impl View for ContextMenu {
    fn comparison_changed(&mut self, moved: &dyn Fn(NodeId) -> Option<NodeId>, _shared: &Shared) {
        self.node = self.node.and_then(moved);
    }

    fn draw(&mut self, canvas: &mut Canvas) {
        let body = if self.items.is_empty() {
            vec![Line::styled("No actions available", theme::dim())]
        } else {
            self.items
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    let mut spans = sheet::item(&item.label, index == self.cursor);
                    let key = first_key(&canvas.shared.keymap, item.shortcut);
                    spans.push(Span::styled(format!("  {key}"), theme::dim()));
                    Line::from(spans)
                })
                .collect()
        };
        let hints = ["j/k: navigate", "<enter>: select", "esc: close"];
        Sheet {
            title: self.title.clone(),
            width: None,
            header: Vec::new(),
            body,
            footer: sheet::hints(&hints, usize::from(canvas.area.width.saturating_sub(6))),
            focus: self.cursor..self.cursor + 1,
            cursor: None,
        }
        .draw(canvas, &mut self.offset);
    }

    fn key(&mut self, key: KeyEvent, context: &mut Context) {
        // Esc typed fast before a key reaches us as that key with Alt: it must refuse.
        let Some(ctrl) = held_ctrl(key) else {
            return context.push(Action::Close);
        };
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | '.') => return context.push(Action::Close),
            KeyCode::Enter if !ctrl => {
                if let Some(item) = self.items.get(self.cursor) {
                    self.run(item.command, context);
                }
                return;
            }
            _ => {}
        }
        let was_g = self.pending_g;
        if let Some(motion) = sheet::motion(key, &mut self.pending_g) {
            self.cursor = sheet::moved(self.cursor, self.items.len(), motion, self.items.len());
        } else if !was_g {
            let command =
                self.shortcuts
                    .read(key, Mode::Folder, &context.shared.keymap, Instant::now());
            if let Some(command) = command
                && self.items.iter().any(|item| item.command == command)
            {
                self.run(command, context);
            }
        }
    }
}
