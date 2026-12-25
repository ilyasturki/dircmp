use std::io;

use serde_json::{Map, Value};

use super::{Paths, read_json, update_json};
use crate::model::CompareOptions;

const FILE: &str = "config.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub date_locale: Option<String>,
    pub show_hints: bool,
    pub show_dates: bool,
    pub compare_dates: bool,
    pub compare_contents: bool,
    pub diff_command: Option<String>,
    pub nerd_font: bool,
    pub folders_first: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            date_locale: None,
            show_hints: true,
            show_dates: true,
            compare_dates: false,
            compare_contents: true,
            diff_command: None,
            nerd_font: true,
            folders_first: true,
        }
    }
}

impl Config {
    pub fn load(paths: &Paths) -> Self {
        let default = Self::default();
        let Some(file) = read_json(&paths.config.join(FILE)) else {
            return default;
        };
        let text = |key: &str| file.get(key).and_then(Value::as_str).map(str::to_owned);
        let flag = |key: &str, default| file.get(key).and_then(Value::as_bool).unwrap_or(default);
        Self {
            date_locale: text("dateLocale"),
            show_hints: flag("showHints", default.show_hints),
            show_dates: flag("showDates", default.show_dates),
            compare_dates: flag("compareDates", default.compare_dates),
            compare_contents: flag("compareContents", default.compare_contents),
            diff_command: text("diffCommand"),
            nerd_font: flag("nerdFont", default.nerd_font),
            folders_first: flag("dirsFirst", default.folders_first),
        }
    }

    /// Writes what differs from `before`, and leaves the rest of the file as it is.
    pub fn save(&self, before: &Config, paths: &Paths) -> io::Result<()> {
        let (old, new) = (before.entries(), self.entries());
        let changes = old
            .keys()
            .chain(new.keys())
            .filter(|&key| old.get(key) != new.get(key))
            .map(|key| (key.clone(), new.get(key).cloned()))
            .collect();
        update_json(&paths.config.join(FILE), changes, new)
    }

    fn entries(&self) -> Map<String, Value> {
        let mut file = Map::new();
        if let Some(locale) = &self.date_locale {
            file.insert("dateLocale".into(), locale.as_str().into());
        }
        file.insert("showHints".into(), self.show_hints.into());
        // Written only when off: a file of an earlier version is saved back as it was.
        if !self.show_dates {
            file.insert("showDates".into(), false.into());
        }
        file.insert("compareDates".into(), self.compare_dates.into());
        file.insert("compareContents".into(), self.compare_contents.into());
        if let Some(command) = &self.diff_command {
            file.insert("diffCommand".into(), command.as_str().into());
        }
        file.insert("nerdFont".into(), self.nerd_font.into());
        file.insert("dirsFirst".into(), self.folders_first.into());
        file
    }

    pub fn compare_options(&self) -> CompareOptions {
        CompareOptions {
            dates: self.compare_dates,
            contents: self.compare_contents,
        }
    }
}
