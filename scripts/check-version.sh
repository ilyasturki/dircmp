#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
crate=$(sed -n '/^\[package\]/,/^\[dependencies\]/s/^version = "\([^"]*\)".*/\1/p' Cargo.toml)
lock=$(sed -n '/^name = "dircmp"/{n;s/^version = "\([^"]*\)".*/\1/p;}' Cargo.lock)
package=$(sed -n 's/^    "version": "\([^"]*\)".*/\1/p' package.json)
tag=${1:-v$crate}

if [[ -z $crate || $lock != "$crate" || $package != "$crate" || $tag != "v$crate" ]]; then
  echo "versions disagree: tag $tag, Cargo.toml '$crate', Cargo.lock '$lock', package.json '$package'" >&2
  exit 1
fi
echo "$crate"
