use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use super::Failure;
use crate::diff;
use crate::model::{Comparison, Counts};
use crate::side::{Side, Sides};

pub(super) fn folders(
    out: &mut impl Write,
    comparison: &Comparison,
    stat: bool,
) -> Result<ExitCode, Failure> {
    let counts = comparison.counts(Comparison::ROOT);
    if stat {
        writeln!(out, "{}", summary(counts))?;
    }
    Ok(ExitCode::from(u8::from(counts.total() > 0)))
}

pub(super) fn files(
    out: &mut impl Write,
    files: &Sides<PathBuf>,
    stat: bool,
) -> Result<ExitCode, Failure> {
    let contents = Sides::try_from_fn(|side| diff::read(&files[side]))?;
    let different = contents[Side::Left] != contents[Side::Right];
    if stat {
        writeln!(
            out,
            "{}",
            if different { "1 modified" } else { "Identical" }
        )?;
    }
    Ok(ExitCode::from(u8::from(different)))
}

pub(super) fn summary(counts: &Counts) -> String {
    let parts: Vec<String> = [
        (counts.modified, "modified"),
        (counts.only[Side::Left], "only in left"),
        (counts.only[Side::Right], "only in right"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, label)| format!("{count} {label}"))
    .collect();
    if parts.is_empty() {
        "Identical".to_owned()
    } else {
        parts.join(", ")
    }
}
