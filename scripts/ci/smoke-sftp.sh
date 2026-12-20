#!/usr/bin/env bash
set -euo pipefail
pira=$(realpath -- "${1:?pass Pira CLI binary}")
d=$(mktemp -d)
chmod 700 "$d"
server=""
cleanup() {
  [[ -z "$server" ]] || kill "$server" 2>/dev/null || true
  rm -rf -- "$d"
}
trap cleanup EXIT
mkdir -p "$d/public/Folder/Nested"
printf sample > "$d/public/sample.txt"
ln -s sample.txt "$d/public/reported-link.txt"
printf pdf! > "$d/public/Folder/تمرین.PDF"
printf jpeg! > "$d/public/Folder/Photo.jpg"
printf 'not counted by a one-level summary' > "$d/public/Folder/Nested/large.txt"
ln -s Photo.jpg "$d/public/Folder/Reported-photo.jpg"
ssh-keygen -q -t ed25519 -N '' -f "$d/host"
ssh-keygen -q -t ed25519 -N '' -f "$d/wrong"
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
password=$(rclone obscure pira-fixture-only)
printf '[fixture]\ntype = sftp\nhost = 127.0.0.1\nuser = fixture\nport = %s\npass = %s\n' "$port" "$password" > "$d/config"
chmod 600 "$d/config"
printf '[127.0.0.1]:%s %s\n' "$port" "$(cut -d' ' -f1-2 "$d/host.pub")" > "$d/known_hosts"
printf '[127.0.0.1]:%s %s\n' "$port" "$(cut -d' ' -f1-2 "$d/wrong.pub")" > "$d/wrong_hosts"
rclone serve sftp "$d/public" --addr "127.0.0.1:$port" --key "$d/host" --user fixture --pass pira-fixture-only --read-only --links > "$d/server.log" 2>&1 &
server=$!
for ((attempt=0; attempt<60; attempt++)); do
  if grep -qi 'listening' "$d/server.log"; then break; fi
  kill -0 "$server" || { cat "$d/server.log"; exit 1; }
  sleep .1
done
# Verify the loopback server actually exposes the harmless in-scope link, so
# the client exclusion below cannot pass merely because the fixture hides it.
rclone --config "$d/config" --sftp-known-hosts-file "$d/known_hosts" \
  --sftp-skip-links=false --sftp-shell-type=none --sftp-disable-hashcheck \
  lsjson --max-depth 1 -- fixture:/ > "$d/provider.json"
"$pira" remote --config "$d/config" browse fixture / --known-hosts "$d/known_hosts" > "$d/list.json"
python3 - "$d/provider.json" "$d/list.json" <<'PYTHON'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as provider_file:
    assert "reported-link.txt" in {row["Name"] for row in json.load(provider_file)}
with open(sys.argv[2], encoding="utf-8") as client_file:
    rows = {row["Name"]: row for row in json.load(client_file)}
assert set(rows) == {"Folder", "sample.txt"}
assert rows["Folder"]["IsDir"] is True
assert rows["sample.txt"]["IsDir"] is False and rows["sample.txt"]["Size"] == 6
PYTHON
if "$pira" remote --config "$d/config" browse fixture / --known-hosts "$d/wrong_hosts" > "$d/wrong.json" 2> "$d/wrong.log"; then
  echo 'Wrong key was unexpectedly accepted' >&2
  exit 1
fi
test ! -s "$d/wrong.json"

# Review is local: placing this canary first on PATH proves rclone is never
# launched for an unapproved review or after target, budget or pin changes.
mkdir "$d/canary"
cat > "$d/canary/rclone" <<'CANARY'
#!/usr/bin/env bash
printf started > "$PIRA_PROVIDER_CANARY"
exit 1
CANARY
chmod +x "$d/canary/rclone"
summary=("$pira" remote --config "$d/config" summarize fixture)
offline() {
  PATH="$d/canary:$PATH" PIRA_PROVIDER_CANARY="$d/spawned" "${summary[@]}" "$@"
}
approval_from() {
  python3 - "$1" <<'PYTHON'
import json
import sys
with open(sys.argv[1], encoding="utf-8") as result:
    review = json.load(result)
assert review["status"] == "review" and review["recursive"] is False
print(review["approval"])
PYTHON
}
offline /Folder --known-hosts "$d/known_hosts" > "$d/review.json"
approved=$(approval_from "$d/review.json")
for change in folder pin budget; do
  altered=(/Folder --known-hosts "$d/known_hosts")
  case "$change" in
    folder) altered[0]=/ ;;
    pin) altered[2]="$d/wrong_hosts" ;;
    budget) altered+=(--max-entries 1) ;;
  esac
  if offline "${altered[@]}" --approve "$approved" > "$d/stale.json" 2> "$d/stale.log"; then
    echo 'Changed review was unexpectedly accepted' >&2
    exit 1
  fi
  test ! -s "$d/stale.json"
  grep -q 'review does not match' "$d/stale.log"
