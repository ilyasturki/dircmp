mod args;
mod check;
mod completions;
mod diff;
mod side_by_side;
mod target;

use std::io::{self, IsTerminal, Write, stderr, stdout};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::thread;

use args::{Args, Format, Mode};
use target::Target;

use crate::engine::{self, Matcher, OldVersions, Request, ScanOptions, Stop, Task};
use crate::model::{CompareOptions, Comparison, Root, Status};
use crate::remote::{self, Mounts, Unsent};
use crate::settings::{IgnorePatterns, PairFile, Paths};
use crate::side::Sides;
use crate::text;
use crate::ui::file::{FilePair, FileScreen};
use crate::ui::folder::FolderScreen;
use crate::ui::{Exit, Launch, Shared, View};

const HELP: &str = include_str!("help/main.txt");
const DIFF_HELP: &str = include_str!("help/diff.txt");
const CHECK_HELP: &str = include_str!("help/check.txt");
const USAGE: &str = "Usage: dircmp <left-dir> <right-dir> [third-dir]
       dircmp diff|check <left-dir> <right-dir>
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
    match (args.mode, args.paths.len()) {
        (_, 2) | (Mode::Interactive, 3) => {}
        (Mode::Diff, 3) => return Err(two_only("diff").into()),
        (Mode::Check, 3) => return Err(two_only("check").into()),
        _ => return Err(USAGE.to_owned().into()),
    }
    let (only, format) = (args.only()?, args.format()?);
    args.refuse_side_by_side()?;
    let mounts = Mounts::default();
    let target = aside(|| target::resolve(&args.paths, &mounts));
    mounts.settle();
    let target = target?;
    if args.mode == Mode::Interactive {
        mounts.leave_signals();
        let ended = open(&target, args);
        // Closed or killed, the app does not wait for long.
        let hurried = matches!(ended, Ok((Exit::Signal(_), _)));
        let unsent = mounts.finish(hurried);
        let all_sent = report_unsent(&unsent);
        let (exit, old_versions) = ended?;
        if let Some(kept_in) = old_versions.and_then(|old| old.settle(&unsent)) {
            let kept_in = text::name(kept_in.as_os_str());
            report(&format!("What was there before is in {kept_in}"));
        }
        return Ok(match exit {
            Exit::Signal(signal) => ExitCode::from(128 + u8::try_from(signal).unwrap_or_default()),
            Exit::Done { all_sent: true } if all_sent => ExitCode::SUCCESS,
            Exit::Done { .. } => ExitCode::FAILURE,
        });
    }
    // Held back: an interrupted command prints no result.
    let mut out = Vec::new();
    let code = aside(|| report_on(&mut out, &target, &args, &mounts, only, format));
    mounts.settle();
    let code = code?;
    print_bytes(&out)?;
    Ok(code)
}

fn two_only(command: &str) -> String {
    format!(
        "dircmp {command} compares two folders or files, not three.
To compare three on screen: dircmp <left> <right> <third>"
    )
}

fn report_unsent(unsent: &[Unsent]) -> bool {
    for Unsent {
        label,
        files,
        kept_in,
        ..
    } in unsent
    {
        let label = text::escape(label);
        let kept_in = text::name(kept_in.as_os_str());
        let Some(files) = files else {
            report(&format!(
                "Some files may not have been sent to {label}, what is left of them is in {kept_in}"
            ));
            continue;
        };
        report(&format!("Not sent to {label}, kept in {kept_in}:"));
        for file in files {
            report(&format!("  {}", text::name(file.as_os_str())));
        }
    }
    unsent.is_empty()
}

// A signal goes to the main thread, and would wait there for a read of a mount to be answered.
fn aside<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    thread::scope(|threads| threads.spawn(work).join())
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn report_on(
    out: &mut Vec<u8>,
    target: &Target,
    args: &Args,
    mounts: &Mounts,
    only: Option<Status>,
    format: Format,
) -> Result<ExitCode, Failure> {
    let compare = |roots| compare(roots, args, mounts);
    Ok(match (args.mode, target) {
        (Mode::Diff, Target::Files(files, _)) if args.side_by_side => {
            side_by_side::files(out, files, side_by_side::width())?
        }
        (Mode::Diff, Target::Files(files, _)) => diff::files(out, files)?,
        (Mode::Check, Target::Files(files, _)) => check::files(out, files, args.stat)?,
        (Mode::Diff, Target::Folders(roots, _)) => {
            let comparison = compare(roots)?;
            match args.stat {
                true => diff::summary(out, &comparison, only)?,
                false if args.side_by_side => {
                    side_by_side::folders(out, &comparison, only, side_by_side::width())?
                }
                false => diff::folders(out, &comparison, format, only)?,
            }
        }
        (Mode::Check, Target::Folders(roots, _)) => {
            check::folders(out, &compare(roots)?, args.stat)?
        }
        (Mode::Interactive | Mode::Completions, _) => ExitCode::SUCCESS,
    })
}

fn print(content: &str) -> Result<ExitCode, Failure> {
    print_bytes(content.as_bytes())?;
    Ok(ExitCode::SUCCESS)
}

fn print_bytes(content: &[u8]) -> io::Result<()> {
    let mut out = stdout().lock();
    out.write_all(content)?;
    out.flush()
}

fn compare(roots: &Sides<Root>, args: &Args, mounts: &Mounts) -> Result<Comparison, Failure> {
    let ignore = if args.no_ignore {
        Matcher::none()
    } else {
        let paths = Paths::from_env();
        let pair = PairFile::new(&paths, roots.as_ref().map(Root::lasting_name));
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
    let comparison = engine::run(&request, &Task::default());
    mounts.settle();
    let comparison = comparison?;
    for (path, error) in comparison.errors() {
        report(&format!("{}: {}", remote::name(&path), text::escape(error)));
    }
    Ok(comparison)
}

fn open(target: &Target, args: Args) -> Result<(Exit, Option<OldVersions>), Failure> {
    let file = |path: PathBuf| Root {
        path,
        ..Root::default()
    };
    let (roots, third) = match target {
        Target::Folders(roots, third) => (roots.clone(), third.clone()),
        Target::Files(files, third) => (files.clone().map(file), third.clone().map(file)),
    };
    let mut shared = Shared::new(
        Paths::from_env(),
        Launch {
            roots,
            third,
            ignore: !args.no_ignore,
            extra_ignore: args.ignore,
            follow_links: args.follow_links,
        },
    );
    let first: Box<dyn View> = match target {
        Target::Folders(..) => {
            shared.rescan();
            Box::new(FolderScreen::default())
        }
        Target::Files(files, third) => Box::new(FileScreen::new(FilePair {
            paths: files.clone(),
            third: third.clone(),
            node: None,
        })),
    };
    Ok(crate::ui::run(shared, first)?)
}
