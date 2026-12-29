#!/usr/bin/env bash
# Hosted native DMG rehearsal. Never sign, publish or bypass Gatekeeper.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && ${RUNNER_ENVIRONMENT:-} == github-hosted && $(uname -s) == Darwin ]]
artifacts=${1:?artifact directory}; out=${2:?output directory}; commit=${3:?commit}; arch=${4:?architecture}
[[ $(uname -m) == "$arch" && "$arch" =~ ^(arm64|x86_64)$ && "$commit" =~ ^[a-f0-9]{40}$ ]]
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)
python3 "$root/scripts/ci/macos-portable.py" verify "$artifacts" "$commit" "$arch" --profile release
version=$(sed -n 's/^version = "\([0-9.]*-alpha\.[0-9]*\)"$/\1/p' "$root/Cargo.toml")
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+$ ]]
work=$(mktemp -d "$RUNNER_TEMP/pira-dmg.XXXXXX"); mounted=0
cleanup() { if [[ $mounted == 1 ]]; then hdiutil detach "$work/mount"; fi; rm -rf -- "$work"; }
trap cleanup EXIT
mkdir "$work/payload" "$work/mount" "$work/installed"; mkdir -p "$out"
tar -xzf "$artifacts/Pira-macOS-$arch-release.tar.gz" -C "$work/payload"
ln -s /Applications "$work/payload/Applications"
dmg="$out/Pira-$version-macOS-$arch.dmg"
hdiutil create -volname 'Pira Alpha' -srcfolder "$work/payload" -format UDZO -ov "$dmg"
hdiutil verify "$dmg"
hdiutil attach "$dmg" -readonly -nobrowse -mountpoint "$work/mount"; mounted=1
[[ $(readlink "$work/mount/Applications") == /Applications ]]
# Compare every regular byte, not the Applications shortcut or Finder metadata.
while IFS= read -r -d '' file; do relative=${file#"$work/payload/"}; cmp -- "$file" "$work/mount/$relative"; done < <(find "$work/payload" -type f -print0)
ditto "$work/mount/Pira.app" "$work/installed/Pira.app"
cmp "$work/payload/Pira.app/Contents/MacOS/pira-desktop" "$work/installed/Pira.app/Contents/MacOS/pira-desktop"
[[ $("$work/mount/pira" --version) == "pira $version" ]]
(cd -- "$out"; shasum -a 256 "${dmg##*/}" > SHA256SUMS)
cp -- "$artifacts/BUILD-INFO.json" "$out/BUILD-INFO.json"
printf '%s\n' 'Unsigned DMG mounted read-only, exact payload verified, app copied into a disposable directory, CLI version passed. Developer ID/notarization and Gatekeeper acceptance are not verified.'
