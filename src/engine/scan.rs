use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use super::{Matcher, Stop, Task};
use crate::model::{Kind, Link, NewEntry, Root, Tree};

#[derive(Clone, Debug)]
pub struct ScanOptions {
    pub ignore: Arc<Matcher>,
    pub follow_links: bool,
}

pub fn scan(root: &Arc<Root>, options: &ScanOptions, task: &Task) -> Result<Tree, Stop> {
    let mut tree = Tree::new(root.clone(), PathBuf::new());
    let entries = list(root, Path::new(""), options, task)
        .map_err(|error| Stop::Failed(describe(&root.path, &error)))?;
    fill(&mut tree, entries, options, task)
}

pub fn scan_names(
    root: &Arc<Root>,
    parent: &Path,
    names: &[OsString],
    options: &ScanOptions,
    task: &Task,
) -> Result<Tree, Stop> {
    let mut tree = Tree::new(root.clone(), parent.to_path_buf());
    let folder = root.path.join(parent);
    fs::metadata(&folder).map_err(|error| Stop::Failed(describe(&folder, &error)))?;
    let entries = names
        .iter()
        .filter_map(|name| read_entry(root, &parent.join(name), name.clone(), options))
        .collect();
    fill(&mut tree, entries, options, task)
}

fn fill(
    tree: &mut Tree,
    entries: Vec<NewEntry>,
    options: &ScanOptions,
    task: &Task,
) -> Result<Tree, Stop> {
    let root = tree.root().clone();
    let mut pending = tree.set_children(Tree::ROOT, entries);
    while let Some(id) = pending.pop() {
        task.check()?;
        if tree.kind(id) != Kind::Folder {
            continue;
        }
        let relative = tree.relative_path(id);
        if options.follow_links && loops(&root.path, &relative) {
            tree.set_error(id, "Symlink cycle".to_owned());
            continue;
        }
        match list(&root, &relative, options, task) {
            Ok(entries) => pending.extend(tree.set_children(id, entries)),
            Err(error) => tree.set_error(id, reason(&error)),
        }
    }
    tree.sum_sizes();
    Ok(std::mem::replace(tree, Tree::new(root, PathBuf::new())))
}

fn list(
    root: &Root,
    relative: &Path,
    options: &ScanOptions,
    task: &Task,
) -> io::Result<Vec<NewEntry>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(root.path.join(relative))? {
        let name = item?.file_name();
        entries.extend(read_entry(root, &relative.join(&name), name, options));
    }
    task.add_scanned(entries.len() as u64);
    Ok(entries)
}

fn read_entry(
    root: &Root,
    relative: &Path,
    name: OsString,
    options: &ScanOptions,
) -> Option<NewEntry> {
    let path = root.path.join(relative);
    let mut entry = NewEntry {
        name,
        kind: Kind::Unreadable,
        size: 0,
        modified_ms: 0,
        link: None,
        error: None,
    };
    match fs::symlink_metadata(&path) {
        Ok(found) if options.ignore.is_ignored(relative, found.is_dir()) => return None,
        Ok(found) if found.is_symlink() => match fs::metadata(&path) {
            Ok(target) if options.follow_links => describe_into(&mut entry, &target),
            target => {
                entry.kind = Kind::Symlink;
                entry.size = found.len();
                entry.modified_ms = modified_ms(&found);
                entry.link = Some(Link {
                    target: fs::read_link(&path).unwrap_or_default(),
                    broken: target.is_err(),
                });
            }
        },
        Ok(found) => describe_into(&mut entry, &found),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => entry.error = Some(reason(&error)),
    }
    Some(entry)
}

fn describe_into(entry: &mut NewEntry, found: &Metadata) {
    entry.kind = if found.is_dir() {
        Kind::Folder
    } else if found.is_file() {
        Kind::File
    } else {
        Kind::Special
    };
    entry.size = if found.is_file() { found.len() } else { 0 };
    entry.modified_ms = modified_ms(found);
}

fn modified_ms(found: &Metadata) -> i64 {
    match found.modified() {
        Ok(time) => match time.duration_since(UNIX_EPOCH) {
            Ok(after) => after.as_millis() as i64,
            Err(before) => -(before.duration().as_nanos().div_ceil(1_000_000) as i64),
        },
        Err(_) => 0,
    }
}

fn loops(root: &Path, relative: &Path) -> bool {
    let Ok(target) = fs::canonicalize(root.join(relative)) else {
        return false;
    };
    relative
        .ancestors()
        .skip(1)
        .any(|ancestor| fs::canonicalize(root.join(ancestor)).is_ok_and(|path| path == target))
}

fn describe(path: &Path, error: &io::Error) -> String {
    format!("{}: {}", path.display(), reason(error))
}

fn reason(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::PermissionDenied => "Permission denied".to_owned(),
        _ => error.to_string(),
    }
}
