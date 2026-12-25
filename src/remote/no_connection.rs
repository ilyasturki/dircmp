use std::path::Path;

use crate::engine::Stop;
use crate::text;

pub(crate) fn renew<'a>(_: impl IntoIterator<Item = &'a Path>) -> Result<(), Stop> {
    Ok(())
}

pub(crate) fn renew_if_old(_: &Path) -> Result<bool, Stop> {
    Ok(false)
}

pub(crate) fn is_any_open() -> bool {
    false
}

pub(crate) fn is_remote(_: &Path) -> bool {
    false
}

pub(crate) fn name(path: &Path) -> String {
    text::name(path.as_os_str())
}

pub(crate) fn mark_sent(_: &Path) {}

pub(crate) fn same_date(_: &Path, shown: i64, now: i64) -> bool {
    shown == now
}

pub(super) fn judge_dates(_: &Path, _: bool) {}
