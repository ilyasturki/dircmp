use ratatui::style::{Color, Modifier, Style};

use crate::model::Status;

const CYAN: Color = Color::Cyan;
const GRAY: Color = Color::DarkGray;

pub const BORDER_FOCUSED: Color = CYAN;
pub const BORDER_UNFOCUSED: Color = GRAY;
pub const SELECTION_MARKER: Color = CYAN;
pub const KEYBINDING_KEY: Color = CYAN;
pub const SEARCH_PREFIX: Color = CYAN;
pub const STATUS_BAR_MODE: Color = CYAN;
pub const VERSION_HEADER: Color = CYAN;
pub const SEARCH_MATCH_BACKGROUND: Color = CYAN;
pub const SEARCH_MATCH_TEXT: Color = Color::Black;
pub const DIM_TEXT: Color = GRAY;
pub const DIM_SELECTED_BACKGROUND: Color = GRAY;
pub const ENTRY_MODIFIED: Color = Color::Yellow;
pub const ENTRY_ONLY: Color = Color::Green;
pub const ENTRY_SYMLINK: Color = CYAN;
pub const ENTRY_PAIRED: Color = Color::Magenta;
pub const ENTRY_PAIR_MARK: Color = Color::Magenta;
pub const ERROR_TEXT: Color = Color::Red;
pub const WARNING: Color = Color::Yellow;
pub const LOADING: Color = Color::Yellow;
pub const DIFF_ADDED_LINE: Color = Color::Green;
pub const DIFF_REMOVED_LINE: Color = Color::Yellow;
pub const DIFF_CHANGED_SEGMENT: Color = Color::Red;
pub const DIFF_ADDED_COUNT: Color = Color::Green;
pub const DIFF_REMOVED_COUNT: Color = Color::Red;
pub const DIFF_GUTTER_FOCUSED: Color = CYAN;
pub const BUTTON_CONFIRM: Color = Color::Green;
pub const BUTTON_CANCEL: Color = Color::Yellow;

pub const RESET: &str = "\x1b[0m";
pub const BOLD: &str = "\x1b[1m";
pub const DIM: &str = "\x1b[2m";

pub fn border(focused: bool) -> Color {
    if focused {
        BORDER_FOCUSED
    } else {
        BORDER_UNFOCUSED
    }
}

pub fn status(status: Status) -> Option<Color> {
    match status {
        Status::Identical => None,
        Status::Modified => Some(ENTRY_MODIFIED),
        Status::Only(_) => Some(ENTRY_ONLY),
    }
}

pub fn ansi(color: Color) -> &'static str {
    match color {
        Color::Black => "\x1b[30m",
        Color::Red => "\x1b[31m",
        Color::Green => "\x1b[32m",
        Color::Yellow => "\x1b[33m",
        Color::Magenta => "\x1b[35m",
        Color::Cyan => "\x1b[36m",
        Color::DarkGray => "\x1b[90m",
        _ => "",
    }
}

pub fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}
