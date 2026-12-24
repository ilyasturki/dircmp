use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::Metadata;
use std::path::{Path, PathBuf};

use super::Setting;
use super::files::{self, Stamp};
use crate::engine::reason::{failed, refused};
use crate::engine::{Stop, Task, contents};
use crate::side::{Side, Sides};

#[derive(Debug)]
pub(super) struct Step {
    pub path: PathBuf,
    pub source: Option<PathBuf>,
    pub shown: Stamp,
}

pub(super) struct Plan<'a> {
    roots: Sides<&'a Path>,
    to: Side,
    setting: &'a Setting,
    task: &'a Task,
    pub steps: Vec<Step>,
    lost: u32,
    listed: HashMap<PathBuf, HashSet<OsString>>,
}

#[derive(Default)]
struct Contents {
    files: u32,
    has_ignored: bool,
}

impl<'a> Plan<'a> {
    pub fn new(roots: Sides<&'a Path>, to: Side, setting: &'a Setting, task: &'a Task) -> Self {
        Self {
            roots,
            to,
            setting,
            task,
            steps: Vec::new(),
            lost: 0,
            listed: HashMap::new(),
        }
    }

    pub fn copy(&mut self, source: &Path, target: &Path) -> Result<(), Stop> {
        let path = self.roots[self.to.other()].join(source);
        let found = files::metadata(&path)?.ok_or_else(|| refused(&path, "No longer there"))?;
        self.put(source, &found, target)
    }

    pub fn delete(&mut self, target: &Path) -> Result<(), Stop> {
        let path = self.roots[self.to].join(target);
        let found = files::metadata(&path)?.ok_or_else(|| refused(&path, "No longer there"))?;
        self.lost += self.contents(target, &found)?.files;
        self.step(path, None);
        Ok(())
    }

    pub fn refuse_more_than(&self, announced: u32, path: &Path) -> Result<(), Stop> {
        if self.lost > announced {
            return Err(refused(
                path,
                "It holds more files than shown, refresh first",
            ));
        }
        Ok(())
    }

    fn put(&mut self, source: &Path, found: &Metadata, target: &Path) -> Result<(), Stop> {
        self.task.check()?;
        let from = self.roots[self.to.other()].join(source);
        let path = self.roots[self.to].join(target);
        let Some(replaced) = files::metadata(&path)? else {
            self.step(path, Some(from));
            return Ok(());
        };
        if self.setting.ignore.is_ignored(target, replaced.is_dir()) {
            return Ok(());
        }
        if !self.is_listed(&path)? {
            return Err(refused(&path, files::SPELLED_ALIKE));
        }
        if found.is_dir() && replaced.is_dir() {
            return self.merge(source, target);
        }
        if found.is_dir() || replaced.is_dir() {
            let contents = self.contents(target, &replaced)?;
            if contents.has_ignored {
                return Err(refused(
                    &path,
                    "It holds ignored files, which are never removed",
                ));
            }
            if !replaced.is_symlink() {
                self.lost += contents.files;
            }
        }
        if !self.same(&from, found, &path, &replaced)? {
            self.step(path, Some(from));
        }
        Ok(())
    }

    // Each folder is read once: a merge asks for all its names.
    fn is_listed(&mut self, path: &Path) -> Result<bool, Stop> {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Ok(true);
        };
        if !self.listed.contains_key(folder) {
            let names = files::names(folder).map_err(|error| failed(folder, &error))?;
            self.listed
                .insert(folder.to_owned(), names.into_iter().collect());
        }
        Ok(self.listed[folder].contains(name))
    }

    fn merge(&mut self, source: &Path, target: &Path) -> Result<(), Stop> {
        let from = self.roots[self.to.other()].join(source);
        let to = self.roots[self.to].join(target);
        let list = |folder: &Path| files::names(folder).map_err(|error| failed(folder, &error));
        let mut kept = HashSet::new();
        for name in list(&from)? {
            let source = source.join(&name);
            let target = self
                .partner(&source)
                .filter(|partner| partner.parent() == Some(target))
                .filter(|partner| {
                    let name = partner.file_name().unwrap_or_default();
                    from.join(name).symlink_metadata().is_err()
                })
                .map_or_else(|| target.join(&name), Path::to_owned);
            if let Some(found) = files::metadata(&from.join(&name))? {
                self.put(&source, &found, &target)?;
                kept.insert(target);
            }
        }
        for name in list(&to)? {
            let target = target.join(&name);
            if !kept.contains(&target) {
                self.remove(&target)?;
            }
        }
        Ok(())
    }

    pub fn remove(&mut self, target: &Path) -> Result<(), Stop> {
        let path = self.roots[self.to].join(target);
        let Some(found) = files::metadata(&path)? else {
            return Ok(());
        };
        if self.setting.ignore.is_ignored(target, found.is_dir()) {
            return Ok(());
        }
        let contents = self.contents(target, &found)?;
        if !contents.has_ignored {
            self.lost += contents.files;
            self.step(path, None);
            return Ok(());
        }
        for name in files::names(&path).map_err(|error| failed(&path, &error))? {
            self.remove(&target.join(name))?;
        }
        Ok(())
    }

    fn contents(&self, target: &Path, found: &Metadata) -> Result<Contents, Stop> {
        self.task.check()?;
        let folder = self.roots[self.to].join(target);
        let names = match found.is_dir().then(|| files::names(&folder)) {
            Some(Ok(names)) => names,
            _ => {
                return Ok(Contents {
                    files: 1,
                    has_ignored: false,
                });
            }
        };
        let mut contents = Contents::default();
        for name in names {
            let Some(found) = files::metadata(&folder.join(&name))? else {
                continue;
            };
            let target = target.join(name);
            if self.setting.ignore.is_ignored(&target, found.is_dir()) {
                contents.has_ignored = true;
            } else {
                let inside = self.contents(&target, &found)?;
                contents.files += inside.files;
                contents.has_ignored |= inside.has_ignored;
            }
        }
        Ok(contents)
    }

    fn partner(&self, source: &Path) -> Option<&Path> {
        self.setting
            .pairs
            .iter()
            .find(|pair| pair[self.to.other()] == source)
            .map(|pair| pair[self.to].as_path())
    }

    fn same(
        &self,
        from: &Path,
        found: &Metadata,
        path: &Path,
        replaced: &Metadata,
    ) -> Result<bool, Stop> {
        if found.is_symlink() && replaced.is_symlink() {
            return Ok(Stamp::read(from) == Stamp::read(path));
        }
        let alike = found.is_file()
            && replaced.is_file()
            && found.len() == replaced.len()
            && found.permissions() == replaced.permissions()
            && found.modified().ok() == replaced.modified().ok();
        Ok(alike && contents::same_files(&Sides::new(from, path), self.task)?)
    }

    fn step(&mut self, path: PathBuf, source: Option<PathBuf>) {
        self.steps.push(Step {
            shown: Stamp::read(&path),
            path,
            source,
        });
    }
}
