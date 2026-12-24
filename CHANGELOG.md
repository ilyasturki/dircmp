# Changelog

## [Unreleased]

### Added

- A copy or delete that takes a moment says what it is doing in the status bar

### Changed

- dircmp is rewritten in Rust as a single native program: no Node needed outside npm
- An unknown option, and a missing or invalid value, are refused in one line naming it
- Options go anywhere on the command line and take `--option=value`
- Files are compared byte by byte, stopping at the first difference, instead of hashed
- Pasted text goes into the text field in use, and does nothing anywhere else; on Windows, where a paste comes as keys, from three characters on
- `--no-ignore` ignores nothing, not even the `--ignore` patterns

### Fixed

- Copying, deleting, undoing and saving a hunk never go through a link inside the compared folders, even one put there since the comparison: the message names it, and nothing outside is touched. Links followed with `--follow-symlinks` are gone through, and the row then shows the result
- A copy or a delete no longer takes what was edited, created or replaced since the comparison: it says so and asks to refresh first
- Copying into a read-only folder names that folder, and so does a folder that cannot be read
- What a killed copy leaves in a local destination is removed at the next start, on Windows at the first start a week later
- A `config.json` that cannot be read is kept as `config.json.bak` before a preference is saved
- On Windows, a file or folder deleted while the folders are read is left out instead of reported as "Permission denied"
- With the trash on another disk, a folder holding a socket or a pipe is refused before anything moves, and the message names it
- `--follow-symlinks` stops with an error naming the folder when links between folders repeat more than a million entries, instead of growing without end
- Folders renamed or deleted while they are compared are left out, and read again when they come back, instead of counting as modified with « No such file or directory »
- A wrong remote folder or host says `Failed to mount <address>:` and the reason first
- `--no-follow-symlinks`, `-V` and `diff -help` are accepted again anywhere, as in 1.5.2
- On a disk that ignores case, copying never skips or overwrites a name that differs only by case: it says so and leaves the destination as it was
- Interrupting a remote comparison, or quitting during one, ends at once however slow the remote is, without printing a false result
- Braces in an ignore pattern stand for themselves, and classes like `[a-c-e]` or `[\]]` read as git reads them
- A byte order mark in an ignore file, at its start or where two files were joined, no longer loses the pattern after it
- An ignore pattern ending in two slashes, like `**//`, hides nothing, as in git
- `dircmp diff` of two different binary files says so instead of printing their bytes
- The terminal is restored when dircmp crashes or is terminated
- On a narrow terminal, every row of a panel drops the date, then the size, to leave room for names, and scrolling never brings them back or takes them away
- `y` confirms a delete or a replacement only when the whole question and its file count are on screen; otherwise the dialog says the terminal is too small
- Pasting a very large text into a text field no longer freezes dircmp
- A text longer than its dialog follows the cursor
- The status bar shortens the path of a file before its line counts and sizes, and a long name before the reason of a message
- Ignoring a file with a very long name keeps both choices in sight on a small terminal
- A long copy or delete still shows in the status bar while searching on a narrow terminal
- Long names in dialogs and long descriptions in help wrap instead of being cut
- Dates are not compared when `config.json` does not mention `compareDates`
- A copy that fails leaves the destination as it was, and says why in one line
- Copying a folder never removes nor overwrites ignored entries on the other side
- Undo and redo refuse to overwrite a file that changed since
- Copies keep the modification time, and saving a hunk keeps the file's permissions
- A symlink in the way of a copy is replaced itself, never written through
- Quitting during a copy finishes it first
- A file or folder that cannot be read is shown with its reason, and never counted as identical
- A file that disappears during the scan no longer stops it
- Named pipes, sockets and devices are never opened
- `--follow-symlinks` no longer loops on a link to a parent folder
- Folders nested past the system's path length limit, and names that are not valid UTF-8, are compared
- An extra empty folder counts as a difference in `diff`, `check` and on screen alike
- Ignore patterns match as git's do: case included on Linux, escaped trailing spaces kept
- Remote folders are unmounted however dircmp ends, and a local folder wins over a remote of the same name
- A file copied to a remote is uploaded before dircmp quits
- Ignore patterns saved for a remote pair are kept from one run to the next
- An `sftp://` address can hold `@` in its path, and can no longer run a command on your machine
- The file diff stays on screen after `$EDITOR` closes, and says when no editor is set or it fails
- Tabs, wide characters and control characters no longer break the rows of the file diff
- A missing, unreadable or special file gets a plain message in the file diff
- Messages show when two files are compared from the command line
- Copying a hunk changes only that hunk: no invented last line, no insertion at the top with no context, no rewritten non-UTF-8 bytes
- A hunk is not copied over a file that changed since it was shown
- After the last hunk is copied, the one before it is focused
- Hunk copies can be undone after leaving the file diff
- A hunk or line is not copied from a file that changed since it was shown
- Undo and redo say which file they put back
- In line mode, a last line with no newline no longer stops a copy
- A copied line with no line ending takes that of the file it goes into
- The scan duration no longer covers the footer of the file diff
- A long message keeps the name of the file, and a narrow footer keeps the hunk number
- Opening a file diff no longer stays on "Loading..." until a key is pressed
- Closing the terminal window or cutting ssh quits dircmp instead of leaving it running on a full core
- A burst of keys no longer freezes the screen until the next one
- Editing, copying a path and opening an external diff inside paired folders use each side's own path
- Swapped panels and pairings stay through every refresh
- Quick ignore hides exactly the entry chosen, whatever characters its name holds
- The cursor stays on its entry, and on screen, through sorting, filtering, searching and resizing
- `]c` and `[c` no longer get stuck on a file and a folder of the same name
- A compared folder that disappears is said, and `r` reads it again
- Names stay readable in deep trees and with accents, CJK characters or control characters
- Dialogs scroll when taller than the terminal and follow its size
- A missing or failing editor, a taken key and an unreadable `keybindings.json` are said
- `Ctrl+u` and `Ctrl+w` edit text fields, and the action menu's keys work

