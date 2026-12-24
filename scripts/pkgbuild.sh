#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "Usage: $0 dircmp <version> <source tarball>" >&2
  echo "       $0 dircmp-bin <version> <folder holding the linux binaries> [licence]" >&2
  exit 1
}
[[ $# -ge 3 ]] || usage
package=$1
version=$2

sha() {
  sha256sum "$1" | cut -d ' ' -f 1
}

header() {
  cat << PKGBUILD
# Maintainer: Ilyas Turki <ilyasturki at gmail dot com>
pkgname=$package
pkgver=$version
pkgrel=1
pkgdesc="Terminal TUI for comparing two directories side by side"
arch=('x86_64' 'aarch64')
url="https://github.com/ilyasturki/dircmp"
license=('MIT')
optdepends=('rclone: remote directory support')
PKGBUILD
}

# $1: the built binary, $2: the licence file.
install_steps() {
  cat << PKGBUILD
    install -Dm755 $1 "\$pkgdir/usr/bin/dircmp"
    install -Dm644 $2 "\$pkgdir/usr/share/licenses/\$pkgname/LICENSE"

    "\$pkgdir/usr/bin/dircmp" completions bash | install -Dm644 /dev/stdin "\$pkgdir/usr/share/bash-completion/completions/dircmp"
    "\$pkgdir/usr/bin/dircmp" completions zsh | install -Dm644 /dev/stdin "\$pkgdir/usr/share/zsh/site-functions/_dircmp"
    "\$pkgdir/usr/bin/dircmp" completions fish | install -Dm644 /dev/stdin "\$pkgdir/usr/share/fish/vendor_completions.d/dircmp.fish"
PKGBUILD
}

case $package in
  dircmp)
    header
    cat << PKGBUILD
depends=('gcc-libs' 'glibc')
makedepends=('cargo')
conflicts=('dircmp-bin')
source=("\$pkgname-\$pkgver.tar.gz::\$url/archive/v\$pkgver.tar.gz")
sha256sums=('$(sha "$3")')

prepare() {
    cd "\$pkgname-\$pkgver"
    cargo fetch --locked --target "\$(rustc --print host-tuple)"
}

build() {
    cd "\$pkgname-\$pkgver"
    export CARGO_TARGET_DIR=target
    cargo build --frozen --release
}

package() {
    cd "\$pkgname-\$pkgver"
PKGBUILD
    install_steps target/release/dircmp LICENSE
    echo '}'
    ;;
  dircmp-bin)
    binaries=$3
    licence=${4:-$(dirname "$0")/../LICENSE}
    header
    cat << PKGBUILD
provides=('dircmp')
conflicts=('dircmp')
options=('!strip' '!debug')
source=("LICENSE-\$pkgver::\$url/raw/v\$pkgver/LICENSE")
source_x86_64=("\$pkgname-\$pkgver-x86_64::\$url/releases/download/v\$pkgver/dircmp-linux-x64")
source_aarch64=("\$pkgname-\$pkgver-aarch64::\$url/releases/download/v\$pkgver/dircmp-linux-arm64")
sha256sums=('$(sha "$licence")')
sha256sums_x86_64=('$(sha "$binaries/dircmp-linux-x64")')
sha256sums_aarch64=('$(sha "$binaries/dircmp-linux-arm64")')

package() {
PKGBUILD
    install_steps '"$pkgname-$pkgver-$CARCH"' '"LICENSE-$pkgver"'
    echo '}'
    ;;
  *) usage ;;
esac
