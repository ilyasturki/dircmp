use std::io;
use std::path::Path;
use std::time::Duration;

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

// Waits before each new look at what vanished while it was read: it may be renamed for a moment.
pub(super) const RENAMED_BACK: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_millis(1),
    Duration::from_millis(4),
    Duration::from_millis(16),
];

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
