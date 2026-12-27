# dircmp

Terminal TUI for comparing two directories side by side. Background work runs on threads and channels, with no async runtime.

- `just dev [left] [right]` runs the app with throwaway settings, on copies of the fixtures by default
- `just bump X.Y.Z` sets the version everywhere, commits and tags, once `CHANGELOG.md` has that version's section. `.github/workflows/release.yml` publishes a pushed tag, and only rehearses otherwise
- `just test-homebrew <dir>` and `just test-aur <dir>` check the generated packages in containers, from a folder holding the five release binaries
