use std::io;
use std::path::{Path, PathBuf};

use super::load::{Content, Document, MAX_SIZE, Text, ended_last_line, with_endings};
use crate::diff::{self, Block, Hunk};
use crate::engine::{Stop, Task, same_files};
use crate::model::Standing;
use crate::remote;
use crate::side::{Side, Sides};

#[derive(Clone)]
pub enum ThirdFile {
    Text(Text),
    // Binary, too large, or no file at all.
    Unshown,
    Missing,
    Failed(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Beside {
    Hunks { blocks: Vec<Block>, said: Vec<Said> },
    Whole(Standing),
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Said {
    pub standing: Standing,
    pub agreed: bool,
}

pub type Shown = Option<(Sides<Text>, Vec<Block>)>;

pub fn shown(content: &Content) -> Shown {
    match content {
        Content::Diff(Document { texts, blocks, .. }) => Some((texts.clone(), blocks.clone())),
        Content::Message(_) => None,
    }
}

pub fn load(
    paths: &Sides<PathBuf>,
    third: &Path,
    shown: Shown,
    task: &Task,
) -> Result<(ThirdFile, Beside), Stop> {
    let file = read(third);
    task.check()?;
    let beside = match (&file, shown) {
        (ThirdFile::Text(text), Some((texts, blocks))) => hunks(&texts, &blocks, text, task)?,
        (ThirdFile::Missing, _) => Beside::Whole(Standing::Missing),
        (ThirdFile::Failed(why), _) => Beside::Failed(why.clone()),
        (ThirdFile::Unshown, Some(_)) => Beside::Whole(Standing::Differs),
        (ThirdFile::Text(_) | ThirdFile::Unshown, None) => whole(paths, third, task)?,
    };
    Ok((file, beside))
}

pub fn hunks(
    texts: &Sides<Text>,
    blocks: &[Block],
    third: &Text,
    task: &Task,
) -> Result<Beside, Stop> {
    let [left, right] = with_endings(texts.as_ref()).into_array();
    let mut lines = third.lines();
    if let (Some(ended), Some(last)) = (ended_last_line(&lines, &left), lines.last_mut()) {
        *last = ended;
    }
    let apart = diff::diff_lines(&left, &lines, task)?;
    let hunks = diff::beside([&left, &right, &lines], blocks, &apart);
    let (blocks, said) = hunks
        .into_iter()
        .map(
            |Hunk {
                 block,
                 standing,
                 agreed,
             }| (block, Said { standing, agreed }),
        )
        .unzip();
    Ok(Beside::Hunks { blocks, said })
}

fn whole(paths: &Sides<PathBuf>, third: &Path, task: &Task) -> Result<Beside, Stop> {
    let mut unread = None;
    let equals = Sides::try_from_fn(|side| {
        let pair = Sides::new(paths[side].as_path(), third);
        match same_files(&pair, task) {
            Err(Stop::Cancelled) => Err(Stop::Cancelled),
            Err(Stop::Failed(why)) if paths[side].is_file() => {
                unread = Some(why);
                Ok(false)
            }
            result => Ok(result.unwrap_or(false)),
        }
    })?;
    let standing = match equals.into_array() {
        [true, true] => Standing::Same,
        [true, false] => Standing::Equals(Side::Left),
        [false, true] => Standing::Equals(Side::Right),
        [false, false] => match unread {
            Some(why) => return Ok(Beside::Failed(why)),
            None => Standing::Differs,
        },
    };
    Ok(Beside::Whole(standing))
}

fn read(path: &Path) -> ThirdFile {
    if let Err(Stop::Failed(why)) = remote::renew([path]) {
        return ThirdFile::Failed(why);
    }
    let failed = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => ThirdFile::Missing,
        _ => ThirdFile::Failed(format!("Cannot read the file: {error}")),
    };
    // A pipe or a device would block the read for ever.
    match std::fs::metadata(path) {
        Ok(found) if !found.is_file() || found.len() > MAX_SIZE => return ThirdFile::Unshown,
        Ok(_) => {}
        Err(error) => return failed(error),
    }
    match std::fs::read(path) {
        Ok(bytes) if diff::is_binary(&bytes) => ThirdFile::Unshown,
        Ok(bytes) => ThirdFile::Text(Text::new(bytes)),
        Err(error) => failed(error),
    }
}
