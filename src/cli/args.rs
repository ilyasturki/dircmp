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
    format: Option<String>,
    pub stat: bool,
    pub side_by_side: bool,
    pub follow_links: bool,
    only: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Format {
    #[default]
    Tree,
    Flat,
    Json,
}

impl Args {
    pub fn from_env() -> Result<Self, String> {
        let given: Vec<OsString> = std::env::args_os().skip(1).collect();
        let alone = given.len() == 1;
        let mut args =
            Self::parse(Parser::from_args(as_before(given))).map_err(|error| error.to_string())?;
        args.version &= alone;
        Ok(args)
    }

    fn parse(mut parser: Parser) -> Result<Self, lexopt::Error> {
        let mut args = Self::default();
        while let Some(arg) = parser.next()? {
            match arg {
                Arg::Short('h') => args.help = true,
                // 1.5.2 took it for nothing, and so printed the help when nothing else was given.
                Arg::Short('V') => {}
                Arg::Short('v') => args.version = true,
                Arg::Long("help") => args.help = switch(&mut parser, "--help")?,
                Arg::Long("version") => args.version = switch(&mut parser, "--version")?,
                Arg::Long("no-ignore" | "noIgnore") => {
                    args.no_ignore = switch(&mut parser, "--no-ignore")?
                }
                Arg::Long("ignore") => args.ignore.push(value(&mut parser, "--ignore")?),
                Arg::Long("format") => once(&mut args.format, &mut parser, "--format")?,
                Arg::Long("only") => once(&mut args.only, &mut parser, "--only")?,
                Arg::Long("stat") => args.stat = switch(&mut parser, "--stat")?,
                Arg::Long("no-stat") => args.stat = !switch(&mut parser, "--no-stat")?,
                Arg::Long("side-by-side") => {
                    args.side_by_side = switch(&mut parser, "--side-by-side")?;
                }
                Arg::Long("follow-symlinks" | "followSymlinks") => {
                    args.follow_links = switch(&mut parser, "--follow-symlinks")?;
                }
                Arg::Long("no-follow-symlinks" | "noFollowSymlinks") => {
                    args.follow_links = !switch(&mut parser, "--no-follow-symlinks")?;
                }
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

    pub fn format(&self) -> Result<Format, String> {
        match self.format.as_deref() {
            None | Some("tree") => Ok(Format::Tree),
            Some("flat") => Ok(Format::Flat),
            Some("json") => Ok(Format::Json),
            Some(format) => Err(format!(
                "Invalid --format value: \"{format}\". Must be one of: tree, flat, json"
            )),
        }
    }

    pub fn refuse_side_by_side(&self) -> Result<(), String> {
        if self.mode != Mode::Diff || !self.side_by_side {
            return Ok(());
        }
        let other = match self.format()? {
            _ if self.stat => "--stat",
            Format::Flat => "--format flat",
            Format::Json => "--format json",
            Format::Tree => return Ok(()),
        };
        Err(format!("--side-by-side cannot be used with {other}"))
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

// 1.5.2 took `-help` for the help.
fn as_before(mut given: Vec<OsString>) -> Vec<OsString> {
    for argument in given.iter_mut().take_while(|argument| *argument != "--") {
        if argument == "-help" {
            *argument = "--help".into();
        }
    }
    given
}

fn switch(parser: &mut Parser, option: &str) -> Result<bool, lexopt::Error> {
    match parser.optional_value() {
        None => Ok(true),
        Some(value) if value == "true" => Ok(true),
        Some(value) if value == "false" => Ok(false),
        Some(value) => Err(format!("Invalid value for {option}: {value:?}").into()),
    }
}

fn value(parser: &mut Parser, option: &str) -> Result<String, lexopt::Error> {
    if let Some(value) = parser.optional_value() {
        return value.string();
    }
    let missing = || lexopt::Error::from(format!("Missing value for {option}"));
    let value = parser.value().map_err(|_| missing())?;
    // `--ignore --stat` forgot the pattern: one starting with a dash is given as `--ignore=-x`.
    if value.as_encoded_bytes().starts_with(b"-") {
        return Err(missing());
    }
    value.string()
}

fn once(
    found: &mut Option<String>,
    parser: &mut Parser,
    option: &str,
) -> Result<(), lexopt::Error> {
    let value = value(parser, option)?;
    if found.replace(value).is_some() {
        return Err(format!("{option} can only be given once").into());
    }
    Ok(())
}
