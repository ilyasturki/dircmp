use std::io::{IsTerminal, stderr};
use std::process::ExitCode;

use super::args::Args;
use super::{Failure, print, report};

const USAGE: &str = "Usage: dircmp completions <shell>\n  Shells: bash, zsh, fish";

pub(super) fn run(args: &Args) -> Result<ExitCode, Failure> {
    let shell = args.paths.first().and_then(|shell| shell.to_str());
    let (script, hint) = match shell {
        Some("bash") => (
            include_str!("completions/dircmp.bash"),
            "Add to ~/.bashrc:\n  eval \"$(dircmp completions bash)\"",
        ),
        Some("zsh") => (
            include_str!("completions/dircmp.zsh"),
            "Add to ~/.zshrc:\n  eval \"$(dircmp completions zsh)\"",
        ),
        Some("fish") => (
            include_str!("completions/dircmp.fish"),
            "Run once:\n  dircmp completions fish > ~/.config/fish/completions/dircmp.fish",
        ),
        _ => return Err(USAGE.to_owned().into()),
    };
    let code = print(script)?;
    if stderr().is_terminal() {
        report(&format!("\n# {hint}"));
    }
    Ok(code)
}
