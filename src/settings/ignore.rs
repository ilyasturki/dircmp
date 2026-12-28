use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::{Paths, update};
use crate::side::{Side, Sides};

const BOM: &[u8] = b"\xef\xbb\xbf";
const DEFAULTS: [&str; 3] = [".git", "node_modules", ".DS_Store"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IgnorePatterns {
    pub global: Vec<String>,
    pub pair: Vec<String>,
}

impl IgnorePatterns {
    pub fn load(paths: &Paths, pair: &PairFile) -> Self {
        Self {
            global: match std::fs::read(global_path(paths)) {
                Ok(raw) => parse(&raw),
                Err(_) => DEFAULTS.map(str::to_owned).into(),
            },
            pair: std::fs::read(&pair.path)
                .map(|raw| parse(&raw))
                .unwrap_or_default(),
        }
    }

    pub fn edit_global(paths: &Paths, edit: Edit) -> io::Result<()> {
        update(&global_path(paths), |old| {
            let defaults = lines(&DEFAULTS);
            Ok(Some(edit.applied(old.unwrap_or(defaults.as_bytes()))))
        })
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.global.iter().chain(&self.pair).map(String::as_str)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairFile {
    path: PathBuf,
    header: Vec<u8>,
}

impl PairFile {
    pub fn new(paths: &Paths, roots: Sides<&Path>) -> Self {
        let mut sorted = Side::ALL.map(|side| roots[side].as_os_str());
        sorted.sort_by_key(|path| utf16_order(path));
        let [first, second] = sorted.map(OsStr::as_encoded_bytes);

        let digest = Sha256::digest([first, second].join(&b'\n'));
        let mut key = String::new();
        for byte in &digest[..6] {
            let _ = write!(key, "{byte:02x}");
        }
        Self {
            path: paths.data.join("pairs").join(key + ".ignore"),
            header: [b"# left: ", first, b"\n# right: ", second, b"\n"].concat(),
        }
    }

    pub fn edit(&self, edit: Edit) -> io::Result<()> {
        update(&self.path, |old| {
            Ok(Some(edit.applied(old.unwrap_or(&self.header))))
        })
    }
}

/// A change to one pattern of a file, whose other lines stay as they are.
#[derive(Clone, Copy, Debug)]
pub enum Edit<'a> {
    Add(&'a str),
    Remove(&'a str),
    Replace(&'a str, &'a str),
}

impl Edit<'_> {
    fn applied(self, contents: &[u8]) -> Vec<u8> {
        let mut lines: Vec<Vec<u8>> = contents
            .split_inclusive(|&byte| byte == b'\n')
            .map(<[u8]>::to_vec)
            .collect();
        let holding = |pattern: &str| {
            lines.iter().position(|line| {
                let line = String::from_utf8_lossy(line);
                let line = trim(line.trim_end_matches(['\r', '\n']));
                !line.starts_with('#') && line == pattern
            })
        };
        let added = match self {
            Edit::Add(pattern) => holding(pattern).is_none().then_some(pattern),
            Edit::Remove(pattern) => {
                if let Some(at) = holding(pattern) {
                    lines.remove(at);
                }
                None
            }
            Edit::Replace(old, new) => match holding(old) {
                Some(at) => {
                    let line = &lines[at];
                    let bom: &[u8] = match line.starts_with(BOM) {
                        true => BOM,
                        false => b"",
                    };
                    let body = line.strip_suffix(b"\n").unwrap_or(line);
                    let body = body.strip_suffix(b"\r").unwrap_or(body);
                    lines[at] = [bom, new.as_bytes(), &line[body.len()..]].concat();
                    None
                }
                None => holding(new).is_none().then_some(new),
            },
        };
        if let Some(pattern) = added {
            let windows = contents.windows(2).any(|pair| pair == b"\r\n");
            let end: &[u8] = if windows { b"\r\n" } else { b"\n" };
            if let Some(last) = lines.last_mut().filter(|last| !last.ends_with(b"\n")) {
                last.extend_from_slice(end);
            }
            lines.push([pattern.as_bytes(), end].concat());
        }
        lines.concat()
    }
}

fn utf16_order(path: &OsStr) -> Vec<u16> {
    path.to_string_lossy().encode_utf16().collect()
}

fn global_path(paths: &Paths) -> PathBuf {
    paths.data.join("ignore")
}

fn lines(patterns: &[&str]) -> String {
    patterns.join("\n") + "\n"
}

fn parse(raw: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(raw)
        .split('\n')
        .map(trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

pub fn trim(line: &str) -> &str {
    // Files joined together each bring their byte order mark.
    let line = line.trim_start_matches(|char: char| char.is_whitespace() || char == '\u{feff}');
    let trimmed = line.trim_end();
    let backslashes = trimmed.len() - trimmed.trim_end_matches('\\').len();
    if backslashes % 2 == 1 && line[trimmed.len()..].starts_with(' ') {
        &line[..trimmed.len() + 1]
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_escaped_trailing_space_is_kept() {
        assert_eq!(
            parse(b"  a \r\n\n# note\nb\\ \nb\\\\ \n"),
            ["a", "b\\ ", "b\\\\"]
        );
    }
}
