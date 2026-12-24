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

## Modules

- `side` — the left/right pair (`Side`, `Sides<T>`)
- `model` — a scanned side (`Tree`) and both sides compared (`Comparison`)
- `engine` — scan, compare, ignore matching: what fills the model, off the screen thread
- `diff` — line differences between two files
- `settings` — config, keybindings, ignore files, the shortcut table
- `command` — what a shortcut asks for
- `ui` — terminal, event loop, background jobs; `ui/folder`, `ui/file` and `ui/dialogs` hold the screens
- `cli` — arguments, `diff`, `check` and `completions`
- `tests/support` — runs the binary, or the app in a pseudo-terminal, on temp trees with isolated settings
