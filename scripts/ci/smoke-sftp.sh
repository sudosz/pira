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
mkdir -p "$d/public/Folder"
printf sample > "$d/public/sample.txt"
ln -s sample.txt "$d/public/reported-link.txt"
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
test "$(cat "$d/public/sample.txt")" = sample
test "$(readlink "$d/public/reported-link.txt")" = sample.txt
printf 'Loopback SFTP omitted the reported link, kept file and directory rows, rejected a wrong pin, and left input unchanged.\n'
