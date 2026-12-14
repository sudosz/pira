#!/usr/bin/env bash
set -euo pipefail
binary=$(realpath -- "${1:?supply the Pira desktop binary}")
test -x "$binary"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/first" "$work/second"
export PIRA_SMOKE_WORK="$work" PIRA_SMOKE_BINARY="$binary"
export PIRA_SMOKE_PNG="${2:-}"
input='گزارش-2026 (final).zip'
printf fixture > "$work/first/$input"
printf version > "$work/second/$input"
printf second > "$work/second/other.txt"
fingerprint() {
  find "$work/first" "$work/second" -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum
}
before=$(fingerprint)
xvfb-run -a -s '-screen 0 1280x900x24' bash -euc '
  unset WAYLAND_DISPLAY
  export LIBGL_ALWAYS_SOFTWARE=1
  "$PIRA_SMOKE_BINARY" --compare "$PIRA_SMOKE_WORK/first" "$PIRA_SMOKE_WORK/second" >"$PIRA_SMOKE_WORK/desktop.log" 2>&1 &
  pid=$!
  trap "kill $pid 2>/dev/null || true" EXIT
  window=
  for ((n=0; n<60; n++)); do
    window=$(xdotool search --onlyvisible --name "^Pira$" 2>/dev/null | head -1 || true)
    [[ -z "$window" ]] || break
    kill -0 "$pid" || exit 1
    sleep .2
  done
  [[ -n "$window" ]]
  sleep .5
  kill -0 "$pid"
  if grep -E "could not load bundled fonts|panicked" "$PIRA_SMOKE_WORK/desktop.log"; then exit 1; fi
  if [[ -n "$PIRA_SMOKE_PNG" ]]; then
    import -window "$window" "$PIRA_SMOKE_PNG"
  fi
' || { cat "$work/desktop.log" >&2; exit 1; }
[[ "$before" == "$(fingerprint)" ]]
printf '%s\n' 'Pira opened native Compare with the mixed-script fixture and did not change source files.'
