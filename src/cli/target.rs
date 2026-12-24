use std::ffi::OsString;
use std::path::PathBuf;

use crate::model::Root;
use crate::side::Sides;
use crate::text;

pub(super) enum Target {
    Folders(Sides<Root>),
    Files(Sides<PathBuf>),
}

pub(super) fn resolve(args: Sides<&OsString>) -> Result<Target, String> {
    let paths = Sides::try_from_fn(|side| {
        std::path::absolute(args[side])
            .map(|path| normalize(&path))
            .map_err(|_| format!("Path not found: {}", text::name(args[side])))
    })?;
    let are_files = Sides::try_from_fn(|side| {
        let path = &paths[side];
        let shown = text::name(path.as_os_str());
        let metadata = std::fs::metadata(path).map_err(|_| format!("Path not found: {shown}"))?;
        if metadata.is_dir() || metadata.is_file() {
            Ok(metadata.is_file())
        } else {
            Err(format!("Not a file or directory: {shown}"))
        }
    })?;
    match are_files.into_array() {
        [true, true] => Ok(Target::Files(paths)),
        [false, false] => Ok(Target::Folders(paths.map(|path| Root {
            path,
            label: None,
            remote: None,
        }))),
        _ => Err("Cannot compare a file with a directory".to_owned()),
    }
}

// The pair file's name is a hash of the paths, `..` resolved by name as the old app did.
fn normalize(path: &std::path::Path) -> PathBuf {
    let mut normal = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                normal.pop();
            }
            std::path::Component::CurDir => {}
            part => normal.push(part),
        }
    }
    normal
}
