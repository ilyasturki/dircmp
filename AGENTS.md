# dircmp

Terminal TUI for comparing two directories side by side.

## Stack

- Rust, ratatui and crossterm, threads and channels (no async runtime)
- One crate: the library in `src/lib.rs`, a thin `src/main.rs`

## Commands

- `just dev [left] [right]` — run the app with throwaway settings, on copies of the fixtures by default
- `cargo build --release` — standalone binary (`target/release/dircmp`)
- `cargo nextest run` — run tests (`cargo test` works too)
- `cargo fmt` and `cargo clippy --all-targets -- -D warnings`
- `just bump X.Y.Z` — set the version everywhere, commit and tag; `.github/workflows/release.yml` publishes a pushed tag, and only rehearses otherwise
- `just test-homebrew <dir>`, `just test-aur <dir>` — check the generated packages in containers, from a folder holding the release binaries

## Modules

- `side` — the left/right pair (`Side`, `Sides<T>`)
- `model` — a scanned side (`Tree`) and both sides compared (`Comparison`), with where a third folder stands (`Margin`)
- `engine` — scan, compare, ignore matching: what fills the model, off the screen thread
- `diff` — line differences between two files, and where a third stands
- `line` — a line of a diff drawn in its column, and where it wraps
- `settings` — config, keybindings, ignore files, the shortcut table
- `command` — what a shortcut asks for
- `ui` — terminal, event loop, background jobs; `ui/folder`, `ui/file` and `ui/dialogs` hold the screens
- `cli` — arguments, `diff`, `check` and `completions`
- `bin/dircmp.js` — the npm package's starter for the native binaries
- `scripts` — smoke test, version check and bump, formula and PKGBUILD generators
- `tests/support` — runs the binary, or the app in a pseudo-terminal, on temp trees with isolated settings
