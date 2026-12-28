use std::borrow::Cow;
use std::ffi::OsStr;

use ratatui::buffer::Buffer;
use ratatui::text::Line;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

const LEAST_NAME: usize = 16;

const SOUND_MARKS: [char; 2] = ['\u{ff9e}', '\u{ff9f}'];

pub fn width(text: &str) -> usize {
    // Terminals give the half-width sound marks a column, as ratatui does.
    let marks = text.chars().filter(|char| SOUND_MARKS.contains(char));
    text.width() + marks.count()
}

pub fn line_width(line: &Line) -> usize {
    line.spans.iter().map(|span| width(&span.content)).sum()
}

// In one cell with its letter, a mark stays on screen once something else is drawn over the letter.
pub fn split_sound_marks(buffer: &mut Buffer) {
    for index in 0..buffer.content.len() {
        let symbol = buffer.content[index].symbol();
        let Some(at) = symbol.find(SOUND_MARKS).filter(|&at| at > 0) else {
            continue;
        };
        let (letter, marks) = (symbol[..at].to_owned(), symbol[at..].to_owned());
        buffer.content[index].set_symbol(&letter);
        for (offset, mark) in marks.chars().enumerate() {
            let mut cell = buffer.content[index].clone();
            cell.set_char(mark);
            if let Some(next) = buffer.content.get_mut(index + 1 + offset) {
                *next = cell;
            }
        }
    }
}

pub fn cut(text: &str, columns: usize) -> &str {
    let mut used = 0;
    for (start, cluster) in text.grapheme_indices(true) {
        used += width(cluster);
        if used > columns {
            return &text[..start];
        }
    }
    text
}

pub fn ellipsize(text: &str, columns: usize) -> Cow<'_, str> {
    if cut(text, columns).len() == text.len() {
        text.into()
    } else if columns == 0 {
        "".into()
    } else {
        format!("{}…", cut(text, columns - 1)).into()
    }
}

// A long path keeps its end, where the file's name is.
pub fn keep_end(path: &str, columns: usize) -> String {
    if width(path) <= columns {
        return path.to_owned();
    }
    if columns == 0 {
        return String::new();
    }
    let mut used = 1;
    let start = path
        .grapheme_indices(true)
        .rev()
        .take_while(|(_, cluster)| {
            used += width(cluster);
            used <= columns
        })
        .last()
        .map_or(path.len(), |(start, _)| start);
    format!("…{}", &path[start..])
}

// Two paths cut alike would pass for one: the cut then leaves what tells them apart.
pub fn keep_apart(paths: [&str; 2], columns: usize) -> [String; 2] {
    let short = paths.map(|path| keep_end(path, columns));
    if short[0] != short[1] || paths[0] == paths[1] {
        return short;
    }
    let [left, right] = paths.map(|path| path.graphemes(true).rev());
    let common: usize = left
        .zip(right)
        .take_while(|(left, right)| left == right)
        .map(|(cluster, _)| cluster.len())
        .sum();
    paths.map(|path| {
        let (own, shared) = path.split_at(path.len() - common);
        let own = keep_end(own, columns - width(shared).min(columns * 2 / 3));
        let shared = keep_ends(shared, columns.saturating_sub(width(&own)));
        format!("{own}{shared}")
    })
}

pub fn keep_ends(text: &str, columns: usize) -> String {
    if width(text) <= columns {
        return text.to_owned();
    }
    let end = keep_end(text, columns.div_ceil(2));
    format!("{}{end}", cut(text, columns - width(&end)))
}

// "What happened: /a/path", too long for its row, loses the start of the path, then the middle
// of the name, and what happened only when the name would be unreadable.
pub fn message(message: &str, columns: usize) -> Cow<'_, str> {
    if width(message) <= columns {
        return message.into();
    }
    let Some((said, path)) = message.split_once(": ") else {
        return ellipsize(message, columns);
    };
    let least = LEAST_NAME.min(width(path)).min(columns / 2);
    let said = ellipsize(said, columns.saturating_sub(least + 2));
    let room = columns.saturating_sub(width(&said) + 2);
    let name = &path[path.rfind(['/', '\\']).unwrap_or(0)..];
    let path = if width(name) < room {
        keep_end(path, room)
    } else {
        keep_ends(name.trim_start_matches(['/', '\\']), room)
    };
    format!("{said}: {path}").into()
}