done
test ! -e "$d/spawned"
"${summary[@]}" /Folder/ --known-hosts "$d/known_hosts" --approve "$approved" > "$d/summary.json"
offline /Folder --known-hosts "$d/known_hosts" --max-entries 1 > "$d/limited-review.json"
if "${summary[@]}" /Folder --known-hosts "$d/known_hosts" --max-entries 1   --approve "$(approval_from "$d/limited-review.json")" > "$d/limited.json" 2> "$d/limited.log"; then
  echo 'Capped summary should return a partial report and nonzero exit' >&2
  exit 1
fi
python3 - "$d/summary.json" "$d/limited.json" <<'PYTHON'
import json
import sys
with open(sys.argv[1], encoding="utf-8") as result:
    summary = json.load(result)
with open(sys.argv[2], encoding="utf-8") as result:
    limited = json.load(result)
assert summary["status"] == "complete" and summary["recursive"] is False
assert summary["folder"] == "/Folder/"
assert summary["rows_reported"] == summary["rows_counted"] == 3
assert summary["invalid_rows_not_counted"] == 0
assert summary["child_directories_not_scanned"] == 1
assert summary["totals"] == {"files": 2, "known_logical_bytes": 9, "files_with_unknown_size": 0}
assert summary["categories"]["document"]["known_logical_bytes"] == 4
assert summary["categories"]["image"]["known_logical_bytes"] == 5
bands = summary["file_size_bands"]
assert [band["files"] for band in bands] == [2, 0, 0, 0]
assert [band["known_logical_bytes"] for band in bands] == [9, 0, 0, 0]
assert bands[0]["maximum_bytes_exclusive"] == 1024 ** 2
assert bands[-1]["minimum_bytes_inclusive"] == 1024 ** 3
assert bands[-1]["maximum_bytes_exclusive"] is None
assert "تمرین" not in str(summary) and "Photo.jpg" not in str(summary)
assert limited["status"] == "partial"
assert limited["rows_counted"] == 1 and limited["rows_reported"] == 3
assert limited["rows_outside_report_limit"] == 2
PYTHON
for mode in file missing wrong-pin; do
  params=(/Folder --known-hosts "$d/known_hosts")
  case "$mode" in
    file) params[0]=/sample.txt ;;
    missing) params[0]=/NotFound ;;
    wrong-pin) params[2]="$d/wrong_hosts" ;;
  esac
  offline "${params[@]}" > "$d/error-review.json"
  if "${summary[@]}" "${params[@]}" --approve "$(approval_from "$d/error-review.json")" > "$d/error.json" 2> "$d/error.log"; then
    echo "Summary unexpectedly accepted $mode" >&2
    exit 1
  fi
  test ! -s "$d/error.json"
done
test ! -e "$d/spawned"
for unsafe in config known_hosts; do
  chmod 666 "$d/$unsafe"
  if offline /Folder --known-hosts "$d/known_hosts" > "$d/unsafe.json" 2> "$d/unsafe.log"; then
    echo "Review unexpectedly accepted broad permissions on $unsafe" >&2
    exit 1
  fi
  test ! -s "$d/unsafe.json"
  grep -q 'permissions are too broad' "$d/unsafe.log"
  chmod 600 "$d/$unsafe"
