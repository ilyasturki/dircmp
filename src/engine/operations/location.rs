use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::directory::{Directory, THROUGH_LINK};
use super::files::Stamp;
use super::sync::Syncs;
use crate::engine::folder::{FileType, Identity};
use crate::engine::reason::{failed, refused};
use crate::engine::{Stop, Task};

// The links the scan followed, by path below the root, and what each led to.
pub(super) type Links = Arc<HashMap<PathBuf, Identity>>;

// An entry below a compared folder. The way down from it never goes through another link.
#[derive(Clone, Debug)]
pub(super) struct Location {
    pub root: PathBuf,
    pub relative: PathBuf,
    pub links: Links,
}

// An entry of a folder held open: what takes the folder's place meanwhile is not touched.
pub(super) struct Opened {
    folder: Directory,
    name: OsString,
    path: PathBuf,
}

#[derive(Clone, Copy)]
pub(super) struct At<'a> {
    pub folder: &'a Directory,
    pub name: &'a OsStr,
    // Only for messages: a staged entry is named after its destination.
    pub path: &'a Path,
}

impl Opened {
    pub fn at(&self) -> At<'_> {
        At {
            folder: &self.folder,
            name: &self.name,
            path: &self.path,
        }
    }
}

impl Location {
    // `path` holds no link.
    pub fn real(path: &Path) -> Self {
        let root = path.ancestors().last().unwrap_or(path);
        Self {
            root: root.to_owned(),
            relative: path.strip_prefix(root).unwrap_or(path).to_owned(),
            links: Links::default(),
        }
    }

    // One of the app's own, whose path is trusted.
    pub fn own(path: &Path) -> Self {
        Self {
            root: path.parent().unwrap_or(Path::new("")).to_owned(),
            relative: path.file_name().unwrap_or_default().into(),
            links: Links::default(),
        }
    }

    pub fn path(&self) -> PathBuf {
        self.root.join(&self.relative)
    }

    // None once a folder above it is gone.
    pub fn open(&self) -> Result<Option<Opened>, Stop> {
        let (folder, reached) = self.nearest()?;
        Ok((reached == self.folder()).then(|| self.within(folder)))
    }

    pub fn open_or_create(&self) -> Result<Opened, Stop> {
        let (mut folder, mut reached) = self.nearest()?;
        let missing = self
            .folder()
            .strip_prefix(&reached)
            .unwrap_or(Path::new(""));
        for name in missing {
            reached.push(name);
            folder = folder
                .create_folder(name, false)
                .and_then(|()| folder.inside(name))
                .map_err(|error| failed(&self.root.join(&reached), &error))?;
        }
        Ok(self.within(folder))
    }

    // The deepest folder above it that is there, and its path below the root.
    pub fn nearest(&self) -> Result<(Directory, PathBuf), Stop> {
        let mut folder = Directory::open(&self.root).map_err(|error| failed(&self.root, &error))?;
        let mut reached = PathBuf::new();
        for name in self.folder() {
            let below = reached.join(name);
            match enter(&folder, name, self.links.get(&below), || {
                self.root.join(&below)
            })? {
                Some(inside) => folder = inside,
                None => break,
            }
            reached = below;
        }
        Ok((folder, reached))
    }

    pub fn stamp(&self) -> Result<Stamp, Stop> {
        Ok(self
            .open()?
            .map_or(Stamp::Absent, |opened| Stamp::read(opened.at())))
    }

    pub fn copy_to(&self, to: At, task: &Task, syncs: &mut Syncs) -> Result<(), Stop> {
        let from = self
            .open()?
            .ok_or_else(|| refused(&self.path(), "No longer there"))?;
        super::files::copy(from.at(), to, &self.relative, &self.links, task, syncs)
    }

    fn folder(&self) -> &Path {
        self.relative.parent().unwrap_or(Path::new(""))
    }

    // `folder` is the one that holds it.
    pub fn within(&self, folder: Directory) -> Opened {
        Opened {
            folder,
            name: self.relative.file_name().unwrap_or_default().to_owned(),
            path: self.path(),
        }
    }
}

// None: nothing has that name.
pub(super) fn enter(
    folder: &Directory,
    name: &OsStr,
    followed: Option<&Identity>,
    path: impl Fn() -> PathBuf,
) -> Result<Option<Directory>, Stop> {
    let entered = match followed {
        Some(identity) => folder.through(name, identity),
        None => folder.inside(name),
    };
    match entered {
        Ok(inside) => Ok(Some(inside)),
        Err(error) if error.kind() == ErrorKind::NotFound && followed.is_none() => Ok(None),
        Err(error) => {
            let is_link = folder
                .find(name)
                .is_ok_and(|found| found.file_type == FileType::Symlink);
            Err(match followed {
                None if is_link => refused(&path(), THROUGH_LINK),
                _ => failed(&path(), &error),
            })
        }
    }
}
