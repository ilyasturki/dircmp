default_left := justfile_directory() / "tests/fixtures/left"
default_right := justfile_directory() / "tests/fixtures/right"

# Fixtures are copied first; paths you give are opened as they are.
dev left="" right="":
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build --locked
    sandbox=$(mktemp -d "${TMPDIR:-/tmp}/dircmp-dev.XXXXXX")
    trap 'rm -rf -- "$sandbox"' EXIT
    left={{ quote(left) }} right={{ quote(right) }}
    if [ -z "$left" ]; then
        cp -r -- {{ quote(default_left) }} "$sandbox/left"
        cp -r -- {{ quote(default_right) }} "$sandbox/right"
        left=$sandbox/left right=$sandbox/right
    fi
    HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data XDG_CACHE_HOME=$sandbox/cache \
        "${CARGO_TARGET_DIR:-target}/debug/dircmp" "$left" "$right"

dev-file:
    just dev tests/fixtures/left/edge-cases/large-diff.json tests/fixtures/right/edge-cases/large-diff.json

check:
    cargo fmt --all --check
    cargo clippy --all-targets --locked -- -D warnings
    cargo test --locked

build-nix:
    nix build

run-nix:
    nix run

run-nix-data:
    nix run . -- tests/fixtures/left tests/fixtures/right

# Sets the version everywhere, commits and tags. Pushes nothing.
bump version:
    scripts/bump.sh {{ quote(version) }}

# Both take a folder holding the five release binaries.
test-homebrew binaries:
    scripts/test-homebrew.sh "$(scripts/check-version.sh)" {{ quote(binaries) }}

test-aur binaries:
    scripts/test-aur.sh "$(scripts/check-version.sh)" {{ quote(binaries) }}
