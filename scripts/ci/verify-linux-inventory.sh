#!/usr/bin/env bash
# Verify the unsigned CI bundle before package inspection, extraction or install.
set -euo pipefail
export LC_ALL=C
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
directory=${1:?supply the downloaded artifact directory}
commit=${2:?supply the expected commit}
fail() { printf '%s\n' "$*" >&2; exit 1; }

[[ "$commit" =~ ^[0-9a-f]{40}$ ]] || fail 'Expected a full commit SHA.'
version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\([^"]*\)"$/\1/p' "$root/Cargo.toml")
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+$ ]] || fail 'Expected an alpha workspace version.'
machine=$(uname -m)
case "$machine" in
  x86_64) arch=amd64 ;;
  aarch64) arch=arm64 ;;
  *) fail "Unsupported machine architecture: $machine" ;;
esac
lock=$(sha256sum -- "$root/Cargo.lock")
base="pira-$version-linux-$arch"
payload=("$base.deb" "$base.tar.gz" BUILD-INFO.txt Pira-Source.tar.zst)
cd -- "$directory"
shopt -s dotglob nullglob
entries=(*)
[[ ${#entries[@]} == 5 ]] || fail 'Expected exactly five bundle files.'
for name in "${payload[@]}" SHA256SUMS; do
  [[ ! -L "$name" && -f "$name" && -s "$name" ]] || fail "Expected a nonempty regular file: $name"
done
# Do not parse the supplied checksums as filename instructions. Reproduce the
# manifest from the fixed set of intended inputs in the producer's order.
sha256sum -- "${payload[@]}" | cmp -s -- - SHA256SUMS ||
  fail 'Bundle checksum manifest does not match the expected payload.'
# Match the exact producer schema: no duplicate or contradictory keys, or
# unknown build metadata. Compare the Rust version as informational only.
awk -v "commit=$commit" -v "arch=$arch" -v "lock=${lock%% *}" '
  NR == 1 && $0 == "commit=" commit { next }
  NR == 2 && $0 == "architecture=" arch { next }
  NR == 3 && $0 == "profile=release" { next }
  NR == 4 && /^rust=rustc [[:print:]]+$/ { next }
  NR == 5 && $0 == "cargo_lock_sha256=" lock { next }
  { bad = 1 }
  END { exit (bad || NR != 5) }
' BUILD-INFO.txt || fail 'Bundle build metadata does not match the expected source.'
