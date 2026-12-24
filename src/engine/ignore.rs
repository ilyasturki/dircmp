use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

#[derive(Clone, Debug)]
pub struct Matcher(Gitignore);

impl Matcher {
    pub fn new<P: AsRef<str>>(patterns: impl IntoIterator<Item = P>) -> Self {
        let mut builder = GitignoreBuilder::new("");
        let _ = builder.case_insensitive(cfg!(any(windows, target_os = "macos")));
        for pattern in patterns {
            for line in translate(pattern.as_ref()) {
                let _ = builder.add_line(None, &line);
            }
        }
        Self(builder.build().unwrap_or_else(|_| Gitignore::empty()))
    }

    pub fn none() -> Self {
        Self(Gitignore::empty())
    }

    pub fn is_ignored(&self, relative: &Path, is_folder: bool) -> bool {
        self.0.matched(relative, is_folder).is_ignore()
    }
}

// The `ignore` crate reads braces as alternatives and classes unlike git: rewrite what differs.
// A malformed pattern gives nothing, as in git.
fn translate(pattern: &str) -> Vec<String> {
    if pattern.starts_with('#') {
        return Vec::new();
    }
    let pattern = trim_spaces(pattern);
    let (negation, body) = match pattern.strip_prefix('!') {
        Some(body) => ("!", body),
        None => ("", pattern),
    };
    let (body, folder_only) = match body.strip_suffix('/') {
        Some(body) => (body, "/"),
        None => (body, ""),
    };
    // After a second `/`, git looks for a path that ends with one: there is none.
    if !folder_only.is_empty() && body.ends_with('/') {
        return Vec::new();
    }
    let (body, anchor) = match body.strip_prefix('/') {
        Some(body) => (body, "/"),
        None => (body, ""),
    };
    let has_slash = !anchor.is_empty() || body.contains('/');
    let chars: Vec<char> = body.chars().collect();
    match rewrite(&chars, has_slash) {
        Some(Rewritten::One(body)) => vec![format!("{negation}{anchor}{body}{folder_only}")],
        Some(Rewritten::Two(bodies)) => bodies
            .map(|body| format!("{negation}/{body}{folder_only}"))
            .into(),
        None => Vec::new(),
    }
}

enum Rewritten {
    One(String),
    Two([String; 2]),
}

fn rewrite(chars: &[char], has_slash: bool) -> Option<Rewritten> {
    let mut out = String::new();
    let mut literal_so_far = true;
    let mut index = 0;
    while let Some(&char) = chars.get(index) {
        index += 1;
        match char {
            '\\' => {
                let escaped = *chars.get(index)?;
                index += 1;
                if escaped == '\\' {
                    // As `\\\\`, the crate takes a last one for the escape of a `/` it dropped.
                    out += "[\0\\]";
                } else {
                    out.extend(['\\', escaped]);
                }
            }
            '{' | '}' => {
                out.extend(['\\', char]);
                continue;
            }
            '?' => out.push('?'),
            '[' => {
                let (class, length) = class(&chars[index..])?;
                out += &class;
                index += length;
            }
            '*' => {
                let start = index - 1;
                while chars.get(index) == Some(&'*') {
                    index += 1;
                }
                let rest = &chars[index..];
                let bounded_left = out.is_empty() || out.ends_with('/');
                // git compares the literal start of a path apart: stars after it count as leading.
                let after_literal = has_slash && literal_so_far && !bounded_left;
                let bounded_right = matches!(rest, [] | ['/', ..] | ['\\', '/', ..]);
                if index - start == 1 || !bounded_right || !(bounded_left || after_literal) {
                    out.push('*');
                } else if after_literal {
                    return after_literal_prefix(out, rest);
                } else {
                    out += "**";
                    if rest.first() == Some(&'\\') {
                        index += 1;
                    }
                }
            }
            _ => {
                out.push(char);
                continue;
            }
        }
        literal_so_far = false;
    }
    Some(Rewritten::One(out))
}

fn after_literal_prefix(head: String, rest: &[char]) -> Option<Rewritten> {
    let mut tail = match rest {
        [] => return Some(Rewritten::Two([format!("{head}*"), format!("{head}*/**")])),
        ['\\', _, tail @ ..] | [_, tail @ ..] => tail,
    };
    while let ['*', '*', '/', after @ ..] = tail {
        tail = after;
    }
    if tail == ['*', '*'] {
        return Some(Rewritten::One(format!("{head}*/**")));
    }
    let Rewritten::One(tail) = rewrite(tail, false)? else {
        return None;
    };
    Some(Rewritten::Two([
        format!("{head}{tail}"),
        format!("{head}*/**/{tail}"),
    ]))
}

