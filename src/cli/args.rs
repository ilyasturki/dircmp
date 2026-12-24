use std::ffi::OsString;

use lexopt::{Arg, Parser, ValueExt};

use crate::model::Status;
use crate::side::Side;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Interactive,
    Diff,
    Check,
    Completions,
}

#[derive(Debug, Default)]
pub(super) struct Args {
    pub mode: Mode,
    pub paths: Vec<OsString>,
    pub help: bool,
    pub version: bool,
    pub no_ignore: bool,
    pub ignore: Vec<String>,
    pub format: Option<String>,
    pub stat: bool,
    pub follow_links: bool,
    only: Option<String>,
}

impl Args {
    pub fn from_env() -> Result<Self, String> {
        Self::parse(Parser::from_env()).map_err(|error| error.to_string())
    }

    fn parse(mut parser: Parser) -> Result<Self, lexopt::Error> {
        let mut args = Self::default();
        while let Some(arg) = parser.next()? {
            match arg {
                Arg::Short('h') | Arg::Long("help") => args.help = true,
                Arg::Short('v') | Arg::Long("version") => args.version = true,
                Arg::Long("no-ignore") => args.no_ignore = true,
                Arg::Long("ignore") => args.ignore.push(parser.value()?.string()?),
                Arg::Long("format") => args.format = Some(parser.value()?.string()?),
                Arg::Long("only") => args.only = Some(parser.value()?.string()?),
                Arg::Long("stat") => args.stat = true,
                Arg::Long("follow-symlinks") => args.follow_links = true,
                Arg::Value(value) => {
                    let first = args.mode == Mode::Interactive && args.paths.is_empty();
                    match value.to_str() {
                        Some("diff") if first => args.mode = Mode::Diff,
                        Some("check") if first => args.mode = Mode::Check,
                        Some("completions") if first => args.mode = Mode::Completions,
                        _ => args.paths.push(value),
                    }
                }
                _ => return Err(arg.unexpected()),
            }
        }
        Ok(args)
    }

    pub fn only(&self) -> Result<Option<Status>, String> {
        let Some(only) = &self.only else {
            return Ok(None);
        };
        match only.as_str() {
            "modified" => Ok(Some(Status::Modified)),
            "left-only" | "only-left" => Ok(Some(Status::Only(Side::Left))),
            "right-only" | "only-right" => Ok(Some(Status::Only(Side::Right))),
            _ => Err(format!(
                "Invalid --only value: \"{only}\". Must be one of: modified, left-only, right-only"
            )),
        }
    }
}
