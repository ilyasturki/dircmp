mod args;
mod check;
mod completions;
mod diff;
mod target;

use std::io::{self, IsTerminal, Write, stderr, stdout};
use std::process::ExitCode;
use std::sync::Arc;

use args::{Args, Mode};
use target::Target;

use crate::engine::{self, Matcher, Request, ScanOptions, Stop, Task};
use crate::model::{CompareOptions, Comparison, Root};
use crate::remote::Mounts;
use crate::settings::{IgnorePatterns, PairFile, Paths};
use crate::side::Sides;
use crate::text;
use crate::ui::file::{FilePair, FileScreen};
use crate::ui::folder::FolderScreen;
use crate::ui::{Exit, Launch, Shared, View};

const HELP: &str = include_str!("help/main.txt");
const DIFF_HELP: &str = include_str!("help/diff.txt");
const CHECK_HELP: &str = include_str!("help/check.txt");
const USAGE: &str = "Usage: dircmp [diff|check] <left-dir> <right-dir>
Run 'dircmp --help' for more information.";

pub fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(Failure::Output(error)) if error.kind() == io::ErrorKind::BrokenPipe => {
            ExitCode::SUCCESS
        }
        Err(Failure::Output(error)) => fail(&error.to_string()),
        Err(Failure::Message(message)) => fail(&message),
    }
}

fn fail(message: &str) -> ExitCode {
    report(message);
    ExitCode::FAILURE
}

fn report(message: &str) {
    let plain = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
    if stderr().is_terminal() && !plain {
        eprintln!("\x1b[31m{message}\x1b[0m");
    } else {
        eprintln!("{message}");
    }
}

enum Failure {
    Message(String),
    Output(io::Error),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Failure::Output(error)
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Failure::Message(message)
    }
}

impl From<Stop> for Failure {
    fn from(stop: Stop) -> Self {
        Failure::Message(text::escape(&stop.to_string()).into_owned())
    }
}

fn run() -> Result<ExitCode, Failure> {
    let args = Args::from_env()?;
    if args.version {
        return print(concat!(env!("CARGO_PKG_VERSION"), "\n"));
    }
    if args.mode == Mode::Completions {
        return completions::run(&args);
    }
    if args.help || args.paths.is_empty() {
        return print(match args.mode {
            Mode::Diff if args.help => DIFF_HELP,
            Mode::Check if args.help => CHECK_HELP,
            _ => HELP,
        });
    }
    let [left, right] = args.paths.as_slice() else {
        return Err(USAGE.to_owned().into());
    };
    let (only, format) = (args.only()?, args.format()?);
    let mounts = Mounts::default();
    let target = target::resolve(Sides::new(left, right), &mounts)?;
    let mut out = io::BufWriter::new(stdout().lock());
    let code = match (args.mode, &target) {
        (Mode::Diff, Target::Files(files)) => diff::files(&mut out, files)?,
        (Mode::Check, Target::Files(files)) => check::files(&mut out, files, args.stat)?,
        (Mode::Diff, Target::Folders(roots)) => {
            let comparison = compare(roots, &args)?;
            match args.stat {
                true => diff::summary(&mut out, &comparison, only)?,
                false => diff::folders(&mut out, &comparison, format, only)?,
            }
        }
        (Mode::Check, Target::Folders(roots)) => {
            let comparison = compare(roots, &args)?;
            check::folders(&mut out, &comparison, args.stat)?
        }
        (Mode::Interactive | Mode::Completions, _) => {
            drop(out);
            mounts.leave_signals();
            return open(&target, args);
        }
    };
    out.flush()?;
    Ok(code)
}

fn print(content: &str) -> Result<ExitCode, Failure> {
    let mut out = stdout().lock();
    out.write_all(content.as_bytes())?;
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

fn compare(roots: &Sides<Root>, args: &Args) -> Result<Comparison, Failure> {
    let ignore = if args.no_ignore {
        Matcher::none()
    } else {
        let paths = Paths::from_env();
        let pair = PairFile::new(&paths, roots.as_ref().map(|root| root.path.as_path()));
        let saved = IgnorePatterns::load(&paths, &pair);
        Matcher::new(saved.iter().chain(args.ignore.iter().map(String::as_str)))
    };
    let request = Request {
        roots: roots.clone().map(Arc::new),
        scan: ScanOptions {
            ignore: Arc::new(ignore),
            follow_links: args.follow_links,
        },
        pairs: Vec::new(),
        compare: CompareOptions {
            dates: false,
            contents: true,
        },
    };
    let comparison = engine::run(&request, &Task::default())?;
    for (path, error) in comparison.errors() {
        report(&format!(
            "{}: {}",
            text::name(path.as_os_str()),
            text::escape(error)
        ));
    }
    Ok(comparison)
}

fn open(target: &Target, args: Args) -> Result<ExitCode, Failure> {
    let roots = match target {
        Target::Folders(roots) => roots.clone(),
        Target::Files(files) => files.clone().map(|path| Root {
            path,
            ..Root::default()
        }),
    };
    let mut shared = Shared::new(
        Paths::from_env(),
        Launch {
            roots,
            ignore: !args.no_ignore,
            extra_ignore: args.ignore,
            follow_links: args.follow_links,
        },
    );
    let first: Box<dyn View> = match target {
        Target::Folders(_) => {
            shared.rescan();
            Box::new(FolderScreen::default())
        }
        Target::Files(files) => Box::new(FileScreen::new(FilePair {
            paths: files.clone(),
            node: None,
        })),
    };
    Ok(match crate::ui::run(shared, first)? {
        Exit::Done => ExitCode::SUCCESS,
        Exit::Signal(signal) => ExitCode::from(128 + u8::try_from(signal).unwrap_or_default()),
    })
}