### Performance

- Moving, filtering, searching and expanding the folder tree stay instant on tens of thousands of files
- Scanning and comparing use every core, both sides at once
- Comparing large files takes a small, constant amount of memory
- Ignored folders are never read
- With `--follow-symlinks`, a folder that several links lead to is read and compared once
- `dircmp diff` and the change counts finish quickly on large rewritten files
- The file diff stays quick on very large files and long lines: opening, moving and copying a hunk no longer slow down with the size

## [1.5.2] - 2026-06-02

### Performance

- Offload file diff computation to a worker thread to keep the UI responsive on large files

## [1.5.1] - 2026-04-20

### Added

- `zO` in the directory view to recursively expand the focused directory
- `zd` in the directory view to toggle date comparison
- `e` in the file diff view to open the focused side in `$EDITOR`
- Total diff count badge in the status bar
- Shortcut hints next to the filter, sort, and ignore badges in the status bar
- Shortcut keys in the file diff footer hint row

### Changed

- Renamed the `All changes` filter mode to `Different` and `Only modified` back to `Modified`

## [1.5.0] - 2026-04-17

### Added

- `All changes` filter mode that shows modified, only-left, and only-right entries together
- Pair two single-only files with `m`/`m` to open them in the file diff view

### Changed

- Renamed the `Modified` filter mode to `Only modified` to distinguish it from `All changes`
- Center small hunks in the diff view; top-anchor tall ones when scrolling
- Refreshing after a file edit only rescans the edited file instead of the whole tree

### Fixed

- Collapse dissimilar `-`/`+` line pairs into a single changed row instead of stacking them
- Keep the diff visible while reloading after a context-size change or hunk action
- Render CRLF carriage returns as a dim grey glyph instead of a raw terminal control character
- Allow `q` to close the file diff view while in line-selection mode
- Block opening the diff view on one-sided entries; pair them with `m`/`m` first
- Force a repaint after shelling out so the alt-screen UI redraws cleanly
- Hide the terminal cursor in the alt screen
- Embed release notes in compiled binaries so the in-app `n` dialog works in built releases

### Performance

- Memoize panels and precompute the visual row mapping for smoother scrolling

## [1.4.0] - 2026-04-15

### Added

- Symlinks as a first-class entry type, compared by their target path
- `--follow-symlinks` flag to follow symlinks as their targets instead (TUI, `diff`, and `check`)
- Filter menu with five modes (all, modified, only-left, only-right, same) on `f`
- Per-subcommand help for `diff` and `check` (`dircmp diff -h`, `dircmp check -h`)
- `w` in the file diff view to toggle soft-wrap for long lines
- `Space` in the directory view to copy the focused side across
- `%` as an alias for `Tab` to switch panel focus

### Changed

- **Breaking:** symlinks are now compared by their target path by default; pass `--follow-symlinks` to restore the previous behavior
- `f` now opens a filter selection menu instead of toggling diff-only
- Keybindings and help dialogs group shortcuts by mode with section headers
- File diff view wraps each side in a bordered panel titled with its path
- Copying from an empty side now deletes the destination instead of doing nothing
- Auto-expand directories while a filter is active so matching children stay visible
- Lighter styling for hunk-header labels; dropped trailing ellipsis markers

