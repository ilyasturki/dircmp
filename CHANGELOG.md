# Changelog

## [1.8.2] - 2026-12-29

Maintenance: small defects, and several ways a shared cache or `sudo` could cost a file its content or its owner.

### Changed

- The keybindings window keeps its size and place while a key is edited: the field opens under the action's name, with its help or the error right under it

### Fixed

- The keybindings window reads `keybindings.json` again when it opens, so a change made to the file applies without a restart; a file that cannot be read keeps the current keys and says so
- A comma typed after a key, as in `x,`, is no longer saved as part of it
- In the ignore window, a space typed at the start of a pattern stays part of it, and so does an escaped one (`\ `) at the end
- After a shortcut that leads nowhere, the last key starts the next one: `g` then `zd` compares dates and no longer asks to delete
- Of two copies to the clipboard in quick succession, the last one wins, and a copy that fails while quitting is reported once the program has closed
- Comparing dates, turned on or off during a refresh, applies to what the refresh brings back
- A preference that cannot be saved is no longer hidden by "scanned in"
- Half-width Japanese letters with accents, such as `ｶﾞ`, are no longer drawn as two blanks
- A dialog no longer cuts the end of a name or path that holds such letters, where two files could read the same
- A machine that shares its cache or data folder with another no longer empties the other one's trash, nor removes the copies it is preparing, even where file locks do not reach it
- The editor and the diff command no longer open while a file operation is running, where they showed a file as it was or half written
- Copying a hunk or a line into a file with `sudo` no longer gives the file to root: it keeps its owner and group, and without `sudo` its group where possible
- With the cache on another disk than the files, undo and redo under `sudo` give files and folders back to their owner and group, not to root
- A file that cannot keep its owner loses setuid, and setgid when it cannot keep its group, whether a hunk or the whole file is copied, undone or redone

## [1.8.1] - 2026-12-26

### Fixed

- Windows: a pasted text whose first characters come ahead of the rest no longer runs them as shortcuts, where a `>` copied a file over the other

## [1.8.0] - 2026-12-26

Two new windows: the history of what can be undone, and the whole comparison in brief.

### Added

- `gh` lists what can be undone and redone; Enter goes back, or forward, to the chosen step, and stops at the first one that is refused
- `Ctrl+g` in the directory view shows the comparison in brief: files and sizes, how many differ, what could not be read, and the folders that differ most, with Enter to go there

### Changed

- File diff: in line-by-line mode, the first line is reached with `gg`, as everywhere else, and no longer with a single `g`

### Fixed

- Swapping the panels right after a copy, or during a refresh, no longer leaves "Scanning directories..." on screen until the next key

## [1.7.0] - 2026-12-26

Three folders or files can be compared at once, and many cases where a file could be lost or overwritten, above all on a server, are closed.

### Added

- `dircmp A B C` compares three folders, or three files: a narrow column says line by line where the third stands (`differs`, `missing`, `= left`, `= right`, `only here`), and `o` swaps it with the right panel
- `dircmp diff --side-by-side` prints two folders or two files in two columns, as wide as your terminal even into a pager, with long lines and names wrapped. A missing last newline is said in words, there and in the file diff
- `zD` in the directory view, and "Show dates" in the preferences, show or hide the date column
- File diff: `y` copies the focused hunk, or line, to the clipboard
- File diff: `h` / `l` and the arrows scroll long lines sideways when they are not wrapped

### Changed

- `?` and `K` open the same keybindings dialog. Enter runs the chosen action in the one opened with `?`, and changes its keys as before in the one opened with `K`; `e` changes them in both, `d` puts the default back, and an action whose keys you removed is not run
- The status bar no longer hints at `K`
- A copy ends once the disk has written the files, so that a power cut leaves none empty: thousands of small files can take a few seconds more
- Two identical files open on their text, with "identical" in the status bar, and stay there once the last hunk is copied

### Fixed

- An empty key in `keybindings.json` means no key, instead of breaking `gg`, `zd` and every other two-key shortcut
- Ignoring an entry no longer glues it to the last line of a file that does not end with one
- Saving a preference, a pattern or a key keeps what another window or an editor wrote since you opened dircmp
- Saving no longer removes the comments of your ignore files, nor the unknown or invalid keys of your settings
- Ignoring a nested file whose name starts with a space ignores that file, not the one named without it
- A settings file is replaced whole or not at all, through its link and with its rights: a full disk no longer leaves it empty, except in a folder that takes no new file
- A clipboard program that fails is said, instead of nothing
- Windows: copied text keeps its accents and other non-ASCII characters
- A key you give to an action wins over another action's default for it
- When a preference cannot be saved, a message says so instead of announcing the new setting
- A file saved or added in a folder while it goes to a trash on another disk is no longer deleted with it: the operation stops and names the file
- A delete cut halfway, by a disk that drops or fills up, no longer loses the files already removed: each is in place or in the trash, and the message says where
- What a message says to find in the trash stays there after you quit and after later starts, unless the undo or redo that failed then succeeds, and its path is printed when you quit
- A write error that a network disk only reports at the end stops a copy before it replaces the old file
- Files being moved when dircmp or the machine stops are kept: the next start says where, instead of emptying the trash
- An undo or a redo that failed halfway, tried again, handles only what is left instead of removing what it had put back
- A copy or an undo over a file that changed on a server since the comparison is refused, and a refresh shows the new version. On a server that keeps no dates, only a change of size is sure to be seen
- Your editor and `diffCommand` open a remote file as it is on the server now, and say so when it is no longer the one on screen. If it changes on the server while you edit it, it stays as it is and the message says where your version is
- After a Ctrl+C typed in your editor, quitting still waits for files to reach the server
- Quitting no longer hangs on a server that stopped, stopped answering, or holds a file that grew. Files that were not sent are named with the folder that keeps them, are never sent later over a newer version, and the exit code is an error. A file whose sending stopped halfway is one of them. The version it was replacing is kept too, and the message says where
- Messages name a remote file as you typed its folder, not by its temporary mount folder
- When a remote folder is no longer mounted, copies, deletes and undo are refused with a message, instead of writing in the empty folder left on your disk
- The last line is compared truthfully: a difference in the last newline is no longer hidden or called identical, and identical last lines are no longer shown as different
- Under a filter, a copied file that leaves the list no longer sends the cursor to its parent folder, where the next `>` copied the whole folder
- The actions menu acts on the entry in its title, even if the list changed while it was open, and says so if that entry has left the list
- Escape then `y` or Enter typed fast, and Ctrl+Y, no longer confirm a deletion or a replacement. In the other dialogs, Escape then Enter typed fast runs, applies and saves nothing
- Deleting a folder says which ignored files go with it (`.git`, `node_modules`), and stops if the folder holds ignored files the question did not name
- A folder paired by hand no longer disappears after an action on a file named like its partner, which left the partner to be deleted by the next `>`
- Copying over something other than the line shown, such as a folder of the same name paired with another, asks first and says how many files go, instead of overwriting them without asking or refusing
- Past 10,000 entries, a key typed right after `]c` or `[c` waits for the jump instead of acting on the line the cursor was leaving

