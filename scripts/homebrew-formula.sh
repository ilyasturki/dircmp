#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "Usage: $0 <version> <folder holding the binaries>" >&2
  exit 1
fi
version=$1
binaries=$2
url=${RELEASE_URL:-'https://github.com/ilyasturki/dircmp/releases/download/v#{version}'}

sha() {
  sha256sum "$binaries/$1" | cut -d ' ' -f 1
}
darwin_arm64=$(sha dircmp-darwin-arm64)
darwin_x64=$(sha dircmp-darwin-x64)
linux_arm64=$(sha dircmp-linux-arm64)
linux_x64=$(sha dircmp-linux-x64)

cat << RUBY
class Dircmp < Formula
  desc "Terminal TUI for comparing two directories side by side"
  homepage "https://github.com/ilyasturki/dircmp"
  version "${version}"
  license "MIT"

  on_macos do
    on_arm do
      url "${url}/dircmp-darwin-arm64"
      sha256 "${darwin_arm64}"
    end
    on_intel do
      url "${url}/dircmp-darwin-x64"
      sha256 "${darwin_x64}"
    end
  end

  on_linux do
    on_arm do
      url "${url}/dircmp-linux-arm64"
      sha256 "${linux_arm64}"
    end
    on_intel do
      url "${url}/dircmp-linux-x64"
      sha256 "${linux_x64}"
    end
  end

  def install
    binary = Dir.glob("*").first
    chmod 0755, binary
    bin.install binary => "dircmp"
    generate_completions_from_executable(bin/"dircmp", "completions")
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dircmp --version")
  end
end
RUBY
