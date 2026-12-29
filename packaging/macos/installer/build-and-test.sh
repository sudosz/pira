#!/usr/bin/env bash
# Hosted native DMG rehearsal. Never sign, publish or bypass Gatekeeper.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && ${RUNNER_ENVIRONMENT:-} == github-hosted && $(uname -s) == Darwin ]]
input=${1:?verified payload directory}; out=${2:?output directory}; commit=${3:?commit}; arch=${4:?architecture}
[[ $(uname -m) == "$arch" && "$arch" =~ ^(arm64|x86_64)$ && "$commit" =~ ^[a-f0-9]{40}$ ]]
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)
version=0.1.0-alpha.4
python3 - "$input" "$commit" "$arch" <<'PYVERIFY'
import hashlib, json, pathlib, sys
root=pathlib.Path(sys.argv[1]); m=json.loads((root/'INSTALLER-PROVENANCE.json').read_text())
assert m['schema']=='pira-native-wrapper-rehearsal-v1' and m['source_commit']=='d330c13828fecb23badfb53c9edabbecf35c2b2b' and m['packaging_commit']==sys.argv[2] and m['target']=='macos-'+sys.argv[3] and m['version']=='0.1.0-alpha.4'
payload=root/'payload'; files={p.relative_to(payload).as_posix(): hashlib.file_digest(p.open('rb'),'sha256').hexdigest() for p in payload.rglob('*') if p.is_file()}
assert files==m['files']
PYVERIFY
work=$(mktemp -d "$RUNNER_TEMP/pira-dmg.XXXXXX"); mounted=0
cleanup() { if [[ $mounted == 1 ]]; then hdiutil detach "$work/mount"; fi; rm -rf -- "$work"; }
trap cleanup EXIT
mkdir "$work/payload" "$work/mount" "$work/installed"; mkdir -p "$out"
ditto "$input/payload" "$work/payload"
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
cp -- "$input/payload/BUILD-INFO.json" "$out/BUILD-INFO.json"
cp -- "$input/INSTALLER-PROVENANCE.json" "$out/INSTALLER-PROVENANCE.json"
printf '%s\n' 'Unsigned DMG mounted read-only, exact payload verified, app copied into a disposable directory, CLI version passed. Developer ID/notarization and Gatekeeper acceptance are not verified.'
