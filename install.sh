#!/usr/bin/env bash
# Pira alpha installer: explicit opt-in, exact release assets, no downloaded code execution.
set -euo pipefail
version=0.1.0-alpha.4
base="https://github.com/sudosz/pira/releases/download/v$version"
alpha=0; review=0
for arg in "$@"; do case "$arg" in --alpha) alpha=1;; --review) review=1;; *) echo "Unknown option: $arg" >&2; exit 2;; esac; done
[[ $alpha == 1 ]] || { echo 'Pira is an early alpha. Pass --alpha to opt in.' >&2; exit 2; }
fail() { printf '%s\n' "$*" >&2; exit 1; }
platform=$(uname -s); arch=$(uname -m)
case "$platform/$arch" in
 Linux/x86_64) name="pira-$version-linux-amd64.deb"; hash=e9737bcce06dd194016334a768e1f06a16cff806b9cd3241081a741d34101c33;;
 Darwin/arm64) name=Pira-macOS-arm64-release.tar.gz; hash=99cc1111664b6519f40b8f6138949405a6d683c5c17eb6e78a06b408a03db5c9;;
 Darwin/x86_64) name=Pira-macOS-x86_64-release.tar.gz; hash=43117ba4a87c95e8fca927e09cef1d9955226cbb3f160c48146b2ae42f42b12a;;
 *) fail 'Unsupported platform/architecture. See the official release.';;
esac
command -v curl >/dev/null || fail 'curl is required.'
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
curl -fsSL --proto '=https' --proto-redir '=https' --max-time 120 -o "$work/$name" "$base/$name"
if [[ $platform == Linux ]]; then
 printf '%s  %s\n' "$hash" "$work/$name" | sha256sum -c -
 command -v dpkg >/dev/null && command -v apt-get >/dev/null || fail 'This package requires Debian/Ubuntu amd64.'
 [[ $(dpkg --print-architecture) == amd64 ]] || fail 'Debian architecture differs.'
 target_deb=${version/-alpha./~alpha.}
 [[ $(dpkg-deb -f "$work/$name" Package) == pira && $(dpkg-deb -f "$work/$name" Version) == "$target_deb" && $(dpkg-deb -f "$work/$name" Architecture) == amd64 ]] || fail 'Package metadata differs.'
 installed=$(dpkg-query -W -f='${db:Status-Status}\t${Version}' pira 2>/dev/null || true)
 if [[ $installed == installed$'\t'* ]]; then
  current=${installed#*$'\t'}
  dpkg --compare-versions "$current" le "$target_deb" || fail 'Refusing to downgrade Pira.'
  if [[ $current == "$target_deb" ]]; then echo "Pira $version is already installed."; exit 0; fi
 elif [[ -n $installed && $installed != config-files$'\t'* ]]; then fail 'Pira package state needs APT repair first.'; fi
 [[ $review == 0 ]] || { echo 'Verified package. Review only.'; exit 0; }
 chmod 755 "$work"; chmod 644 "$work/$name"
 # Neither force nor automatic prompt acceptance, nor any package removal.
 if [[ $EUID == 0 ]]; then apt-get --no-remove install "$work/$name"; else sudo apt-get --no-remove install "$work/$name"; fi
 [[ $(dpkg-query -W -f='${Version}' pira) == "$target_deb" ]] || fail 'Installed version differs.'
 echo "Pira $version installed."
else
 printf '%s  %s\n' "$hash" "$work/$name" | shasum -a 256 -c -
 # The owner-maintained cask uses the exact reviewed ABI-specific digest.
 # Do not bypass quarantine or Gatekeeper; Homebrew manages native app placement.
 [[ $review == 0 ]] || { echo 'Verified portable macOS package. Review only.'; exit 0; }
 command -v brew >/dev/null || fail 'Homebrew is required for this macOS installer. Otherwise download the official portable archive.'
 # Require the already reviewed cask recipe, not an unrelated/floating cask.
 HOMEBREW_NO_AUTO_UPDATE=1 brew tap sudosz/pira
 localtap=$(brew --repository sudosz/pira)
 [[ -f "$localtap/Casks/pira-alpha.rb" ]] || fail 'Expected Pira cask missing.'
 printf '%s  %s\n' '8434053e8c08c42c4c06f1ff9cc7370c4567c186f2b699180ecad205dfd3234f' "$localtap/Casks/pira-alpha.rb" | shasum -a 256 -c -
 current=$(brew list --cask --versions pira-alpha 2>/dev/null || true)
 if [[ -n $current ]]; then
  [[ ${current##* } == "$version" ]] && { echo "Pira $version is already installed."; exit 0; }
  # The cask itself is pinned to this version; never silently downgrade.
  [[ $current =~ ^pira-alpha[[:space:]]0\.1\.0-alpha\.[123]$ ]] || fail 'Installed Pira version differs; refusing uncertain upgrade/downgrade.'
  HOMEBREW_NO_AUTO_UPDATE=1 brew upgrade --cask sudosz/pira/pira-alpha
 else
  HOMEBREW_NO_AUTO_UPDATE=1 brew install --cask sudosz/pira/pira-alpha
 fi
 echo 'Pira alpha installation requested. macOS native publisher signing/notarization is not provided; follow Gatekeeper.'
fi
