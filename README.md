# dircmp

Terminal TUI for comparing two directories side by side.

![dircmp demo](assets/demo.gif)

[![CI](https://github.com/ilyasturki/dircmp/actions/workflows/ci.yml/badge.svg)](https://github.com/ilyasturki/dircmp/actions/workflows/ci.yml)
[![npm version](https://img.shields.io/npm/v/@ilyasturki/dircmp)](https://www.npmjs.com/package/@ilyasturki/dircmp)
[![AUR version](https://img.shields.io/aur/version/dircmp)](https://aur.archlinux.org/packages/dircmp)
[![platform](https://img.shields.io/badge/platform-linux%20%7C%20macOS%20%7C%20windows-blue)](https://github.com/ilyasturki/dircmp/releases)
[![License: MIT](https://img.shields.io/github/license/ilyasturki/dircmp)](LICENSE)

## Why

I was a heavy Beyond Compare and Meld user, but coming from vim, their UX never felt right — my hands expect `hjkl`, not a mouse. I couldn't find a TUI directory differ worth using, so I built one for myself. Keybindings are vim-style by default and fully customizable.

A note on the stack: I first wrote dircmp in TypeScript + Ink to ship quickly, then rewrote it in Rust + ratatui, because walking large trees deserves better. It's now a single native program. Binary-file handling is still minimal — it flags that files differ, but doesn't show you how.

## Features

- **See differences at a glance** — side-by-side tree with color-coded status, instant `]c`/`[c` jumps between changes, and `zR`/`zM` to fold the whole tree
- **Diff without leaving the terminal** — unified viewer with per-hunk add/remove counts, adjustable context, soft-wrap, and line-by-line selection
- **Resolve differences in place** — copy, delete, and sync whole entries or individual hunks between sides, with full undo/redo
- **Trust what you see** — files are compared byte by byte, which catches those `mtime` lies about; metadata comparison is opt-in
- **Compare three at once** — a third folder or file in the margin, with a word per line saying where it stands
- **Compare across machines** — diff local against SFTP, S3, GCS, or any rclone remote as if it were a local path
- **Handle real-world refactors** — manually pair renamed directories so their contents diff against each other instead of showing as two unrelated trees
- **Filter out the noise** — gitignore-syntax patterns, global or per-directory-pair, togglable on the fly
- **Sort and slice** by name, size, mtime, or diff status; swap panels, filter by name, quick-add to ignore
- **Script it** — `dircmp check` for CI exit codes, `dircmp diff --format json` for pipelines
- **Make it yours** — remappable keybindings (Vim-style by default), editable preferences, and delegation to `nvim -d`, `delta`, or any external differ

## Installation

### npx (no install)

```sh
npx @ilyasturki/dircmp <left-dir> <right-dir>
```

### npm

```sh
npm install -g @ilyasturki/dircmp
```

The package carries the native binaries for Linux, macOS and Windows; Node only starts them.

### Homebrew

```sh
brew install ilyasturki/dircmp/dircmp
```

### Arch Linux (AUR)

```sh
yay -S dircmp      # builds from source
yay -S dircmp-bin  # prebuilt binary
```

### Nix

```sh
nix run github:ilyasturki/dircmp -- <left-dir> <right-dir>
```

Or add to your flake inputs and install the package:

```nix
{
  inputs.dircmp.url = "github:ilyasturki/dircmp";
}
```

Then add it to your installed packages:

```nix
environment.systemPackages = [
  inputs.dircmp.packages.${pkgs.stdenv.hostPlatform.system}.default
];
```

### Build from source

You need a [Rust toolchain](https://rustup.rs) (1.88 or newer).

```sh
git clone https://github.com/ilyasturki/dircmp.git
cd dircmp
cargo build --release
./target/release/dircmp <left-dir> <right-dir>
```

## Comparison with other tools

| Tool                  | Terminal | Interactive | Recursive tree | In-place copy/delete/sync | Remote dirs | Content compare |
| --------------------- | :------: | :---------: | :------------: | :-----------------------: | :---------: | :-------------: |
| `diff -qr`            |    ✓     |      ✗      |       ✓        |             ✗             |      ✗      |        ✗        |
| `rsync -nai`          |    ✓     |      ✗      |       ✓        |        ✗ (re-run)         |      ✓      |    checksum     |
| `git diff --no-index` |    ✓     |      ✗      |       ✓        |             ✗             |      ✗      |        ✗        |
| `vimdiff` / `nvim -d` |    ✓     |      ✓      | ✗ (file-only)  |          manual           |      ✗      |        ✗        |
| `diffoscope`          |    ✓     |      ✗      |       ✓        |             ✗             |      ✗      |        ✓        |
| `meld`                | ✗ (GUI)  |      ✓      |       ✓        |             ✓             |      ✗      |        ✗        |
| Beyond Compare        | ✗ (GUI)  |      ✓      |       ✓        |             ✓             |      ✓      |        ✓        |
| **dircmp**            |    ✓     |      ✓      |       ✓        |             ✓             | ✓ (rclone)  | ✓ (every byte)  |

**When to reach for dircmp:** you live in the terminal (SSH, tmux, no X forwarding) and want the interactive ergonomics of a GUI differ — tree navigation, per-hunk copy, undo/redo, rename pairing — without leaving the shell. It also scripts cleanly: `dircmp check` and `dircmp diff --format json` plug into CI and pipelines.

**When another tool fits better:**

- **`diff -qr` / `rsync -nai`** — you only need a one-shot report in a script; no interaction required.
- **`meld`** — you want to merge three versions into one, or are already in a graphical session. dircmp shows where a third folder stands, two panels at a time.
- **Beyond Compare** — you need deep binary/format-aware comparison (images, archives, registry files) and a commercial license is acceptable.
- **`diffoscope`** — you're auditing reproducible builds and need recursive comparison inside archives, ELFs, PDFs, etc.
- **`vimdiff` / `delta`** — you're comparing two single files and already have the editor open. dircmp can delegate to these via the `diffCommand` preference.

## Usage

```sh
dircmp <left-dir> <right-dir>
dircmp <left-file> <right-file>    # direct file-to-file diff
dircmp <left> <right> <third>      # three folders, or three files
```

### Three folders

```sh
dircmp laptop desktop server
```

The first two fill the panels. The last one is a narrow column on the right that says, on each line, where it stands:

| Word        | The third                                 |
| ----------- | ----------------------------------------- |
| (nothing)   | is the same as both others                |
| `= left`    | is the same as the left one               |
| `= right`   | is the same as the right one              |
| `differs`   | differs from what the panels show         |
| `missing`   | does not have it                          |
| `only here` | alone has it (its name in parentheses)    |

`o` swaps it with the folder in the right panel; the cursor and the open folders stay. Copying and deleting act on the two panels only, so `Space`, `o`, `Space` sends the left version to both others. Undo and redo reach all three, and say which folder they touched.

In the file view the column says the same for each change, and `j` / `k` also stop where only the third differs.

Swapping the panels (`zs`), pairing by hand (`m`), `dircmp diff` and `dircmp check` take two folders, and say so when given three. The pair's own ignore patterns are those of the two folders shown.

### CLI subcommands

**`diff`** — print differences to stdout:

```sh
dircmp diff <left-dir> <right-dir>
dircmp diff <left-dir> <right-dir> --format json
dircmp diff <left-dir> <right-dir> --only modified
dircmp diff <left-dir> <right-dir> --stat
dircmp diff <left> <right> --side-by-side   # two folders or two files
```

Formats: `tree` (default), `flat`, `json`. Filters: `modified`, `left-only`, `right-only`.

`--side-by-side` prints left and right in two columns, as wide as your terminal, into a pipe too (`COLUMNS` when set, 160 with no terminal at all). Long lines of two files, and long names of two folders, wrap inside their column. It goes with the tree format and with files, not with `flat`, `json` or `--stat`.

**`check`** — silent comparison for scripts and CI:

```sh
dircmp check <left-dir> <right-dir>        # exits 0 if identical, 1 if different
dircmp check <left-dir> <right-dir> --stat  # print summary before exiting
```

### Remote directories

Requires [rclone](https://rclone.org). Supports SFTP, S3, GCS, and named rclone remotes:

```sh
dircmp ./local-dir sftp://user@host/path
dircmp ./local-dir s3://bucket/prefix
dircmp ./local-dir gcs://bucket/prefix
dircmp ./local-dir myremote:path
```

### Flags

| Flag                 | Description                              |
| -------------------- | ---------------------------------------- |
| `--no-ignore`        | Ignore nothing, `--ignore` included      |
| `--ignore <pattern>` | Add a custom ignore pattern (repeatable) |
| `--follow-symlinks`  | Compare what symbolic links lead to      |
| `--help`, `-h`       | Show help                                |
| `--version`, `-v`    | Show version                             |

## Keybindings

All keybindings are customizable via `~/.config/dircmp/keybindings.json` or in the app: `?` and `K` list every action by mode. Enter runs the chosen one in the list opened with `?`, and changes its keys in the list opened with `K`; `e` changes them in both, and `d` puts the default back. An action whose keys you removed, with `""`, `[]` or `null` in the file, is not run. A key you give to an action is no longer any other action's default.

### Universal

Works everywhere.

| Key         | Action                  |
| ----------- | ----------------------- |
| `Tab` / `%` | Switch panel focus      |
| `H` / `L`   | Focus left / right side |
| `r`         | Refresh comparison      |
| `u` / `U`   | Undo / redo             |
| `gh`        | Undo and redo history   |
| `,`         | Open preferences        |
| `K`         | Edit keybindings        |
| `?`         | Show all keybindings    |
| `n`         | Show release notes      |

### Directory view

**Navigation**

| Key                 | Action                 |
| ------------------- | ---------------------- |
| `j` / `↓`           | Move cursor down       |
| `k` / `↑`           | Move cursor up         |
| `G` / `gg`          | Jump to last / first   |
| `Ctrl+d` / `u`      | Half page down / up    |
| `Ctrl+f` / `b`      | Full page down / up    |
| `Ctrl+e` / `Ctrl+y` | Scroll view down / up  |
| `zz`                | Center cursor in view  |
| `zt` / `zb`         | Cursor to top / bottom |

**Tree**

| Key       | Action                             |
| --------- | ---------------------------------- |
| `l` / `→` | Expand directory or enter file     |
| `h` / `←` | Collapse directory or go to parent |
| `Enter`   | Open unified diff view             |
| `zR`      | Expand all directories             |
| `zO`      | Recursively expand focused dir     |
| `zM`      | Collapse all directories           |
| `]c`      | Jump to next difference            |
| `[c`      | Jump to previous difference        |

**Actions**

| Key     | Action                          |
| ------- | ------------------------------- |
| `>`     | Copy entry to right             |
| `<`     | Copy entry to left              |
| `Space` | Copy entry from focused side    |
| `d`     | Delete selected entry           |
| `y`     | Yank file path to clipboard     |
| `e`     | Open focused entry in `$EDITOR` |
| `m`     | Mark/pair renamed dir or file   |
| `M`     | Unpair directory                |
| `Esc`   | Clear pending pair mark         |

**Filter, sort & config**

| Key      | Action                        |
| -------- | ----------------------------- |
| `/`      | Filter entries by name        |
| `f`      | Open filter menu              |
| `Ctrl+g` | Show the comparison in brief  |
| `s`      | Open sort options             |
| `S`      | Reverse sort direction        |
| `zs`     | Swap left / right panels      |
| `o`      | Swap right / third folder     |
| `i`      | Quick-add entry to ignore     |
| `I`      | Manage ignore patterns        |
| `zi`     | Toggle ignore filtering       |
| `zd`     | Toggle date comparison        |
| `zD`     | Show or hide dates            |
| `.`      | Open actions menu             |
| `q`      | Quit                          |

### File diff view

![In the file view, > copies a changed block from left to right, a switches to line mode, > copies a single line, and u undoes that copy.](assets/hunks.gif)

| Key                 | Action                                   |
| ------------------- | ---------------------------------------- |
| `j` / `↓`           | Next change (or line in line mode)       |
| `k` / `↑`           | Previous change (or line)                |
| `G` / `gg`          | Jump to last / first change              |
| `Ctrl+e` / `Ctrl+y` | Scroll view down / up                    |
| `h` / `←`           | Scroll left, when lines are not wrapped  |
| `l` / `→`           | Scroll right, when lines are not wrapped |
| `zz`                | Center focused change in view            |
| `zt` / `zb`         | Focused change to top / bottom           |
| `>`                 | Copy focused hunk to right               |
| `<`                 | Copy focused hunk to left                |
| `Space`             | Copy focused hunk from focused side      |
| `o`                 | Swap right / third file                  |
| `y`                 | Yank focused hunk to clipboard           |
| `}` / `{`           | Increase / decrease context lines        |
| `a`                 | Toggle line-by-line selection mode       |
| `w`                 | Toggle soft-wrap for long lines          |
| `e`                 | Open focused side in `$EDITOR`           |
| `q` / `Esc`         | Close file diff view                     |

Two identical files show their whole text: `j` / `k` and `G` / `gg` then move the view.

## Configuration

### Preferences

Stored in `$XDG_CONFIG_HOME/dircmp/config.json` (defaults to `~/.config/dircmp/config.json`):

```json
{
    "dateLocale": "en-US",
    "showHints": true,
    "showDates": true,
    "compareDates": true,
    "compareContents": true,
    "nerdFont": true,
    "dirsFirst": true,
    "diffCommand": "nvim -d"
}
```

| Option            | Description                                      |
| ----------------- | ------------------------------------------------ |
| `dateLocale`      | Locale for date formatting                       |
| `showHints`       | Show keyboard hints in the status bar            |
| `showDates`       | Show the date column in the directory view       |
| `compareDates`    | Include modification dates in file comparison    |
| `compareContents` | Compare file contents byte by byte               |
| `nerdFont`        | Use Nerd Font icons (falls back to ASCII)        |
| `dirsFirst`       | List directories before files                    |
| `diffCommand`     | External diff command (e.g., `nvim -d`, `delta`) |

### Ignore patterns

Patterns use gitignore syntax and are stored under `$XDG_DATA_HOME/dircmp/` (defaults to `~/.local/share/dircmp/`):

- **Global:** `ignore`
- **Per directory pair:** `pairs/<hash>.ignore`

Default ignored: `.git`, `node_modules`, `.DS_Store`.

## Manual pairing

When a directory or file has been renamed on one side, it shows up as two unmatched entries (one left-only, one right-only) instead of being compared together. Manual pairing lets you tell dircmp that two differently-named entries are logically the same, so they diff against each other.

![A renamed folder, services/ on the left and providers/ on the right, shows as two unmatched entries. Pressing m on one, Tab, then m on the other pairs them, and opening the pair shows that only auth.ts and email.ts differ.](assets/pairing.gif)

1. Navigate to the entry on one side and press `m` — a magenta `[m]` indicator appears next to the name.
2. Switch to the other panel (`Tab`) and navigate to the corresponding renamed entry.
3. Press `m` again — for directories, the pairing is created and they are compared as one entry; for files, the file diff view opens immediately.

Both entries must share the same parent directory and be of the same kind (dir-with-dir, file-with-file). To cancel a pending mark before pairing, press `m` on the marked entry, `M`, or `Escape`. To remove an existing directory pairing, press `M` on the paired entry or restart the app.

## Color coding

| Color    | Meaning                                   |
| -------- | ----------------------------------------- |
| Yellow   | Modified (content or metadata differs)    |
| Green    | Only exists on one side                   |
| Cyan     | Symlink                                   |
| Magenta  | Manually paired directory (or `[m]` mark) |
| Dim      | Identical                                 |
| Red icon | Broken symlink or unreadable entry        |

## License

[MIT](LICENSE)
