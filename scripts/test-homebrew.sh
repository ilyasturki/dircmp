#!/usr/bin/env bash
# Installs the formula in Homebrew's own container, from local binaries.
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "Usage: $0 <version> <folder holding the binaries>" >&2
  exit 1
fi
scripts=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cp "$2"/dircmp-* "$scripts/smoke.sh" "$work/"
RELEASE_URL=file:///work "$scripts/homebrew-formula.sh" "$1" "$work" > "$work/dircmp.rb"
chmod -R a+rX "$work"

docker run --rm -e HOMEBREW_NO_AUTO_UPDATE=1 -v "$work:/work:ro" homebrew/brew bash -euc '
  brew tap-new --no-git local/test > /dev/null
  cp /work/dircmp.rb "$(brew --repository local/test)/Formula/"
  brew trust local/test 2> /dev/null || true
  brew install local/test/dircmp
  brew test local/test/dircmp
  brew style local/test/dircmp
  bash /work/smoke.sh "$(brew --prefix)/bin/dircmp" "$1"
  for completion in etc/bash_completion.d/dircmp share/zsh/site-functions/_dircmp share/fish/vendor_completions.d/dircmp.fish; do
    test -s "$(brew --prefix)/$completion" || { echo "missing $completion" >&2; exit 1; }
  done
' _ "$1"