## [1.6.0] - 2026-12-24

dircmp is rewritten in Rust as a single native program. Keys, settings, ignore files, commands and exit codes are those of 1.5.2.

### Added

- A copy or delete that takes a moment says what it is doing in the status bar

### Changed

- No Node needed any more, except to install through npm
- Files are compared byte by byte, stopping at the first difference, instead of hashed
- Options go anywhere on the command line and take `--option=value`; an unknown option, or a missing or invalid value, is refused in one line naming it
- `--no-ignore` ignores nothing, not even the `--ignore` patterns
- A copy or delete never goes through a link inside the compared folders, unless links are followed: it is refused, and the message names the link
- On a narrow terminal the date column goes first, then the size, to leave room for names

### Fixed

#### Copy, delete and undo

- An entry that changed since the comparison is not overwritten, by a copy, an undo or a redo
- Copying a folder never removes nor overwrites ignored entries on the other side
- A copy that fails leaves the destination as it was, and says why
- On a disk that ignores case, a copy never takes one name for another that differs only by case
- Copies keep the modification time, and saving a hunk keeps the file's permissions
- Quitting during a copy finishes it first; closing the terminal ends it and leaves nothing half copied
- What a killed copy leaves in a local destination is removed at the next start, on Windows a week later
- `y` confirms a delete or a replacement only when the whole question is on screen

#### Comparing

- A file or folder that cannot be read is shown with its reason, and never counted as identical
- Files that come and go during the scan no longer stop it nor count as modified
- Named pipes, sockets and devices are never opened
- `--follow-symlinks` no longer loops on a link to a parent folder, and stops with an error when links repeat more than a million entries
- An extra empty folder counts as a difference in `diff`, `check` and on screen alike
- Dates are not compared when `config.json` does not mention `compareDates`
- Ignore patterns match as git's do
- Very deep folders and names that are not valid UTF-8 are compared
- `dircmp diff` of two different binary files says so instead of printing their bytes

#### Remote folders

- Interrupting a comparison ends at once, however slow the remote is
- They are unmounted however dircmp ends, and a file copied to one is uploaded before dircmp quits
- Ignore patterns saved for a remote pair are kept from one run to the next
- An `sftp://` address can hold `@` in its path, and can no longer run a command on your machine

#### File diff

- Copying a hunk changes only that hunk: no invented last line, no rewritten bytes in files that are not UTF-8
- Hunk copies can be undone after leaving the file diff, and undo says which file it put back
- Tabs, wide characters and control characters no longer break its rows
- It stays on screen after `$EDITOR` closes, and says when no editor is set or it fails
- A missing, unreadable or special file gets a plain message

#### Folder screen

- A `config.json` or `keybindings.json` that cannot be read is kept as a `.bak` before it is replaced
- The cursor stays on its entry through sorting, filtering, searching and resizing
- Swapped panels and pairings stay through every refresh, and paired folders use each side's own path
- Quick ignore hides exactly the entry chosen
- Dialogs scroll or wrap when the terminal is too small for them
- Names stay readable in deep trees and with accents, CJK or control characters
- Closing the terminal window or cutting ssh quits dircmp instead of leaving it running on a full core
- The terminal is restored when dircmp crashes or is terminated

### Performance

- Start-up, scan and comparison are many times faster, on every core and with a small, constant amount of memory for large files
- Moving, filtering, searching and expanding stay instant on tens of thousands of files
- Moving onto a large file such as a lockfile no longer freezes the screen
- The file diff and the change counts stay quick on large rewritten files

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

[1.8.1]: https://github.com/ilyasturki/dircmp/compare/v1.8.0...v1.8.1
[1.8.0]: https://github.com/ilyasturki/dircmp/compare/v1.7.0...v1.8.0
[1.7.0]: https://github.com/ilyasturki/dircmp/compare/v1.6.0...v1.7.0
[1.6.0]: https://github.com/ilyasturki/dircmp/compare/v1.5.2...v1.6.0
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
