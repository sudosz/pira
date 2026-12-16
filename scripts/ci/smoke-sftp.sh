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
test "$(cat "$d/public/Folder/تمرین.PDF")" = 'pdf!'
test "$(cat "$d/public/Folder/Photo.jpg")" = 'jpeg!'
test "$(cat "$d/public/Folder/Nested/large.txt")" = 'not counted by a one-level summary'
test "$(readlink "$d/public/Folder/Reported-photo.jpg")" = 'Photo.jpg'
test "$(cat "$d/public/sample.txt")" = sample
test "$(readlink "$d/public/reported-link.txt")" = sample.txt
printf 'Loopback SFTP listed and summarized one reviewed folder, refused invalid approvals and pins, and left input unchanged.\n'