pub fn pad(text: &str, columns: usize) -> String {
    let mut padded = cut(text, columns).to_owned();
    padded.extend(std::iter::repeat_n(' ', columns - width(&padded)));
    padded
}

pub fn wrap(text: &str, columns: usize, indent: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest = text;
    let mut prefix = "";
    loop {
        // Measuring all that is left for each line would make a long text endless.
        let fitting = cut(rest, columns.saturating_sub(width(prefix)));
        if fitting.len() == rest.len() {
            break;
        }
        let at_word = if rest[fitting.len()..].starts_with(' ') {
            Some(fitting.len())
        } else {
            fitting.rfind(' ')
        };
        let end = at_word.filter(|&end| end > 0).unwrap_or(fitting.len());
        if end == 0 {
            break;
        }
        lines.push(format!("{prefix}{}", &rest[..end]));
        rest = rest[end..].trim_start();
        prefix = indent;
    }
    lines.push(format!("{prefix}{rest}"));
    lines
}

pub fn escape(text: &str) -> Cow<'_, str> {
    if !text.chars().any(is_unsafe) {
        return text.into();
    }
    let mut escaped = String::with_capacity(text.len() + 8);
    for char in text.chars() {
        if is_unsafe(char) {
            escaped.extend(char.escape_default());
        } else {
            escaped.push(char);
        }
    }
    escaped.into()
}

pub fn name(name: &OsStr) -> String {
    escape(&name.to_string_lossy()).into_owned()
}

// Direction marks reorder the line around them, so a name could disguise itself.
fn is_unsafe(char: char) -> bool {
    char.is_control()
        || matches!(char, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_mark_gets_a_cell_of_its_own_in_the_style_of_its_letter() {
        let style = ratatui::style::Style::new().bg(ratatui::style::Color::Red);
        let mut buffer = Buffer::empty(ratatui::layout::Rect::new(0, 0, 4, 1));
        buffer.set_string(0, 0, "ｶﾞ|", style);

        split_sound_marks(&mut buffer);

        let cells: Vec<&str> = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert_eq!(cells, ["ｶ", "ﾞ", "|", " "]);
        assert_eq!(buffer.content[1].bg, ratatui::style::Color::Red);
    }

    #[test]
    fn text_is_measured_in_columns() {
        assert_eq!(width("ｶﾞﾊﾟ"), 4);
        assert_eq!(width("ﾞ"), 1);
        assert_eq!(cut("日本語", 5), "日本");
        assert_eq!(cut("e\u{301}te\u{301}", 1), "e\u{301}");
        assert_eq!(pad("日本", 5), "日本 ");
        assert_eq!(pad("abcdef", 3), "abc");
        assert_eq!(ellipsize("日本語", 5), "日本…");
        assert_eq!(ellipsize("abc", 3), "abc");
    }

    #[test]
    fn a_message_keeps_its_reason_and_shortens_its_name() {
        assert_eq!(message("Not undone: a.txt", 20), "Not undone: a.txt");
        assert_eq!(
            message("Not undone: abcdefghijklmnopqrst.txt", 30),
            "Not undone: abcdefghi…qrst.txt"
        );
        assert_eq!(message("No such file", 8), "No such…");
        assert_eq!(keep_ends("日本語日本語", 7), "日本…語");
    }

    #[test]
    fn long_lines_break_between_words() {
        assert_eq!(wrap("- one two three", 9, "  "), ["- one two", "  three"]);
        assert_eq!(wrap("abcdef", 4, ""), ["abcd", "ef"]);
        assert_eq!(wrap("abc", 0, ""), ["abc"]);
        assert_eq!(wrap("", 4, ""), [""]);
    }

    #[test]
    fn control_characters_never_reach_the_terminal() {
        assert_eq!(escape("a\x1b[31m\nb\u{202e}"), "a\\u{1b}[31m\\nb\\u{202e}");
        assert_eq!(escape("é 日"), "é 日");
    }
}
