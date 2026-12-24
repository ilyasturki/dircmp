#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
version=${1:-}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Usage: $0 X.Y.Z" >&2; exit 1; }
grep -q "^## \[${version//./\\.}\]" CHANGELOG.md ||
  { echo "CHANGELOG.md has no '## [$version]' section" >&2; exit 1; }
[[ -z $(git status --porcelain --untracked-files=no -- . ':!CHANGELOG.md') ]] ||
  { echo "commit or set aside the other changes first" >&2; exit 1; }
! git rev-parse -q --verify "refs/tags/v$version" > /dev/null ||
  { echo "tag v$version already exists" >&2; exit 1; }

replace() {
  sed "$1" "$2" > "$2.new"
  mv "$2.new" "$2"
}
replace "/^\[package\]/,/^\[dependencies\]/s/^version = .*/version = \"$version\"/" Cargo.toml
replace "s/^    \"version\": \"[^\"]*\"/    \"version\": \"$version\"/" package.json
cargo update --workspace --offline --quiet
scripts/check-version.sh "v$version" > /dev/null

git add Cargo.toml Cargo.lock package.json CHANGELOG.md
git commit --quiet -m "chore(release): v$version"
git tag -a "v$version" -m "$version"
echo "committed and tagged v$version"
