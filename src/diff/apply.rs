use std::ops::Range;
use std::sync::Arc;

// A change to a file, described without building it: the screen thread never copies a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splice {
    pub at: Range<usize>,
    pub source: Arc<Vec<u8>>,
    pub from: Range<usize>,
}

impl Splice {
    pub fn apply(&self, target: &[u8]) -> Vec<u8> {
        replace_lines(target, self.at.clone(), &self.source[self.from.clone()])
    }
}

// `at` covers whole lines of `target`: every byte outside it is kept.
fn replace_lines(target: &[u8], at: Range<usize>, source: &[u8]) -> Vec<u8> {
    // The ending of the line replaced, or of the first line when that one has none.
    let replaced = &target[at.clone()];
    let ended = replaced.ends_with(b"\n").then_some(replaced);
    let first = target.split_inclusive(|&byte| byte == b'\n').next();
    let newline: &[u8] = match ended.or(first) {
        Some(line) if line.ends_with(b"\r\n") => b"\r\n",
        _ => b"\n",
    };
    let mut content = Vec::with_capacity(target.len() - at.len() + source.len() + 2);
    content.extend_from_slice(&target[..at.start]);
    for part in [source, &target[at.end..]] {
        if !part.is_empty() && !content.is_empty() && !content.ends_with(b"\n") {
            content.extend_from_slice(newline);
        }
        content.extend_from_slice(part);
    }
    content
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::split_lines;

    fn replace(target: &str, lines: Range<usize>, source: &str) -> String {
        let split = split_lines(target.as_bytes());
        let start = |line: usize| split[..line].iter().map(|line| line.len()).sum();
        let at = start(lines.start)..start(lines.end);
        let content = replace_lines(target.as_bytes(), at, source.as_bytes());
        String::from_utf8(content).unwrap()
    }

    #[test]
    fn copied_lines_leave_every_other_byte_alone() {
        assert_eq!(replace("a\r\nb\r\nc", 1..2, "B\r\n"), "a\r\nB\r\nc");
        assert_eq!(replace("x\nsame\n", 1..2, "same"), "x\nsame");
        assert_eq!(replace("x\nsame", 1..2, "same\n"), "x\nsame\n");
        assert_eq!(replace("a\nb\n", 1..1, "new\n"), "a\nnew\nb\n");
        assert_eq!(replace("a\r\nb", 2..2, "c"), "a\r\nb\r\nc");
        assert_eq!(replace("a\nb\n", 0..2, ""), "");
        assert_eq!(replace("x\ny\r\nz", 1..2, "Y"), "x\nY\r\nz");
    }
}
