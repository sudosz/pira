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
mkdir "$d/public"
printf sample > "$d/public/sample.txt"
ssh-keygen -q -t ed25519 -N '' -f "$d/host"
ssh-keygen -q -t ed25519 -N '' -f "$d/wrong"
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
password=$(rclone obscure pira-fixture-only)
printf '[fixture]\ntype = sftp\nhost = 127.0.0.1\nuser = fixture\nport = %s\npass = %s\n' "$port" "$password" > "$d/config"
chmod 600 "$d/config"
printf '[127.0.0.1]:%s %s\n' "$port" "$(cut -d' ' -f1-2 "$d/host.pub")" > "$d/known_hosts"
printf '[127.0.0.1]:%s %s\n' "$port" "$(cut -d' ' -f1-2 "$d/wrong.pub")" > "$d/wrong_hosts"
rclone serve sftp "$d/public" --addr "127.0.0.1:$port" --key "$d/host" --user fixture --pass pira-fixture-only --read-only > "$d/server.log" 2>&1 &
server=$!
for ((attempt=0; attempt<60; attempt++)); do
  if grep -qi 'listening' "$d/server.log"; then break; fi
  kill -0 "$server" || { cat "$d/server.log"; exit 1; }
  sleep .1
done
"$pira" remote --config "$d/config" browse fixture / --known-hosts "$d/known_hosts" > "$d/list.json"
python3 -c 'import json,sys; assert [row["Name"] for row in json.load(open(sys.argv[1]))] == ["sample.txt"]' "$d/list.json"
if "$pira" remote --config "$d/config" browse fixture / --known-hosts "$d/wrong_hosts" > "$d/wrong.json" 2> "$d/wrong.log"; then
  echo 'Wrong key was unexpectedly accepted' >&2
  exit 1
fi
test ! -s "$d/wrong.json"
test "$(cat "$d/public/sample.txt")" = sample
printf 'Loopback SFTP passed a correct pin, rejected a wrong pin, and left input unchanged.\n'
