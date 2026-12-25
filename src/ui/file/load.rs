use std::collections::HashMap;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::beside::{self, Beside};
use crate::diff::{self, Block, Words};
use crate::engine::{Stop, Task};
use crate::line;
use crate::remote;
use crate::side::{Side, Sides};

pub const MAX_SIZE: u64 = 200_000_000;
// Word differences of longer lines are worked out here, off the screen thread.
pub const LONG_LINE: usize = 4096;
const MAX_WORDS_LINE: usize = 4_000_000;
pub const UNENDED: &[u8] = b"no newline at end of file";

#[derive(Clone)]
pub struct Text {
    pub bytes: Arc<Vec<u8>>,
    starts: Arc<Vec<usize>>,
}

impl Text {
    pub fn new(bytes: Vec<u8>) -> Self {
        let mut starts = vec![0];
        let mut end = 0;
        for line in bytes.split_inclusive(|&byte| byte == b'\n') {
            end += line.len();
            starts.push(end);
        }
        Self {
            bytes: Arc::new(bytes),
            starts: Arc::new(starts),
        }
    }

    pub fn len(&self) -> usize {
        self.starts.len() - 1
    }

    // The bytes those lines fill.
    pub fn span(&self, lines: &Range<usize>) -> Range<usize> {
        self.starts[lines.start]..self.starts[lines.end]
    }

    pub fn line(&self, index: usize) -> &[u8] {
        &self.bytes[self.starts[index]..self.starts[index + 1]]
    }

    pub fn shown(&self, index: usize) -> &[u8] {
        let line = self.line(index);
        line.strip_suffix(b"\n").unwrap_or(line)
    }

    pub fn lines(&self) -> Vec<&[u8]> {
        (0..self.len()).map(|line| self.line(line)).collect()
    }
}

pub struct Document {
    pub texts: Sides<Text>,
    pub blocks: Vec<Block>,
    pub words: HashMap<(usize, usize), Words>,
}

impl Document {
    /// Which of two lines with the same text lacks its newline, and where the note about it wraps.
    pub fn unended(
        &self,
        left: Option<usize>,
        right: Option<usize>,
        changed: bool,
        columns: usize,
    ) -> Option<(Side, Vec<usize>)> {
        let (left, right) = (left.filter(|_| changed)?, right?);
        let lines = Sides::new(left, right);
        let lines = Sides::from_fn(|side| self.texts[side].line(lines[side]));
        let unended = |side: Side| !lines[side].ends_with(b"\n");
        if unended(Side::Left) == unended(Side::Right)
            || text(lines[Side::Left]) != text(lines[Side::Right])
        {
            return None;
        }
        let side = Side::ALL.into_iter().find(|&side| unended(side))?;
        Some((side, line::breaks(UNENDED, columns)))
    }

    pub fn words(&self, left: usize, right: usize) -> Words {
        if let Some(words) = self.words.get(&(left, right)) {
            return words.clone();
        }
        let lines = [
            self.texts[Side::Left].shown(left),
            self.texts[Side::Right].shown(right),
        ];
        match lines.iter().all(|line| line.len() < LONG_LINE) {
            true => diff::words(lines[0], lines[1]),
            false => Words::default(),
        }
    }
}

pub enum Content {
    Diff(Document),
    Message(String),
}

pub struct Loaded {
    pub paths: Sides<PathBuf>,
    // Where each file really was before it was read, links followed.
    pub real: Sides<PathBuf>,
    pub content: Content,
    // Against the third file as it was last read.
    pub beside: Option<Beside>,
}

pub fn load(paths: &Sides<PathBuf>, third: Option<&Text>, task: &Task) -> Result<Loaded, Stop> {
    let real = Sides::from_fn(|side| {
        let path = &paths[side];
        path.canonicalize().unwrap_or_else(|_| path.clone())
    });
    let content = compare(paths, task)?;
    let beside = match (&content, third) {
        (Content::Diff(document), Some(third)) => Some(beside::hunks(
            &document.texts,
            &document.blocks,
            third,
            task,
        )?),
        _ => None,
    };
    Ok(Loaded {
        paths: paths.clone(),
        real,
        content,
        beside,
    })
}