### Fixed

- Show a red error icon with aligned background for broken symlinks
- Keep collapsed directories visible under an active filter when they contain matches
- Exclude file-diff-only shortcuts from the directory view's status-bar hints

## [1.3.0] - 2026-04-14

### Added

- Split side-by-side file diff view with switchable side focus
- Inline word-level diff for paired `-`/`+` lines
- Copy a focused hunk across sides with `>`/`<`, or push with `Space`
- Line-by-line selection mode in the file diff view (`a` to toggle)
- Undo/redo for copy, delete, and pair actions in the directory view
- Hunk-level undo/redo scoped to the edited file in the file diff view
- Open focused entry in `$EDITOR` with `e`
- Adjust diff context size with `{` and `}`
- Scroll line-by-line with `Ctrl+e` / `Ctrl+y`
- Honor `XDG_CONFIG_HOME` and `XDG_DATA_HOME` for config, ignore, and data files
- Navigate per change block instead of full hunks
- Skipped line count in hunk header banner
- Full left and right paths in the file diff header
- Keyboard hints at the bottom of the diff view (respects `showHints`)
- `r` refresh also works in the file diff view

### Changed

- **Breaking:** require Node.js ≥22 (upgrades Ink to 7 and `diff` to 9)
- Vim-style `u` / `U` for undo/redo, and `M` to unpair directories

### Fixed

- Re-init trash session when `XDG_CACHE_HOME` changes between calls
- Keep context lines visible when auto-scrolling to a hunk
- Keep line-mode active during reload after a copy
- Keep directory view viewport stable when the cursor moves within it
- Size the keybindings dialog width to fit the longest description and key
- Prevent text-input cursor desync during rapid typing

### Performance

- Defer directory diff count and cache descendants for faster status bar

## [1.2.0] - 2026-04-12

### Added

- Direct file-to-file comparison via CLI args (works in TUI, `diff`, and `check` subcommands)
- Status bar shows file size, relative path, and colored `+N -M` line diff stats for the focused entry
- `[m]` indicator next to directories marked for pairing
- Cancel a pending pair mark by pressing `m` again, `u`, or `Escape`

### Changed

- Delete confirmation dialog now uses selectable confirm/cancel options instead of inline key hints

## [1.1.0] - 2026-04-10

### Added

- Sort options dialog with name, size, date modified, and status sort modes
- Directories-first toggle in sort options
- Content-based file comparison via SHA-256 hashing
- Manual directory pairing for renamed directories
- Nerd Font config option with ASCII fallback for non-nerd-font terminals
- Hint text for compare contents preference

### Fixed

- Remove os-theme dependency that froze TUI in release builds
- Show broken-link icon for broken symlinks
- Correct ignore pattern matching for directory paths
- Preserve cursor position across ignore pattern changes
- Improve light mode contrast for dimmed selections
- Unify directory icon color with row highlight on selection
- Allow opening identical files in diff view
- Deduplicate entry keys and disambiguate files from directories
- Default `compareDates` option to false
- Fix Homebrew binary permissions for shell completions

### Performance

- Memoize entry row components and lift panel width to reduce re-renders

## [1.0.3] - 2026-04-07

## [1.0.2] - 2026-04-07

### Added

- MIT license file
- AUR packages (`dircmp` and `dircmp-bin`)
- Cross-compiled release binaries for linux-arm64, darwin, and windows

## [1.0.1] - 2026-04-07

### Added

- In-app release notes dialog with scrollable changelog viewer

## [1.0.0] - 2026-04-07

### Added

- Remote directory comparison via rclone-based FUSE mounting
- Show modification dates for date-only differences in status bar
- `/` shortcut to search and filter keybindings in help dialog
- npm publishing support with scoped package name and provenance

### Fixed

- Preserve bun compiled binary in Nix builds by disabling strip and patchelf
- Detect FUSE mount via device ID instead of directory listing

### Performance

- Pre-scan remote directories via rclone lsjson concurrently with FUSE mount

## [0.4.1] - 2026-04-06

### Changed

- Nix package now builds a standalone binary instead of using a bun wrapper

## [0.4.0] - 2026-04-06

### Added

- Shell completions subcommand for bash, zsh, and fish
- Vim-style motions (`gg`, `Ctrl+D/U/F/B`) in keybindings editor
- Scroll arrows in keybindings editor dialog

### Fixed

