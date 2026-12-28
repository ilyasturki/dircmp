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

fn overlap(one: Mode, other: Mode) -> bool {
    one == other || one == Mode::Universal || other == Mode::Universal
}

impl Shortcut {
    fn rebind(&mut self, keys: Keys, label: String, binding: Binding) {
        if !self.label.is_empty() {
            self.label.clone_from(&label);
        }
        self.help_key = label;
        self.binding = binding;
        self.keys = keys;
    }

    // A default key that another action was given by the user is no longer this one's.
    fn give_way(&mut self, keys: &[&str], chosen: &[(Mode, Keys)]) {
        let taken = |key: &str, mode: Mode| {
            let key = parse(&[key]).0;
            chosen
                .iter()
                .any(|(theirs, keys)| overlap(*theirs, mode) && key.clash(keys))
        };
        // A universal key taken in one view only still works in the other, unlisted.
        let views: &[Mode] = match self.mode {
            Mode::Universal => &[Mode::Folder, Mode::File],
            Mode::Folder => &[Mode::Folder],
            Mode::File => &[Mode::File],
        };
        let kept: Vec<&str> = keys
            .iter()
            .copied()
            .filter(|key| !taken(key, self.mode))
            .collect();
        if kept.len() == keys.len() {
            return;
        }
        let working: Vec<&str> = keys
            .iter()
            .copied()
            .filter(|key| !views.iter().all(|&view| taken(key, view)))
            .collect();
        // The help names some of the keys only: those of them that are left, else all that are.
        let named = |key: &&str| {
            let label = parse(&[key]).1;
            self.help_key == label || self.help_key.split('/').any(|part| part == label)
        };
        let listed: Vec<&str> = kept.iter().copied().filter(named).collect();
        let label = parse(if listed.is_empty() { &kept } else { &listed }).1;
        let binding = Binding::Many(kept.into_iter().map(str::to_owned).collect());
        self.rebind(parse(&working).0, label, binding);
    }
}

impl Keymap {
    pub fn new(overrides: &Overrides) -> Self {
        let mut chosen = Vec::new();
        let mut shortcuts: Vec<(bool, &[&str], Shortcut)> = DEFAULTS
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
                    return Some((false, default.keys, shortcut));
                };
                let (keys, label) = match binding {
                    Binding::Removed => return None,
                    Binding::One(key) => parse(std::slice::from_ref(key)),
                    Binding::Many(keys) => parse(keys),
                };
                chosen.push((default.mode, keys.clone()));
                shortcut.rebind(keys, label, binding.clone());
                Some((true, default.keys, shortcut))
            })
            .collect();
        // Stable: the user's own come first, each group in the table's order.
        shortcuts.sort_by_key(|(own, ..)| !own);
        Self(
            shortcuts
                .into_iter()
                .map(|(own, defaults, mut shortcut)| {
                    if !own {
                        shortcut.give_way(defaults, &chosen);
                    }
                    shortcut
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
        self.0
            .iter()
            .find(|other| other.id != id && overlap(other.mode, mode) && keys.clash(&other.keys))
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
            loop {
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
                if self.pending.len() == char.len_utf8() {
                    break;
                }
                // A sequence that failed starts again from this key.
                self.pending.clear();
                self.pending.push(char);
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
    fn a_key_the_user_chose_wins_over_another_default_whatever_the_order() {
        let chose = |id: &str, key: &str| {
            let mut overrides = Overrides::default();
            overrides.set(id, Binding::One(key.to_owned()));
            Keymap::new(&overrides)
        };
        let read = |keymap: &Keymap, keys: &str, mode| {
            let mut reader = ShortcutReader::default();
            let now = Instant::now();
            keys.chars()
                .filter_map(|key| reader.read(press(key), mode, keymap, now))
                .last()
        };

        let swapped = chose("swapPanels", "zD");
        assert_eq!(
            read(&swapped, "zD", Mode::Folder),
            Some(Command::SwapPanels)
        );
        assert_eq!(swapped.help_key("toggleShowDates"), "");

        let wrapped = chose("fileDiffToggleWrap", "y");
        assert_eq!(
            read(&wrapped, "y", Mode::File),
            Some(Command::ToggleDiffWrap)
        );
        assert_eq!(wrapped.help_key("fileDiffYankHunk"), "");
        assert_eq!(read(&wrapped, "y", Mode::Folder), Some(Command::YankPath));
        assert_eq!(wrapped.help_key("yankPath"), "y");

        let helped = chose("showHelp", "h");
        for mode in [Mode::Folder, Mode::File] {
            assert_eq!(read(&helped, "h", mode), Some(Command::OpenHelp));
        }
        assert_eq!(helped.help_key("collapse"), "←");
        assert_eq!(helped.help_key("fileDiffScrollLeft"), "←");

        // A single key would never arrive past the sequences it starts.
        let z = chose("delete", "z");
        assert_eq!(read(&z, "z", Mode::Folder), Some(Command::Delete));
        assert_eq!(z.help_key("viewportCenter"), "");

        let longer = chose("delete", "]cx");
        assert_eq!(read(&longer, "]cx", Mode::Folder), Some(Command::Delete));
        assert_eq!(longer.help_key("nextDiff"), "");

        let refreshless = chose("delete", "r");
        assert_eq!(read(&refreshless, "r", Mode::Folder), Some(Command::Delete));
        assert_eq!(read(&refreshless, "r", Mode::File), Some(Command::Refresh));
        assert_eq!(refreshless.help_key("refresh"), "");
    }

    #[test]
    fn two_keys_the_user_chose_keep_the_order_of_the_table() {
        let mut overrides = Overrides::default();
        overrides.set("yankPath", Binding::One("x".to_owned()));
        overrides.set("delete", Binding::One("x".to_owned()));
        let keymap = Keymap::new(&overrides);

        let read =
            ShortcutReader::default().read(press('x'), Mode::Folder, &keymap, Instant::now());

        assert_eq!(read, Some(Command::YankPath));
        assert_eq!(keymap.help_key("delete"), "x");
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
