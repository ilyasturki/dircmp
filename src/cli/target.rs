use std::ffi::OsString;
use std::path::PathBuf;
use std::thread;

use crate::model::Root;
use crate::remote::Mounts;
use crate::side::Sides;
use crate::text;

pub(super) enum Target {
    Folders(Sides<Root>, Option<Root>),
    Files(Sides<PathBuf>, Option<PathBuf>),
}

pub(super) fn resolve(args: &[OsString], mounts: &Mounts) -> Result<Target, String> {
    let roots: Vec<Root> = thread::scope(|threads| {
        let resolving: Vec<_> = args
            .iter()
            .map(|arg| threads.spawn(|| root(arg, mounts)))
            .collect();
        let roots: Vec<_> = resolving
            .into_iter()
            .map(|root| {
                root.join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect();
        roots.into_iter().collect::<Result<_, _>>()
    })?;
    let are_files: Vec<bool> = roots.iter().map(is_file).collect::<Result<_, _>>()?;
    let mut roots = roots.into_iter();
    let (Some(left), Some(right), third) = (roots.next(), roots.next(), roots.next()) else {
        return Err(String::new());
    };
    let roots = Sides::new(left, right);
    if are_files.iter().all(|&is_file| is_file) {
        let path = |root: Root| root.path;
        Ok(Target::Files(roots.map(path), third.map(path)))
    } else if are_files.contains(&true) {
        Err("Cannot compare a file with a directory".to_owned())
    } else {
        Ok(Target::Folders(roots, third))
    }
}

fn is_file(root: &Root) -> Result<bool, String> {
    let shown = match &root.label {
        Some(label) => text::escape(label).into_owned(),
        None => text::name(root.path.as_os_str()),
    };
    let found = std::fs::metadata(&root.path).map_err(|_| format!("Path not found: {shown}"))?;
    if found.is_dir() || found.is_file() {
        Ok(found.is_file())
    } else {
        Err(format!("Not a file or directory: {shown}"))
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