- Truncate keyboard hint line to fit terminal width

## [0.3.0] - 2026-04-03

### Added

- Filter entries by name with `/` key and live highlighted results
- `compareDates` config option to toggle date-based file comparison
- Hint text in preference input fields
- Modified marker and `d`-to-reset shortcut in preferences dialog

### Changed

- Adapt unfocused selection background to terminal color scheme

## [0.2.0] - 2026-04-03

### Added

- `diff` and `check` CLI subcommands with ignore flags
- Built-in unified diff viewer with line-level added/removed counts
- Configurable external diff command via `diffCommand` config option
- User-customizable keybindings via `~/.config/dircmp/keybindings.json`
- In-app keybindings editor dialog with edit and reset
- Quick-ignore dialog on `i` key

### Fixed

- Consistent editable format and input validation in keybindings

## [0.1.1] - 2026-04-03

### Changed

- Inverse highlight for focused entries in ignore dialog
- Interactive empty state in ignore dialog

## [0.1.0] - 2026-04-03

### Added

- Help dialog listing all keybindings on `?` press
- Use alternate screen buffer to clear UI on exit
- `showHints` preference to toggle status bar keyboard hints

### Fixed

- Clear timers on unmount to prevent exit hang

## [0.0.4] - 2026-04-03

### Added

- Two-row status bar showing focused entry diff info and scan duration toast
- File and directory sizes in entry rows
- Per-directory-pair ignore patterns instead of global
- Editable global patterns in ignore dialog
- Gitignore syntax hints in ignore dialog
- Replace home directory with `~` in panel titles

### Fixed

- Preserve cursor position across refresh
- Allow navigation between ignore dialog sections when one is empty
- Show "date modified" when file content is identical
- Remove terminal minimum size check

### Performance

- Replace file hashing with size+mtime comparison and parallelize stat calls

## [0.0.3] - 2026-04-02

### Fixed

- Stage flake.nix in version hook instead of postversion

## [0.0.2] - 2026-03-29

### Added

- Ignore pattern filtering with toggle
- Interactive ignore dialog with browse, edit, and delete modes
- `--help` and `--version` CLI flags
- Show relative path in context menu title

## [0.0.1] - 2026-03-13

### Added

- Side-by-side directory comparison TUI
- Tree view with expand/collapse and expand all/collapse all
- Vim keybindings (j/k/h/l, G/gg, Ctrl+D/U, Ctrl+F/B)
- Open files in `nvim -d` for diffing
- Color-coded diff status (modified, new, missing)
- Nerd Font file type icons
- Diff-only filter mode
- Copy entries between directories
- Delete entries with confirmation
- Yank file path to clipboard
- Jump between diffs with `]c`/`[c`
- Context menu with quick actions
- Preferences dialog with date locale setting
- NixOS packaging via flake.nix

[1.5.2]: https://github.com/ilyasturki/dircmp/compare/v1.5.1...v1.5.2
[1.5.1]: https://github.com/ilyasturki/dircmp/compare/v1.5.0...v1.5.1
[1.5.0]: https://github.com/ilyasturki/dircmp/compare/v1.4.0...v1.5.0
[1.4.0]: https://github.com/ilyasturki/dircmp/compare/v1.3.0...v1.4.0
[1.3.0]: https://github.com/ilyasturki/dircmp/compare/v1.2.0...v1.3.0
[1.2.0]: https://github.com/ilyasturki/dircmp/compare/v1.1.0...v1.2.0
[1.1.0]: https://github.com/ilyasturki/dircmp/compare/v1.0.3...v1.1.0
[1.0.3]: https://github.com/ilyasturki/dircmp/compare/v1.0.2...v1.0.3
[1.0.2]: https://github.com/ilyasturki/dircmp/compare/v1.0.1...v1.0.2
[1.0.1]: https://github.com/ilyasturki/dircmp/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/ilyasturki/dircmp/compare/v0.4.1...v1.0.0
[0.4.1]: https://github.com/ilyasturki/dircmp/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/ilyasturki/dircmp/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/ilyasturki/dircmp/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/ilyasturki/dircmp/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/ilyasturki/dircmp/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/ilyasturki/dircmp/compare/v0.0.4...v0.1.0
[0.0.4]: https://github.com/ilyasturki/dircmp/compare/v0.0.3...v0.0.4
[0.0.3]: https://github.com/ilyasturki/dircmp/compare/v0.0.2...v0.0.3
[0.0.2]: https://github.com/ilyasturki/dircmp/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/ilyasturki/dircmp/releases/tag/v0.0.1