fn compare(paths: &Sides<PathBuf>, task: &Task) -> Result<Content, Stop> {
    if let Err(Stop::Failed(why)) = remote::renew(Side::ALL.map(|side| paths[side].as_path())) {
        return Ok(Content::Message(why));
    }
    let mut contents = Sides::new(Vec::new(), Vec::new());
    for side in Side::ALL {
        match read(&paths[side], side) {
            Ok(bytes) => contents[side] = bytes,
            Err(message) => return Ok(Content::Message(message)),
        }
        task.check()?;
    }
    if Side::ALL
        .into_iter()
        .any(|side| diff::is_binary(&contents[side]))
    {
        return Ok(Content::Message("Binary file — cannot display diff".into()));
    }
    let document = document(contents, task)?;
    Ok(
        match document.blocks.is_empty() && document.texts[Side::Left].len() == 0 {
            true => Content::Message("Files are identical".into()),
            false => Content::Diff(document),
        },
    )
}

pub fn document(contents: Sides<Vec<u8>>, task: &Task) -> Result<Document, Stop> {
    let texts = contents.map(Text::new);
    let [left, right] = with_endings(texts.as_ref()).into_array();
    let blocks = diff::diff_lines(&left, &right, task)?;
    let mut words = HashMap::new();
    for block in &blocks {
        for (left, right) in block.left.clone().zip(block.right.clone()) {
            let lines = [
                texts[Side::Left].shown(left),
                texts[Side::Right].shown(right),
            ];
            let longest = lines[0].len().max(lines[1].len());
            if (LONG_LINE..=MAX_WORDS_LINE).contains(&longest) {
                task.check()?;
                words.insert((left, right), diff::words(lines[0], lines[1]));
            }
        }
    }
    Ok(Document {
        texts,
        blocks,
        words,
    })
}

pub fn with_endings(texts: Sides<&Text>) -> Sides<Vec<&[u8]>> {
    let mut lines = texts.map(Text::lines);
    let ended = Sides::from_fn(|side| ended_last_line(&lines[side], &lines[side.other()]));
    for side in Side::ALL {
        if let (Some(last), Some(ended)) = (lines[side].last_mut(), ended[side]) {
            *last = ended;
        }
    }
    lines
}

// An unended last line takes a matching ending from the other file, unless both end on its text.
pub fn ended_last_line<'a>(lines: &[&'a [u8]], others: &[&'a [u8]]) -> Option<&'a [u8]> {
    let (&last, above) = lines.split_last()?;
    if last.ends_with(b"\n") {
        return None;
    }
    let (&end, followed) = others.split_last()?;
    if text(end) == text(last) {
        return None;
    }
    // In a file that mixes endings, the one of the line above is the likeliest.
    let crlf = |line: &&[u8]| line.ends_with(b"\r\n");
    followed
        .iter()
        .copied()
        .filter(|other| text(other) == last)
        .min_by_key(|other| above.last().is_some_and(|above| crlf(above) != crlf(other)))
}

fn text(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

fn read(path: &Path, side: Side) -> Result<Vec<u8>, String> {
    let failed = |error: io::Error| {
        if error.kind() == io::ErrorKind::NotFound {
            format!("The {} file no longer exists", side.label())
        } else {
            format!("Cannot read the {} file: {error}", side.label())
        }
    };
    // A pipe or a device would block the read for ever.
    let metadata = std::fs::metadata(path).map_err(failed)?;
    if metadata.is_dir() {
        Err(format!("The {} side is a folder", side.label()))
    } else if !metadata.is_file() {
        Err(format!("The {} side is not a regular file", side.label()))
    } else if metadata.len() > MAX_SIZE {
        Err("File too large to diff inline".into())
    } else {
        std::fs::read(path).map_err(failed)
    }
}
