use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::{Paths, write};
use crate::side::{Side, Sides};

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

    pub fn save_global(&self, paths: &Paths) -> io::Result<()> {
        write(&global_path(paths), lines(&self.global).as_bytes())
    }

    pub fn save_pair(&self, pair: &PairFile) -> io::Result<()> {
        let mut contents = pair.header.clone();
        contents.extend_from_slice(lines(&self.pair).as_bytes());
        write(&pair.path, &contents)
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

    pub fn append(&self, pattern: &str) -> io::Result<()> {
        let mut contents = match std::fs::read(&self.path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == io::ErrorKind::NotFound => self.header.clone(),
            Err(error) => return Err(error),
        };
        contents.extend_from_slice(pattern.as_bytes());
        contents.push(b'\n');
        write(&self.path, &contents)
    }
}

fn utf16_order(path: &OsStr) -> Vec<u16> {
    path.to_string_lossy().encode_utf16().collect()
}

fn global_path(paths: &Paths) -> PathBuf {
    paths.data.join("ignore")
}

fn lines(patterns: &[String]) -> String {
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

fn trim(line: &str) -> &str {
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
