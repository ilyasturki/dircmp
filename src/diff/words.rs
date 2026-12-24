use std::ops::Range;

use super::lines::fast_changes;
use super::myers;
use crate::engine::Task;

// Below this share of common characters two paired lines are unrelated: no word is singled out.
const SIMILARITY: f64 = 0.4;
// The old app's search (jsdiff's) is quadratic: longer lines get the fast one.
const FEW_WORDS: usize = 2000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Words {
    pub left: Vec<Range<usize>>,
    pub right: Vec<Range<usize>>,
}

pub fn words(left: &[u8], right: &[u8]) -> Words {
    let (left_words, right_words) = (split_words(left), split_words(right));
    let mut words = Words::default();
    let offsets = |tokens: &[&[u8]]| {
        let mut offsets = vec![0];
        offsets.extend(tokens.iter().scan(0, |end, token| {
            *end += token.len();
            Some(*end)
        }));
        offsets
    };
    let (left_offsets, right_offsets) = (offsets(&left_words), offsets(&right_words));
    let mut dropped = 0;
    let changes = if left_words.len() + right_words.len() > FEW_WORDS {
        fast_changes(&left_words, &right_words)
    } else {
        // Never stopped and never out of edits: nothing to report.
        myers::changes(&left_words, &right_words, FEW_WORDS, &Task::default())
            .ok()
            .flatten()
            .unwrap_or_default()
    };
    for (before, after) in changes {
        dropped += left_words[before.clone()]
            .iter()
            .map(|token| characters(token))
            .sum::<usize>();
        for (offsets, range, found) in [
            (&left_offsets, before, &mut words.left),
            (&right_offsets, after, &mut words.right),
        ] {
            if !range.is_empty() {
                found.push(offsets[range.start]..offsets[range.end]);
            }
        }
    }
    let (left_total, right_total) = (characters(left), characters(right));
    let total = left_total.max(right_total);
    let common = left_total - dropped;
    if total > 0 && (common as f64) < SIMILARITY * total as f64 {
        return Words::default();
    }
    words
}

fn characters(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .filter(|&&byte| byte & 0b1100_0000 != 0b1000_0000)
        .count()
}

#[derive(PartialEq, Eq)]
enum Class {
    Word,
    Space,
    Other,
}

// The letters the old app's word diff (jsdiff) held together.
fn class(char: char) -> Class {
    if char.is_ascii_alphanumeric()
        || matches!(char, '_' | '\u{ad}' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}'
            | '\u{f8}'..='\u{2c6}' | '\u{2c8}'..='\u{2d7}' | '\u{2de}'..='\u{2ff}'
            | '\u{1e00}'..='\u{1eff}')
    {
        Class::Word
    } else if char.is_whitespace() {
        Class::Space
    } else {
        Class::Other
    }
}

fn split_words(line: &[u8]) -> Vec<&[u8]> {
    let mut words = Vec::new();
    let mut start = 0;
    let mut offset = 0;
    let mut previous = None;
    for chunk in line.utf8_chunks() {
        let valid = chunk
            .valid()
            .char_indices()
            .map(|(at, char)| (at, class(char)));
        let invalid = (0..chunk.invalid().len()).map(|at| (chunk.valid().len() + at, Class::Other));
        for (at, class) in valid.chain(invalid) {
            let at = offset + at;
            let joins = previous.as_ref() == Some(&class) && class != Class::Other;
            if !joins && at > start {
                words.push(&line[start..at]);
                start = at;
            }
            previous = Some(class);
        }
        offset += chunk.valid().len() + chunk.invalid().len();
    }
    if start < line.len() {
        words.push(&line[start..]);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changed(left: &str, right: &str) -> (Vec<String>, Vec<String>) {
        let found = words(left.as_bytes(), right.as_bytes());
        let cut = |text: &str, ranges: &[Range<usize>]| {
            ranges
                .iter()
                .map(|range| text[range.clone()].to_owned())
                .collect()
        };
        (cut(left, &found.left), cut(right, &found.right))
    }

    #[test]
    fn changed_words_are_singled_out_in_similar_lines() {
        assert_eq!(
            changed("\"tags\": [\"a\"],", "\"tags\": [\"a\", \"b\"],"),
            (vec![], vec![", \"b\"".to_owned()])
        );
        assert_eq!(
            changed("let été = 1;", "let hiver = 1;"),
            (vec!["été".to_owned()], vec!["hiver".to_owned()])
        );
    }

    #[test]
    fn a_word_replaced_and_one_added_are_singled_out_apart() {
        assert_eq!(
            changed("[\"a\", \"jest\"],", "[\"a\", \"vitest\", \"vite\"],").1,
            ["vitest", ", \"vite\""]
        );
    }

    #[test]
    fn unrelated_lines_single_out_no_word() {
        assert_eq!(changed("alpha beta", "gamma(delta)"), (vec![], vec![]));
        assert_eq!(changed("", ""), (vec![], vec![]));
    }
}
