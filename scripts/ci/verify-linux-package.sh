#!/usr/bin/env bash
set -euo pipefail
shopt -s nullglob
export LC_ALL=C
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd -- "${1:?pass package directory}"
debs=(./*.deb)
archives=(./*.tar.gz)
[[ ${#debs[@]} == 1 && ${#archives[@]} == 1 ]]
[[ $(wc -l < SHA256SUMS) == 3 ]]
sha256sum --strict --check SHA256SUMS
[[ $(dpkg-deb --field "${debs[0]}" Package) == pira ]]
[[ $(dpkg-deb --field "${debs[0]}" Architecture) == "$(dpkg --print-architecture)" ]]
expected_commit=${2:-}
if [[ -n "$expected_commit" ]]; then
  grep -Fxq "commit=$expected_commit" BUILD-INFO.txt
fi
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
mkdir "$tmp/deb" "$tmp/archive" "$tmp/fixture"
tar -tzf "${archives[0]}" > "$tmp/entries"
awk '
  $0 !~ /^pira-[[:alnum:].+-]+\// || $0 ~ /(^|\/)\.\.(\/|$)/ { exit 1 }
  END { if (NR == 0) exit 1 }
' "$tmp/entries"
dpkg-deb --extract "${debs[0]}" "$tmp/deb"
tar --no-same-owner --no-same-permissions -xzf "${archives[0]}" -C "$tmp/archive"
unpacked=("$tmp/archive"/*/)
[[ ${#unpacked[@]} == 1 ]]
printf fixture > "$tmp/fixture/report.txt"
for tree in "$tmp/deb" "${unpacked[0]}"; do
  "$tree/usr/bin/pira" --version
  "$tree/usr/bin/pira" scan "$tmp/fixture" > "$tmp/scan.json"
  python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert d["logical_bytes"] == 7 and not d["truncated"] and not d["error_count"]' "$tmp/scan.json"
  test -f "$tree/usr/share/applications/io.github.sudosz.pira.desktop"
  for doc in LICENSE-MIT LICENSE-APACHE Inter-OFL.txt Vazirmatn-OFL.txt; do
    test -s "$tree/usr/share/doc/pira/$doc"
  done
  [[ -z $(find "$tree" -type l -print -quit) ]]
done
cmp "$tmp/deb/usr/bin/pira" "${unpacked[0]}/usr/bin/pira"
cmp "$tmp/deb/usr/bin/pira-desktop" "${unpacked[0]}/usr/bin/pira-desktop"
bash "$root/scripts/smoke-linux-desktop.sh" "$tmp/deb/usr/bin/pira-desktop"
