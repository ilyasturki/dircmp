use std::process::Command as Program;
use std::time::Instant;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use super::Shared;
use super::programs::Opened;
use crate::command::Command;
use crate::model::NodeId;
use crate::settings::Mode;

pub enum Action {
    Open(Box<dyn View>),
    Close,
    Quit,
    Command(Command),
    GoTo(NodeId),
    // Chosen for one entry, `name`: never run on whatever took its place.
    CommandOn {
        command: Command,
        node: Option<NodeId>,
        name: String,
        offered: bool,
    },
    Run(Program),
    // `program` is given the files.
    Edit {
        program: Program,
        files: Vec<Opened>,
        node: Option<NodeId>,
        report: bool,
    },
}

pub struct Context<'a> {
    pub shared: &'a mut Shared,
    pub(super) actions: &'a mut Vec<Action>,
}

impl Context<'_> {
    pub fn push(&mut self, action: Action) {
        self.actions.push(action);
    }
}

pub struct Canvas<'a> {
    pub area: Rect,
    pub buffer: &'a mut Buffer,
    pub shared: &'a Shared,
    pub on_top: bool,
}

pub trait View {
    fn draw(&mut self, canvas: &mut Canvas);

    fn mode(&self) -> Option<Mode> {
        None
    }

    fn command(&mut self, _command: Command, _context: &mut Context) {}

    // Puts the cursor on `node`, if it is listed.
    fn focus(&mut self, _node: NodeId, _shared: &Shared) -> bool {
        false
    }

    // As `focus`, listing `node` again when a filter hides it.
    fn go_to(&mut self, _node: NodeId, _shared: &mut Shared) {}

    // True: what is typed now is meant for a line not reached yet, and is kept until it is.
    fn holds_keys(&self) -> bool {
        false
    }

    // True: the key is used up before any shortcut reads it.
    fn intercept(&mut self, _key: KeyEvent) -> bool {
        false
    }

    fn key(&mut self, _key: KeyEvent, _context: &mut Context) {}

    // Pasted text is for a text field: it is never read as keys.
    fn paste(&mut self, _text: &str, _context: &mut Context) {}

    fn poll(&mut self, _context: &mut Context) -> bool {
        false
    }

    fn deadline(&self) -> Option<Instant> {
        None
    }

    fn covers_screen(&self) -> bool {
        false
    }

    fn comparison_changed(&mut self, _moved: &dyn Fn(NodeId) -> Option<NodeId>, _shared: &Shared) {}
}
