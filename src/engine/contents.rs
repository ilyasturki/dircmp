use std::fs::File;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use super::folder::{open_file, read_at};
use super::reason::{failed, reason};
use super::workers::for_each;
use super::{Stop, Task};
use crate::model::{Comparison, Contents, Kind, NodeId};
use crate::side::{Side, Sides};

const CHUNK: usize = 64 * 1024;
const LARGE_CHUNK: usize = 1024 * 1024;
const LARGE: u64 = 32 * LARGE_CHUNK as u64;

type ReadFailure = (Side, io::Error);
type Buffers = Sides<Vec<u8>>;

fn buffers(length: usize) -> Buffers {
    Sides::from_fn(|_| vec![0; length])
}

struct Candidate {
    id: NodeId,
    size: u64,
}

pub(super) fn compare_contents(comparison: &mut Comparison, task: &Task) -> Result<(), Stop> {
    let (large, small): (Vec<_>, Vec<_>) = comparison
        .nodes()
        .filter_map(|id| Some((id, same_size(comparison, id)?)))
        .map(|(id, size)| Candidate { id, size })
        .partition(|candidate| candidate.size > LARGE);
    let paths = |id| Sides::from_fn(|side| comparison.absolute_path(id, side));
    let found = Mutex::new(Vec::new());
    let record = |id, result| {
        task.add_compared(1);
        if !matches!(result, Ok(true)) {
            found
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((id, result));
        }
    };
    for_each(
        small.len(),
        || buffers(CHUNK),
        |buffers, index| {
            let Candidate { id, size } = small[index];
            record(id, same_small(&paths(id), size, buffers, task)?);
            Ok(())
        },
    )?;
    for &Candidate { id, size } in &large {
        record(id, same_large(&paths(id), size, task)?);
    }
    let found = found.into_inner().unwrap_or_else(PoisonError::into_inner);
    for Candidate { id, .. } in small.iter().chain(&large) {
        comparison.set_contents(*id, Contents::Same);
    }
    for (id, result) in found {
        match result {
            Ok(true) => {}
            Ok(false) => comparison.set_contents(id, Contents::Different),
            Err((side, error)) => comparison.set_content_error(id, side, reason(&error)),
        }
    }
    Ok(())
}

fn same_size(comparison: &Comparison, id: NodeId) -> Option<u64> {
    let size = |side: Side| {
        let entry = comparison.entry(id, side)?;
        let tree = comparison.tree(side);
        (tree.kind(entry) == Kind::File).then(|| tree.size(entry))
    };
    let left = size(Side::Left)?;
    (size(Side::Right)? == left).then_some(left)
}

pub fn same_files<P: AsRef<Path>>(paths: &Sides<P>, task: &Task) -> Result<bool, Stop> {
    let paths = Sides::from_fn(|side| paths[side].as_ref().to_owned());
    let sizes = Sides::try_from_fn(|side| {
        let found = std::fs::metadata(&paths[side]);
        found
            .map(|found| found.len())
            .map_err(|error| failed(&paths[side], &error))
    })?;
    let (left, right) = (sizes[Side::Left], sizes[Side::Right]);
    // /proc and its like report no size: only reading tells.
    let size = left.min(right);
    if left != right && size != 0 {
        return Ok(false);
    }
    let result = if size > LARGE {
        same_large(&paths, size, task)
    } else {
        same_small(&paths, size, &mut buffers(CHUNK), task)
    };
    result?.map_err(|(side, error)| failed(&paths[side], &error))
}

fn same_small(
    paths: &Sides<PathBuf>,
    size: u64,
    buffers: &mut Buffers,
    task: &Task,
) -> Result<Result<bool, ReadFailure>, Stop> {
    let files = match open(paths) {
        Ok(files) => files,
        Err(failure) => return Ok(Err(failure)),
    };
    // What /proc and its like show as empty has contents all the same.
    let end = if size == 0 { u64::MAX } else { size };
    let mut offset = 0;
    while offset < end {
        task.check()?;
        match same_chunk(&files, offset, end - offset, buffers) {
            Ok(Some(0)) => break,
            Ok(Some(length)) => offset += length,
            Ok(None) => return Ok(Ok(false)),
            Err(failure) => return Ok(Err(failure)),
        }
    }
    Ok(Ok(true))
}

fn same_large(
    paths: &Sides<PathBuf>,
    size: u64,
    task: &Task,
) -> Result<Result<bool, ReadFailure>, Stop> {
    let files = match open(paths) {
        Ok(files) => files,
        Err(failure) => return Ok(Err(failure)),
    };
    let (differs, failed) = (AtomicBool::new(false), AtomicBool::new(false));
    let failure = Mutex::new(None);
    let chunk = LARGE_CHUNK as u64;
    for_each(
        usize::try_from(size.div_ceil(chunk)).unwrap_or(usize::MAX),
        || buffers(LARGE_CHUNK),
        |buffers, index| {
            task.check()?;
            if differs.load(Ordering::Relaxed) || failed.load(Ordering::Relaxed) {
                return Ok(());
            }
            match same_chunk(&files, index as u64 * chunk, chunk, buffers) {
                Ok(Some(_)) => {}
                Ok(None) => differs.store(true, Ordering::Relaxed),
                Err(error) => {
                    failed.store(true, Ordering::Relaxed);
                    *failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                }
            }
            Ok(())
        },
    )?;
    let failure = failure.into_inner().unwrap_or_else(PoisonError::into_inner);
    Ok(match failure {
        Some(failure) => Err(failure),
        None => Ok(!differs.into_inner()),
    })
}

fn same_chunk(
    files: &Sides<File>,
    offset: u64,
    most: u64,
    buffers: &mut Buffers,
) -> Result<Option<u64>, ReadFailure> {
    let mut lengths = [0; 2];
    for (side, length) in Side::ALL.into_iter().zip(&mut lengths) {
        let buffer = &mut buffers[side];
        let most = usize::try_from(most).map_or(buffer.len(), |most| most.min(buffer.len()));
        *length = fill(&files[side], &mut buffer[..most], offset).map_err(|error| (side, error))?;
    }
    let [left, right] = lengths;
    let same = buffers[Side::Left][..left] == buffers[Side::Right][..right];
    Ok(same.then_some(left as u64))
}

fn open(paths: &Sides<PathBuf>) -> Result<Sides<File>, ReadFailure> {
    Sides::try_from_fn(|side| open_file(&paths[side]).map_err(|error| (side, error)))
}

fn fill(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match read_at(file, &mut buffer[filled..], offset + filled as u64) {
            Ok(0) => break,
            Ok(length) => filled += length,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}
