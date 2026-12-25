use std::io;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::Value;

use super::{Paths, is_unreadable, read_json, update_json};

const FILE: &str = "keybindings.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Binding {
    Removed,
    One(String),
    Many(Vec<String>),
}

impl Binding {
    pub fn text(&self) -> String {
        match self {
            Binding::Removed => String::new(),
            Binding::One(key) => key.clone(),
            Binding::Many(keys) => keys.join(", "),
        }
    }

    fn from_json(value: Value) -> Option<Self> {
        match value {
            Value::Null => Some(Binding::Removed),
            // An empty key is no key: read as one, it would start every sequence.
            Value::String(key) if key.is_empty() => Some(Binding::Removed),
            Value::String(key) => Some(Binding::One(key)),
            Value::Array(keys) => {
                let mut keys: Vec<String> = keys
                    .into_iter()
                    .map(|key| match key {
                        Value::String(key) => Some(key),
                        _ => None,
                    })
                    .collect::<Option<_>>()?;
                let listed = keys.len();
                keys.retain(|key| !key.is_empty());
                Some(match keys.is_empty() && listed > 0 {
                    true => Binding::Removed,
                    false => Binding::Many(keys),
                })
            }
            _ => None,
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Binding::Removed => Value::Null,
            Binding::One(key) => key.as_str().into(),
            Binding::Many(keys) => keys.as_slice().into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overrides(Vec<(String, Binding)>);

impl Overrides {
    pub fn load(paths: &Paths) -> Self {
        Self(
            read_json(&paths.config.join(FILE))
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(id, value)| Some((id, Binding::from_json(value)?)))
                .collect(),
        )
    }

    pub fn unreadable(paths: &Paths) -> Option<String> {
        let path = paths.config.join(FILE);
        is_unreadable(&path)
            .then(|| format!("Default keys are used. Cannot read: {}", path.display()))
    }

    /// Writes the actions named by `changed`, and leaves the rest of the file as it is.
    pub fn save(&self, paths: &Paths, changed: &[&str]) -> io::Result<()> {
        let changes = changed
            .iter()
            .map(|&id| (id.to_owned(), self.get(id).map(Binding::to_json)))
            .collect();
        let whole = self
            .0
            .iter()
            .map(|(id, binding)| (id.clone(), binding.to_json()))
            .collect();
        update_json(&paths.config.join(FILE), changes, whole)
    }

    pub fn get(&self, id: &str) -> Option<&Binding> {
        self.0
            .iter()
            .find(|(known, _)| known == id)
            .map(|(_, binding)| binding)
    }

    pub fn set(&mut self, id: &str, binding: Binding) {
        match self.0.iter_mut().find(|(known, _)| known == id) {
            Some((_, current)) => *current = binding,
            None => self.0.push((id.to_owned(), binding)),
        }
    }

    pub fn reset(&mut self, id: &str) {
        self.0.retain(|(known, _)| known != id);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Keys {
    Any(Vec<Pattern>),
    Sequence(String),
}

impl Keys {
    // A key that starts a sequence never arrives on its own.
    pub fn clash(&self, other: &Keys) -> bool {
        let starts = |pattern: &Pattern, sequence: &str| {
            !pattern.ctrl
                && matches!(pattern.code, KeyCode::Char(char) if sequence.starts_with(char))
        };
        match (self, other) {
            (Keys::Any(mine), Keys::Any(theirs)) => mine.iter().any(|key| theirs.contains(key)),
            (Keys::Any(patterns), Keys::Sequence(sequence))
            | (Keys::Sequence(sequence), Keys::Any(patterns)) => {
                patterns.iter().any(|pattern| starts(pattern, sequence))
            }
            (Keys::Sequence(mine), Keys::Sequence(theirs)) => {
                mine.starts_with(theirs.as_str()) || theirs.starts_with(mine.as_str())
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Pattern {
    code: KeyCode,
    ctrl: bool,
}

impl Pattern {
    pub fn matches(&self, key: KeyEvent) -> bool {
        let code = match key.code {
            KeyCode::BackTab => KeyCode::Tab,
            code => code,
        };
        self.code == code && held_ctrl(key) == Some(self.ctrl)
    }
}

/// Whether Ctrl is held, or `None` for a chord with Alt, which no shortcut has.
pub(super) fn held_ctrl(key: KeyEvent) -> Option<bool> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.modifiers.contains(KeyModifiers::ALT) {
        // AltGr reaches Windows as Ctrl with Alt.
        true if ctrl && matches!(key.code, KeyCode::Char(c) if !c.is_alphanumeric()) => Some(false),
        true => None,
        false => Some(ctrl),
    }
}

enum Spelling {
    Key(Pattern),
    Sequence,
}

fn special(name: &str) -> Option<(KeyCode, &'static str)> {
    Some(match name.to_lowercase().as_str() {
        "up" => (KeyCode::Up, "↑"),
        "down" => (KeyCode::Down, "↓"),
        "left" => (KeyCode::Left, "←"),
        "right" => (KeyCode::Right, "→"),
        "tab" => (KeyCode::Tab, "Tab"),
        "enter" | "return" => (KeyCode::Enter, "Enter"),
        "escape" | "esc" => (KeyCode::Esc, "Esc"),
        "backspace" => (KeyCode::Backspace, "Backspace"),
        "delete" => (KeyCode::Delete, "Delete"),
        "space" => (KeyCode::Char(' '), "Space"),
        _ => return None,
    })
}

// The file's format counts UTF-16 units: an emoji is a sequence, not one key.
fn single(text: &str) -> Option<char> {
    text.chars()
        .next()
        .filter(|first| first.len_utf8() == text.len() && first.len_utf16() == 1)
}

fn parse_key(text: &str) -> (Spelling, String) {
    let key = |code, ctrl| Spelling::Key(Pattern { code, ctrl });
    if let Some((modifier, name)) = text.split_once('+')
        && modifier.eq_ignore_ascii_case("ctrl")
    {
        let code = single(&name.to_lowercase()).map_or(KeyCode::Null, KeyCode::Char);
        return (key(code, true), format!("Ctrl+{name}"));
    }
    if let Some((code, label)) = special(text) {
        return (key(code, false), label.to_owned());
    }
    match single(text) {
        Some(char) => (key(KeyCode::Char(char), false), text.to_owned()),
        None => (Spelling::Sequence, text.to_owned()),
    }
}

pub(super) fn parse<K: AsRef<str>>(keys: &[K]) -> (Keys, String) {
    let mut patterns = Vec::new();
    let mut labels = Vec::new();
    for text in keys {
        match parse_key(text.as_ref()) {
            (Spelling::Sequence, label) => return (Keys::Sequence(label.clone()), label),
            (Spelling::Key(pattern), label) => {
                patterns.push(pattern);
                labels.push(label);
            }
        }
    }
    (Keys::Any(patterns), labels.join("/"))
}

pub fn validate(binding: &Binding) -> Result<(), String> {
    match binding {
        Binding::Removed => Ok(()),
        Binding::One(key) => validate_key(key),
        Binding::Many(keys) if keys.is_empty() => Err("No keys specified".to_owned()),
        Binding::Many(keys) => keys.iter().try_for_each(|key| {
            let is_sequence =
                key.encode_utf16().count() > 1 && !key.contains('+') && special(key).is_none();
            if is_sequence {
                Err(format!(
                    "Sequences like \"{key}\" cannot be combined with other keys"
                ))
            } else {
                validate_key(key)
            }
        }),
    }
}

fn validate_key(key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("Empty key".to_owned());
    }
    if let Some((modifier, name)) = key.split_once('+') {
        let modifier = modifier.to_lowercase();
        return if modifier != "ctrl" {
            Err(format!("Unknown modifier \"{modifier}\""))
        } else if single(name).is_none() {
            Err(format!(
                "Modifier key must be a single character, got \"{name}\""
            ))
        } else {
            Ok(())
        };
    }
    let printable = key.bytes().all(|byte| (b' '..=b'~').contains(&byte));
    if special(key).is_some() || single(key).is_some() || printable {
        Ok(())
    } else {
        Err(format!("Invalid key \"{key}\""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(keys: &[&str]) -> Option<String> {
        let mut keys: Vec<String> = keys.iter().map(|&key| key.to_owned()).collect();
        let binding = match keys.len() {
            1 => Binding::One(keys.remove(0)),
            _ => Binding::Many(keys),
        };
        validate(&binding).err()
    }

    #[test]
    fn a_refused_key_says_why() {
        for (keys, expected) in [
            (&[""][..], "Empty key"),
            (&["Alt+x"], "Unknown modifier \"alt\""),
            (&["+"], "Unknown modifier \"\""),
            (
                &["ctrl+xy"],
                "Modifier key must be a single character, got \"xy\"",
            ),
            (&["éa"], "Invalid key \"éa\""),
            (&[], "No keys specified"),
            (
                &["a", "gg"],
                "Sequences like \"gg\" cannot be combined with other keys",
            ),
        ] {
            assert_eq!(message(keys).as_deref(), Some(expected), "{keys:?}");
        }
        for keys in [&["Ctrl+X"][..], &["ESC"], &["é"], &["zR"], &["j", "down"]] {
            assert_eq!(message(keys), None, "{keys:?}");
        }
    }

    #[test]
    fn a_sequence_in_a_list_wins_alone() {
        assert_eq!(
            parse(&["j", "gg", "k"]),
            (Keys::Sequence("gg".to_owned()), "gg".to_owned())
        );
        assert_eq!(parse(&["J", "Return", "ctrl+D"]).1, "J/Enter/Ctrl+D");
    }
}
