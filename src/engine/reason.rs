use std::io;
use std::path::Path;

use super::Stop;
use crate::text;

pub(crate) fn reason(error: &io::Error) -> String {
    if error.kind() == io::ErrorKind::PermissionDenied {
        return "Permission denied".to_owned();
    }
    let shown = error.to_string();
    match shown.rfind(" (os error ") {
        Some(end) => shown[..end].to_owned(),
        None => shown,
    }
}

pub(super) fn is_gone(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

pub(crate) fn failed(path: &Path, error: &io::Error) -> Stop {
    refused(path, &reason(error))
}

pub(crate) fn refused(path: &Path, why: &str) -> Stop {
    Stop::Failed(format!("{why}: {}", text::name(path.as_os_str())))
}
