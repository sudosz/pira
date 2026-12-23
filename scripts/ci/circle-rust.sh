#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
# Fixture files must never be group-writable, regardless of runner defaults.
umask 077
mode=${1:-native-copy}
case "$mode" in
  native-copy|desktop|package) ;;
  *) echo 'Expected native-copy, desktop or package' >&2; exit 2 ;;
esac
case "$(uname -s):$(uname -m)" in
  Linux:x86_64)
    triple=x86_64-unknown-linux-gnu
    expected=4acc9acc76d5079515b46346a485974457b5a79893cfb01112423c89aeb5aa10
    ;;
  Darwin:arm64)
    triple=aarch64-apple-darwin
    expected=aeb4105778ca1bd3c6b0e75768f581c656633cd51368fa61289b6a71696ac7e1
    ;;
  *) printf 'Unsupported CircleCI runner: %s:%s\n' "$(uname -s)" "$(uname -m)" >&2; exit 2 ;;
esac
toolchain="$(sed -nE 's/^channel = "([0-9]+\.[0-9]+\.[0-9]+)"$/\1/p' rust-toolchain.toml)"
[[ $toolchain =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
export PATH="$HOME/.cargo/bin:$PATH"
if ! command -v rustup >/dev/null; then
  scratch="$(mktemp -d)"
  trap 'rm -f -- "$scratch/rustup-init"; rmdir "$scratch"' EXIT
  curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --connect-timeout 15 --max-time 180 \
    --output "$scratch/rustup-init" "https://static.rust-lang.org/rustup/archive/1.29.0/$triple/rustup-init"
  printf '%s  %s\n' "$expected" "$scratch/rustup-init" | shasum -a 256 -c -
  chmod u+x -- "$scratch/rustup-init"
  "$scratch/rustup-init" -y --no-modify-path --default-toolchain none
fi
if ! rustup run "$toolchain" rustc --version; then
  rustup toolchain install "$toolchain" --profile minimal
fi
rustup run "$toolchain" rustc --version --verbose
case "$mode" in
  native-copy) rustup run "$toolchain" cargo test --locked -p pira-core -p pira-cli -p pira-windows-apps -p pira-windows-directory -- --test-threads=1 ;;
  desktop) rustup run "$toolchain" cargo test --locked -p pira-windows-apps -p pira-windows-directory; rustup run "$toolchain" cargo build --locked -p pira-desktop -p pira-cli ;;
  package) rustup run "$toolchain" cargo build --release --locked -p pira-cli -p pira-desktop ;;
esac
