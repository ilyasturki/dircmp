use std::ffi::OsString;
use std::path::PathBuf;
use std::thread;

use crate::model::Root;
use crate::remote::Mounts;
use crate::side::Sides;
use crate::text;

pub(super) enum Target {
    Folders(Sides<Root>),
    Files(Sides<PathBuf>),
}

pub(super) fn resolve(args: Sides<&OsString>, mounts: &Mounts) -> Result<Target, String> {
    let roots = thread::scope(|threads| {
        let mut resolving = args.map(|arg| Some(threads.spawn(|| root(arg, mounts))));
        Sides::try_from_fn(
            |side| match resolving[side].take().map(|root| root.join()) {
                Some(Ok(root)) => root,
                Some(Err(panic)) => std::panic::resume_unwind(panic),
                None => Err(String::new()),
            },
        )
    })?;
    let are_files = Sides::try_from_fn(|side| {
        let root = &roots[side];
        let shown = match &root.label {
            Some(label) => text::escape(label).into_owned(),
            None => text::name(root.path.as_os_str()),
        };
        let found =
            std::fs::metadata(&root.path).map_err(|_| format!("Path not found: {shown}"))?;
        if found.is_dir() || found.is_file() {
            Ok(found.is_file())
        } else {
            Err(format!("Not a file or directory: {shown}"))
        }
    })?;
    match are_files.into_array() {
        [true, true] => Ok(Target::Files(roots.map(|root| root.path))),
        [false, false] => Ok(Target::Folders(roots)),
        _ => Err("Cannot compare a file with a directory".to_owned()),
    }
}

fn root(arg: &OsString, mounts: &Mounts) -> Result<Root, String> {
    if let Some(mounted) = mounts.root(arg) {
        return mounted;
    }
    let path = match arg.is_empty() {
        true => std::env::current_dir(),
        false => std::path::absolute(arg),
    };
    let path = path.map_err(|_| format!("Path not found: {}", text::name(arg)))?;
    Ok(Root {
        path: normalize(&path),
        ..Root::default()
    })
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
