use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

#[derive(Clone, Debug)]
pub struct Matcher(Gitignore);

impl Matcher {
    pub fn new<P: AsRef<str>>(patterns: impl IntoIterator<Item = P>) -> Self {
        let mut builder = GitignoreBuilder::new("");
        let _ = builder.case_insensitive(cfg!(any(windows, target_os = "macos")));
        for pattern in patterns {
            let _ = builder.add_line(None, pattern.as_ref());
        }
        Self(builder.build().unwrap_or_else(|_| Gitignore::empty()))
    }

    pub fn none() -> Self {
        Self(Gitignore::empty())
    }

    pub fn is_ignored(&self, relative: &Path, is_folder: bool) -> bool {
        self.0.matched(relative, is_folder).is_ignore()
    }
}