// `chars` follows a `[`. The class is read as git reads it, then written without what the crate
// reads otherwise: it has no escapes inside a class.
fn class(chars: &[char]) -> Option<(String, usize)> {
    let negated = matches!(chars.first(), Some('!' | '^'));
    let start = usize::from(negated);
    let mut index = start;
    let mut ascii = [false; 128];
    let mut wide = String::new();
    let mut slash_written = false;
    let mut previous = None;
    let mut add = |from: char, to: char, wide: &mut String| {
        if from.is_ascii() && to.is_ascii() {
            if let Some(range) = ascii.get_mut(from as usize..=to as usize) {
                range.fill(true);
            }
        } else if from == to {
            wide.push(from);
        } else if from < to {
            wide.extend([from, '-', to]);
        }
    };
    loop {
        let mut char = *chars.get(index)?;
        if char == ']' && index > start {
            break;
        }
        let ranged_to = chars.get(index + 1).filter(|&&next| next != ']');
        match (char, previous, ranged_to) {
            ('-', Some(from), Some(&to)) => {
                index += 1;
                let mut to = to;
                if to == '\\' {
                    index += 1;
                    to = *chars.get(index)?;
                }
                slash_written |= to == '/';
                add(from, to, &mut wide);
                previous = None;
            }
            ('[', _, Some(':')) => {
                let close = index + 2 + chars.get(index + 2..)?.iter().position(|&c| c == ']')?;
                if close > index + 2 && chars[close - 1] == ':' {
                    let name: String = chars[index + 2..close - 1].iter().collect();
                    for &(from, to) in named_class(&name)? {
                        add(from, to, &mut wide);
                    }
                    index = close;
                    previous = None;
                } else {
                    add('[', '[', &mut wide);
                    previous = Some('[');
                }
            }
            _ => {
                if char == '\\' {
                    index += 1;
                    char = *chars.get(index)?;
                }
                slash_written |= char == '/';
                add(char, char, &mut wide);
                previous = Some(char);
            }
        }
        index += 1;
    }
    Some((written(negated, &ascii, &wide, slash_written), index + 1))
}

fn written(negated: bool, ascii: &[bool; 128], wide: &str, slash_written: bool) -> String {
    let has = |char: char| ascii[char as usize];
    let mut out = String::from(if negated { "[!" } else { "[" });
    // `]` only counts when first. Otherwise a NUL, which no name holds, keeps `!` from leading.
    out.push(if has(']') { ']' } else { '\0' });
    let plain = |code: u8| ascii[usize::from(code)] && !b"\0]-[!^/".contains(&code);
    let mut code = 0;
    while code < 128 {
        if !plain(code) {
            code += 1;
            continue;
        }
        let from = code;
        while code < 127 && plain(code + 1) {
            code += 1;
        }
        match code - from {
            0 => out.push(char::from(from)),
            1 => out.extend([char::from(from), char::from(code)]),
            _ => out.extend([char::from(from), '-', char::from(code)]),
        }
        code += 1;
    }
    out.extend(['[', '!', '^'].into_iter().filter(|&char| has(char)));
    out += wide;
    // The crate anchors a pattern with a `/` anywhere, as git does.
    if slash_written {
        out.push('/');
    }
    if has('-') {
        out.push('-');
    }
    out.push(']');
    out
}

fn named_class(name: &str) -> Option<&'static [(char, char)]> {
    Some(match name {
        "alnum" => &[('0', '9'), ('A', 'Z'), ('a', 'z')],
        "alpha" => &[('A', 'Z'), ('a', 'z')],
        "blank" => &[('\t', '\t'), (' ', ' ')],
        "cntrl" => &[('\0', '\x1f'), ('\x7f', '\x7f')],
        "digit" => &[('0', '9')],
        "graph" => &[('!', '~')],
        "lower" => &[('a', 'z')],
        "print" => &[(' ', '~')],
        "punct" => &[('!', '/'), (':', '@'), ('[', '`'), ('{', '~')],
        "space" => &[('\t', '\n'), ('\r', '\r'), (' ', ' ')],
        "upper" => &[('A', 'Z')],
        "xdigit" => &[('0', '9'), ('A', 'F'), ('a', 'f')],
        _ => return None,
    })
}

fn trim_spaces(pattern: &str) -> &str {
    let trimmed = pattern.trim_end_matches(' ');
    let backslashes = trimmed.len() - trimmed.trim_end_matches('\\').len();
    if backslashes % 2 == 1 && trimmed.len() < pattern.len() {
        &pattern[..trimmed.len() + 1]
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hides(pattern: &str, path: &str) -> bool {
        Matcher::new([pattern]).is_ignored(Path::new(path), false)
    }

    #[test]
    fn patterns_read_as_git_reads_them() {
        let cases = [
            ("{a,b}", "{a,b}", true),
            ("{a,b}", "a", false),
            ("x{1}", "x{1}", true),
            ("x\\{1}", "x{1}", true),
            ("x[{]1}", "x{1}", true),
            ("x[\\{]1}", "x\\1}", false),
            ("[\\]]", "]", true),
            ("[a-c-e]", "d", false),
            ("[a-c-e]", "-", true),
            ("[z-a]", "z", true),
            ("[!^]", "^", false),
            ("[^-]", "a", true),
            ("[![:alpha:]]", "1", true),
            ("a[/]b", "a/b", false),
            ("a**/b", "ab", true),
            ("a**/b", "a/x/b", true),
            ("a**/**", "a", false),
            ("a\\\\/", "a\\", false),
            ("d/a**", "d/a/x", true),
            ("[x", "[x", false),
        ];
        for (pattern, path, hidden) in cases {
            assert_eq!(hides(pattern, path), hidden, "{pattern} on {path}");
        }
        for pattern in [
            "**//", "/**//", "***//", "**\\//", "**/*//", "folder//", "//",
        ] {
            let hides = Matcher::new([pattern]).is_ignored(Path::new("folder"), true);
            assert!(!hides, "{pattern} on a folder");
        }
    }
}
