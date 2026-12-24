use std::ops::Range;

pub fn replace_lines(target: &[&[u8]], lines: Range<usize>, source: &[&[u8]]) -> Vec<u8> {
    let newline: &[u8] = match target.first() {
        Some(line) if line.ends_with(b"\r\n") => b"\r\n",
        _ => b"\n",
    };
    let mut content = Vec::new();
    for line in target[..lines.start]
        .iter()
        .chain(source)
        .chain(&target[lines.end..])
    {
        if !content.is_empty() && !content.ends_with(b"\n") {
            content.extend_from_slice(newline);
        }
        content.extend_from_slice(line);
    }
    content
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::split_lines;

    fn replace(target: &str, lines: Range<usize>, source: &str) -> String {
        let content = replace_lines(
            &split_lines(target.as_bytes()),
            lines,
            &split_lines(source.as_bytes()),
        );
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
    }
}
