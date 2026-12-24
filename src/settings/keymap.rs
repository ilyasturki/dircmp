use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::keybindings::{Keys, held_ctrl, parse};
use super::shortcuts::DEFAULTS;
use super::{Binding, Overrides};
use crate::command::Command;

const SEQUENCE_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Universal,
    Folder,
    File,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Universal, Mode::Folder, Mode::File];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Universal => "Universal",
            Mode::Folder => "Directory diff",
            Mode::File => "File diff",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Shortcut {
    pub id: &'static str,
    pub mode: Mode,
    pub label: String,
    pub description: &'static str,
    pub help: &'static str,
    pub help_key: String,
    pub binding: Binding,
    pub command: Command,
    keys: Keys,
}

#[derive(Clone, Debug)]
pub struct Keymap(Vec<Shortcut>);

impl Keymap {
    pub fn new(overrides: &Overrides) -> Self {
        Self(
            DEFAULTS
                .iter()
                .filter_map(|default| {
                    let mut shortcut = Shortcut {
                        id: default.id,
                        mode: default.mode,
                        label: default.label.to_owned(),
                        description: default.description,
                        help: default.help,
                        help_key: default.help_key.to_owned(),
                        binding: match default.keys {
                            [key] => Binding::One((*key).to_owned()),
                            keys => Binding::Many(keys.iter().map(|&key| key.to_owned()).collect()),
                        },
                        command: default.command,
                        keys: parse(default.keys).0,
                    };
                    let Some(binding) = overrides.get(default.id) else {
                        return Some(shortcut);
                    };
                    let (keys, label) = match binding {
                        Binding::Removed => return None,
                        Binding::One(key) => parse(std::slice::from_ref(key)),
                        Binding::Many(keys) => parse(keys),
                    };
                    if !shortcut.label.is_empty() {
                        shortcut.label.clone_from(&label);
                    }
                    shortcut.help_key = label;
                    shortcut.binding = binding.clone();
                    shortcut.keys = keys;
                    Some(shortcut)
                })
                .collect(),
        )
    }

    pub fn iter(&self) -> impl Iterator<Item = &Shortcut> {
        self.0.iter()
    }

    pub fn get(&self, id: &str) -> Option<&Shortcut> {
        self.0.iter().find(|shortcut| shortcut.id == id)
    }

    pub fn help_key(&self, id: &str) -> &str {
        self.get(id).map_or("", |shortcut| &shortcut.help_key)
    }

    /// The shortcut that would keep `binding` from reaching the one named `id`.
    pub fn conflict(&self, id: &str, mode: Mode, binding: &Binding) -> Option<&Shortcut> {
        let keys = match binding {
            Binding::Removed => return None,
            Binding::One(key) => parse(std::slice::from_ref(key)).0,
            Binding::Many(keys) => parse(keys).0,
        };
        self.0.iter().find(|other| {
            other.id != id
                && (other.mode == mode || other.mode == Mode::Universal || mode == Mode::Universal)
                && keys.clash(&other.keys)
        })
    }

    pub fn hints(&self, ids: &[&str]) -> Vec<String> {
        ids.iter()
            .filter_map(|id| self.get(id))
            .filter(|shortcut| !shortcut.label.is_empty())
            .map(|shortcut| format!("{}: {}", shortcut.label, shortcut.description))
            .collect()
    }
}

#[derive(Debug, Default)]
pub struct ShortcutReader {
    pending: String,
    since: Option<Instant>,
}

impl ShortcutReader {
    pub fn clear(&mut self) {
        self.pending.clear();
    }

    pub fn read(
        &mut self,
        key: KeyEvent,
        mode: Mode,
        keymap: &Keymap,
        now: Instant,
    ) -> Option<Command> {
        if self
            .since
            .is_none_or(|since| now.duration_since(since) >= SEQUENCE_TIMEOUT)
        {
            self.pending.clear();
        }
        let active = || {
            keymap
                .iter()
                .filter(|shortcut| shortcut.mode == mode || shortcut.mode == Mode::Universal)
        };
        let pressed = |shortcut: &&Shortcut| match &shortcut.keys {
            Keys::Any(patterns) => patterns.iter().any(|pattern| pattern.matches(key)),
            Keys::Sequence(_) => false,
        };

        let page = active()
            .filter(|shortcut| matches!(shortcut.command, Command::Page(..)))
            .find(pressed);
        if let Some(shortcut) = page {
            return Some(shortcut.command);
        }

        if let KeyCode::Char(char) = key.code
            && held_ctrl(key) == Some(false)
        {
            self.pending.push(char);
            let mut partial = false;
            for shortcut in active() {
                let Keys::Sequence(sequence) = &shortcut.keys else {
                    continue;
                };
                if *sequence == self.pending {
                    self.pending.clear();
                    return Some(shortcut.command);
                }
                partial |= sequence.starts_with(&self.pending);
            }
            if partial {
                self.since = Some(now);
                return None;
            }
        }
        self.pending.clear();
        active().find(pressed).map(|shortcut| shortcut.command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Motion;
    use ratatui::crossterm::event::KeyModifiers;

    fn press(char: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(char), KeyModifiers::NONE)
    }

    #[test]
    fn a_sequence_waits_half_a_second() {
        let keymap = Keymap::new(&Overrides::default());
        let mut reader = ShortcutReader::default();
        let start = Instant::now();
        let mut read = |char, after| {
            reader.read(
                press(char),
                Mode::Folder,
                &keymap,
                start + Duration::from_millis(after),
            )
        };

        assert_eq!(read('g', 0), None);
        assert_eq!(read('g', 499), Some(Command::Move(Motion::Top)));
        assert_eq!(read('g', 1000), None);
        assert_eq!(read('g', 1500), None);
        assert_eq!(read('j', 1501), Some(Command::Move(Motion::Down)));
        assert_eq!(read('z', 1502), None);
        assert_eq!(read('i', 1503), Some(Command::ToggleIgnore));
    }

    #[test]
    fn a_mode_answers_to_its_own_shortcuts_and_the_universal_ones() {
        let keymap = Keymap::new(&Overrides::default());
        let read =
            |char, mode| ShortcutReader::default().read(press(char), mode, &keymap, Instant::now());

        assert_eq!(read('q', Mode::Folder), Some(Command::Quit));
        assert_eq!(read('q', Mode::File), Some(Command::CloseFile));
        assert_eq!(read('?', Mode::File), Some(Command::OpenHelp));
        assert_eq!(read('w', Mode::Folder), None);
    }

    #[test]
    fn overrides_replace_and_remove() {
        let mut overrides = Overrides::default();
        overrides.set("quit", Binding::Removed);
        overrides.set("moveUp", Binding::One("Ctrl+P".to_owned()));
        overrides.set(
            "delete",
            Binding::Many(vec!["x".into(), "backspace".into()]),
        );
        let keymap = Keymap::new(&overrides);
        let read = |key| ShortcutReader::default().read(key, Mode::Folder, &keymap, Instant::now());

        assert_eq!(read(press('q')), None);
        assert_eq!(read(press('k')), None);
        assert_eq!(
            read(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL)),
            Some(Command::Move(Motion::Up))
        );
        assert_eq!(read(press('x')), Some(Command::Delete));
        assert_eq!(keymap.help_key("moveUp"), "Ctrl+P");
        assert_eq!(keymap.get("moveUp").map(|s| s.label.as_str()), Some(""));
        assert_eq!(
            keymap.hints(&["delete", "moveUp", "quit"]),
            ["x/Backspace: delete"]
        );
    }
}