done
test ! -e "$d/spawned"
# Inspect a real Unicode file using one bounded metadata listing. The shim
# forwards the original argv only if it requests the exact reviewed parent.
mkdir "$d/audited"
cat > "$d/audited/rclone" <<'AUDIT'
#!/usr/bin/env bash
set -euo pipefail
original=("$@")
pins=no
links=no
shell_disabled=no
hash_disabled=no
while [[ $# -gt 0 ]]; do
  case "$1" in
    --sftp-known-hosts-file)
      [[ -f "$2" ]]
      pins=yes
      ;;
    --sftp-skip-links) links=yes ;;
    --sftp-shell-type=none) shell_disabled=yes ;;
    --sftp-disable-hashcheck) hash_disabled=yes ;;
    lsjson)
      [[ $# -eq 6 && "$2" == --max-depth && "$3" == 1 && "$4" == --no-mimetype &&
         "$5" == -- && "$6" == "$PIRA_FIXTURE_PARENT" ]]
      [[ "$pins:$links:$shell_disabled:$hash_disabled" == yes:yes:yes:yes ]]
      printf 'metadata listing\n' >> "$PIRA_INSPECT_AUDIT"
      exec "$PIRA_REAL_RCLONE" "${original[@]}"
      ;;
  esac
  shift
done
exit 1
AUDIT
chmod 700 "$d/audited/rclone"
real_rclone=$(realpath -- "$(command -v rclone)")
inspect=("$pira" remote --config "$d/config" inspect-file fixture)
inspect_offline() {
  PATH="$d/canary:$PATH" PIRA_PROVIDER_CANARY="$d/inspect-spawned" "${inspect[@]}" "$@"
}
inspect_real() {
  local parent=$1
  shift
  PATH="$d/audited:$PATH" PIRA_REAL_RCLONE="$real_rclone" PIRA_INSPECT_AUDIT="$d/inspection-audit" \
    PIRA_FIXTURE_PARENT="fixture:$parent" "${inspect[@]}" "$@"
}
inspect_approval() {
  python3 - "$1" "$2" "$3" <<'PYTHON'
import json
import re
import sys

with open(sys.argv[1], encoding="utf-8") as result:
    review = json.load(result)
assert review["status"] == "review" and review["profile"] == "fixture"
assert review["path"] == sys.argv[2] and review["list_parent"] == sys.argv[3]
assert review["operation"] == "parent_metadata_listing"
for field in ("identity_verified", "confinement_verified", "content_read", "transfer_authorized"):
    assert review[field] is False
assert re.fullmatch(r"[0-9a-f]{64}", review["approval"])
print(review["approval"])
PYTHON
}
inventory() (
  cd "$d/public"
  find . -printf '%y\t%P\t%l\n' | LC_ALL=C sort
  find . -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum
)
inventory > "$d/inspect-before"
chosen=/Folder/تمرین.PDF
inspect_offline "$chosen" --known-hosts "$d/known_hosts" > "$d/inspect-review.json"
approved_file=$(inspect_approval "$d/inspect-review.json" "$chosen" /Folder/)
# The approval binds pin bytes, not merely which path was selected.
cp "$d/known_hosts" "$d/reviewed-pins"
inspect_offline "$chosen" --known-hosts "$d/reviewed-pins" > "$d/copied-pins-review.json"
same_pin_token=$(inspect_approval "$d/copied-pins-review.json" "$chosen" /Folder/)
cat "$d/wrong_hosts" > "$d/reviewed-pins"
for change in path pin; do
  altered=("$chosen" --known-hosts "$d/known_hosts")
  stale_token=$approved_file
  case "$change" in
    path) altered[0]=/Folder/Photo.jpg ;;
    pin) altered[2]="$d/reviewed-pins"; stale_token=$same_pin_token ;;
  esac
  if inspect_offline "${altered[@]}" --approve "$stale_token" > "$d/inspect-stale.json" 2> "$d/inspect-stale.log"; then
    echo 'Inspect unexpectedly accepted stale approval' >&2
    exit 1
  fi
  test ! -s "$d/inspect-stale.json"
  grep -q 'review does not match' "$d/inspect-stale.log"
done
test ! -e "$d/inspect-spawned"
inspect_real /Folder/ "$chosen" --known-hosts "$d/known_hosts" --approve "$approved_file" > "$d/inspect-result.json"
python3 - "$d/inspect-result.json" "$chosen" <<'PYTHON'
from datetime import datetime
import json
import sys

with open(sys.argv[1], encoding="utf-8") as result:
    report = json.load(result)
assert set(report) == {
    "path", "logical_bytes", "server_modified", "operation", "identity_verified",
    "confinement_verified", "content_read", "transfer_authorized",
}
assert report["path"] == sys.argv[2] and report["logical_bytes"] == 4
assert report["operation"] == "parent_metadata_listing"
for field in ("identity_verified", "confinement_verified", "content_read", "transfer_authorized"):
    assert report[field] is False
