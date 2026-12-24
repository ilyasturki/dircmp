#!/usr/bin/env bash
# Builds, installs, runs and lints both PKGBUILDs in an Arch container, from local files.
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "Usage: $0 <version> <folder holding the linux binaries>" >&2
  exit 1
fi
version=$1
scripts=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/dircmp" "$work/dircmp-bin"

# The names makepkg expects, so that it downloads nothing.
tarball="$work/dircmp/dircmp-$version.tar.gz"
git -C "$scripts/.." archive --prefix="dircmp-$version/" -o "$tarball" HEAD
"$scripts/pkgbuild.sh" dircmp "$version" "$tarball" > "$work/dircmp/PKGBUILD"

cp "$2/dircmp-linux-x64" "$work/dircmp-bin/dircmp-bin-$version-x86_64"
cp "$scripts/../LICENSE" "$work/dircmp-bin/LICENSE-$version"
"$scripts/pkgbuild.sh" dircmp-bin "$version" "$2" > "$work/dircmp-bin/PKGBUILD"

cp "$scripts/smoke.sh" "$work/"
chmod -R a+rX "$work"

docker run --rm -v "$work:/work:ro" archlinux:base-devel bash -euc '
  pacman -Syu --noconfirm --needed cargo namcap > /dev/null
  useradd -m builder
  echo "builder ALL=(ALL) NOPASSWD: ALL" >> /etc/sudoers
  cp -r /work /tmp/build
  chown -R builder /tmp/build
  for package in dircmp dircmp-bin; do
    echo "==== $package"
    cd "/tmp/build/$package"
    sudo -u builder makepkg --noconfirm
    built=$(ls "$package"-[0-9]*.pkg.tar.zst)
    pacman -U --noconfirm "$built"
    bash /tmp/build/smoke.sh /usr/bin/dircmp "$1"
    pacman -Qlq "$package" | grep -v "/$"
    echo "---- namcap"
    namcap PKGBUILD "$built"
    pacman -R --noconfirm "$package"
  done
' _ "$version"