assert datetime.fromisoformat(report["server_modified"].replace("Z", "+00:00")).utcoffset() is not None
PYTHON
for mode in link missing directory wrong-pin; do
  params=("$chosen" --known-hosts "$d/known_hosts")
  parent=/
  expect='exact file not present'
  case "$mode" in
    link) params[0]=/reported-link.txt ;;
    missing) params[0]=/NotFound ;;
    directory) params[0]=/Folder; expect='listed as a folder' ;;
    wrong-pin)
      parent=/Folder/
      params[2]="$d/wrong_hosts"
      expect='rclone could not list the remote directory'
      ;;
  esac
  inspect_offline "${params[@]}" > "$d/inspect-denied-review.json"
  token=$(inspect_approval "$d/inspect-denied-review.json" "${params[0]}" "$parent")
  if inspect_real "$parent" "${params[@]}" --approve "$token" > "$d/inspect-denied.json" 2> "$d/inspect-denied.log"; then
    echo "Inspect unexpectedly accepted $mode" >&2
    exit 1
  fi
  test ! -s "$d/inspect-denied.json"
  grep -Fq "$expect" "$d/inspect-denied.log"
done
test ! -e "$d/inspect-spawned"
# Preview an explicit new local name and inspect remote metadata only. A
# changed or occupied name must refuse without launching the provider.
dest="$d/proposed.pdf"
inspect_offline "$chosen" --known-hosts "$d/known_hosts" --destination "$dest" > "$d/local-review.json"
dest_token=$(inspect_approval "$d/local-review.json" "$chosen" /Folder/)
test "$dest_token" != "$approved_file"
test ! -e "$dest"
if inspect_offline "$chosen" --known-hosts "$d/known_hosts" --destination "$d/other.pdf" --approve "$dest_token" > "$d/local-denied.json" 2> "$d/local-denied.log"; then
  echo 'Inspect unexpectedly approved a different local destination' >&2
  exit 1
fi
grep -Fq 'review does not match' "$d/local-denied.log"
printf 'unchanged fixture' > "$dest"
if inspect_offline "$chosen" --known-hosts "$d/known_hosts" --destination "$dest" --approve "$dest_token" > "$d/local-denied.json" 2> "$d/local-denied.log"; then
  echo 'Inspect unexpectedly approved an occupied local destination' >&2
  exit 1
fi
grep -Fq 'destination already exists' "$d/local-denied.log"
test "$(cat "$dest")" = 'unchanged fixture'
test ! -e "$d/inspect-spawned"
rm -- "$dest"
inspect_real /Folder/ "$chosen" --known-hosts "$d/known_hosts" --destination "$dest" --approve "$dest_token" > "$d/local-result.json"
python3 - "$d/local-result.json" "$dest" <<'PYTHON'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as result:
    report = json.load(result)
assert report["local_destination"] == {
    "path": sys.argv[2],
    "status": "absent_when_checked",
    "identity_verified": False,
    "write_access_checked": False,
    "content_written": False,
}
assert report["logical_bytes"] == 4
assert report["content_read"] is report["transfer_authorized"] is False
PYTHON
test ! -e "$dest" && test ! -e "$d/other.pdf"
printf 'Prospective destination stayed unwritten; exact parent metadata only.\n'
# One audited listing per approved request, including provider denials.
test "$(grep -Fxc 'metadata listing' "$d/inspection-audit")" = 6
inventory > "$d/inspect-after"
cmp "$d/inspect-before" "$d/inspect-after"
test "$(cat "$d/public/Folder/تمرین.PDF")" = 'pdf!'
test "$(cat "$d/public/Folder/Photo.jpg")" = 'jpeg!'
test "$(cat "$d/public/Folder/Nested/large.txt")" = 'not counted by a one-level summary'
test "$(readlink "$d/public/Folder/Reported-photo.jpg")" = 'Photo.jpg'
test "$(cat "$d/public/sample.txt")" = sample
test "$(readlink "$d/public/reported-link.txt")" = sample.txt
printf 'Loopback SFTP listed and summarized one reviewed folder, inspected one exact file using metadata only, refused invalid approvals and pins, and left input unchanged.\n'
