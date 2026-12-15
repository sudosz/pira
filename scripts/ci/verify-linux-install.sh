#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
phase=${1:?supply a lifecycle phase}
shift

fail() { printf '%s\n' "$*" >&2; exit 1; }
installed() {
  [[ $(dpkg-query -W -f='${db:Status-Status}' pira 2>/dev/null || true) == installed ]]
}
disposable_root() {
  [[ ${PIRA_TEST_DISPOSABLE:-} == 1 && $EUID == 0 ]] ||
    fail 'Package-manager phases must run as root in the explicitly disposable CI container.'
  grep -Fxq 'ID=ubuntu' /etc/os-release &&
    grep -Fxq 'VERSION_ID="24.04"' /etc/os-release ||
    fail 'Expected the Ubuntu 24.04 lifecycle test image.'
}
fixture_env() {
  [[ $EUID != 0 ]] || fail 'User-facing phases must run without root.'
  fixture=$(realpath -- "${1:?supply the synthetic fixture directory}")
  [[ -d "$fixture" && -O "$fixture" ]] || fail 'Expected a fixture owned by the test user.'
  export HOME="$fixture/home"
  export XDG_CONFIG_HOME="$HOME/.config" XDG_CACHE_HOME="$HOME/.cache"
  export XDG_DATA_HOME="$HOME/.local/share" XDG_STATE_HOME="$HOME/.local/state"
  export XDG_RUNTIME_DIR="$fixture/runtime"
}

desktop=/usr/share/applications/io.github.sudosz.pira.desktop
icon=/usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg
case "$phase" in
  prepare)
    fixture_env "$@"
    [[ ! -e "$HOME" ]] || fail 'Refusing to overwrite an existing user home.'
    mkdir -p "$XDG_CONFIG_HOME/pira" "$fixture/scan"
    install -d -m 0700 "$XDG_RUNTIME_DIR"
    printf '{"dark":false,"motion":false}\n' > "$XDG_CONFIG_HOME/pira/appearance.json"
    printf 'fixture' > "$fixture/scan/report.txt"
    (cd "$HOME" && sha256sum .config/pira/appearance.json) > "$fixture/preferences.sha256"
    ;;
  install)
    disposable_root
    cd -- "${1:?supply the verified artifact directory}"
    commit=${2:?supply exact commit}
    [[ "$commit" =~ ^[0-9a-f]{40}$ ]] || fail 'Expected a full commit SHA.'
    shopt -s nullglob
    packages=(./*.deb)
    [[ ${#packages[@]} == 1 ]] || fail 'Expected exactly one .deb.'
    sha256sum --strict --check SHA256SUMS
    grep -Fxq "commit=$commit" BUILD-INFO.txt
    [[ $(dpkg-deb --field "${packages[0]}" Package) == pira ]] || fail 'Unexpected package name.'
    [[ $(dpkg-deb --field "${packages[0]}" Architecture) == "$(dpkg --print-architecture)" ]] ||
      fail 'Package and container architectures do not match.'
    if installed || [[ -e /usr/bin/pira || -e /usr/bin/pira-desktop || -e "$desktop" || -e "$icon" ]]; then
      fail 'The disposable environment already contains Pira.'
    fi
    # Use APT's normal dependency/recommendation resolver. No test-only GUI
    # packages are installed before checking the resolved runtime and CLI.
    apt-get update
    apt-get -y install "$(realpath -- "${packages[0]}")"
    installed || fail 'APT did not install the Pira package.'
    [[ $(dpkg-query -W -f='${Version}' pira) == "$(dpkg-deb --field "${packages[0]}" Version)" ]] ||
      fail 'APT installed a different Pira version.'
    for path in /usr/bin/pira /usr/bin/pira-desktop "$desktop" "$icon"; do
      [[ -f "$path" ]] || fail "Missing installed file: $path"
      dpkg-query -S "$path" | grep -Fx "pira: $path"
    done
    for binary in /usr/bin/pira /usr/bin/pira-desktop; do
      dependencies=$(ldd "$binary")
      printf '%s\n' "$dependencies"
      if grep -Fq 'not found' <<<"$dependencies"; then fail "Unresolved runtime dependency for $binary"; fi
    done
    ;;
  cli)
    fixture_env "$@"
    /usr/bin/pira --version
    /usr/bin/pira scan "$fixture/scan" > "$fixture/installed-scan.json"
    grep -Eq '"logical_bytes"[[:space:]]*:[[:space:]]*7([,[:space:]]|$)' "$fixture/installed-scan.json"
    grep -Eq '"truncated"[[:space:]]*:[[:space:]]*false([,[:space:]]|$)' "$fixture/installed-scan.json"
    grep -Eq '"error_count"[[:space:]]*:[[:space:]]*0([,[:space:]]|$)' "$fixture/installed-scan.json"
    ;;
  prepare-x11)
    disposable_root
    socket_dir=/tmp/.X11-unix
    # Ubuntu containers do not run systemd-tmpfiles before starting Xvfb.
    [[ ! -L /tmp && -d /tmp && $(stat -c '%u:%g:%a' -- /tmp) == 0:0:1777 ]] ||
      fail 'Expected a root-owned sticky /tmp in the disposable container.'
    if [[ ! -e "$socket_dir" && ! -L "$socket_dir" ]]; then
      mkdir -m 1777 -- "$socket_dir"
    fi
    [[ ! -L "$socket_dir" && -d "$socket_dir" &&
       $(stat -c '%u:%g:%a' -- "$socket_dir") == 0:0:1777 ]] ||
      fail "Expected a root-owned sticky X11 socket directory at $socket_dir."
    ;;
  desktop)
    fixture_env "$@"
    desktop-file-validate "$desktop"
    export PIRA_LIFECYCLE_DESKTOP="$desktop" PIRA_LIFECYCLE_LOG="$fixture/launcher.log"
    xvfb-run -a -e "$fixture/xvfb.log" -s '-screen 0 1280x900x24' bash -euc '
      unset WAYLAND_DISPLAY
      export LIBGL_ALWAYS_SOFTWARE=1
      gio launch "$PIRA_LIFECYCLE_DESKTOP" > "$PIRA_LIFECYCLE_LOG" 2>&1
      window=""
      for ((n=0; n<60; n++)); do
        window=$(xdotool search --onlyvisible --name "^Pira$" 2>/dev/null | head -1 || true)
        [[ -z "$window" ]] || break
        sleep .2
      done
      [[ -n "$window" ]]
      pid=$(xdotool getwindowpid "$window")
      trap "kill $pid 2>/dev/null || true" EXIT
      [[ $(readlink -f "/proc/$pid/exe") == "/usr/bin/pira-desktop" ]]
      sleep .5
      kill -0 "$pid"
      if grep -E "could not load bundled fonts|panicked" "$PIRA_LIFECYCLE_LOG"; then exit 1; fi
    ' || {
      for log in "$fixture/xvfb.log" "$PIRA_LIFECYCLE_LOG"; do
        if [[ -f "$log" ]]; then cat "$log" >&2; fi
      done
      exit 1
    }
    printf '%s\n' 'The installed desktop entry launched /usr/bin/pira-desktop as an unprivileged user.'
    ;;
  purge)
    disposable_root
    installed || fail 'No installed Pira package to purge.'
    apt-get -y purge pira
    state=$(dpkg-query -W -f='${db:Status-Status}' pira 2>/dev/null || true)
    [[ -z "$state" || "$state" == not-installed ]] || fail "Unexpected package state after purge: $state"
    for path in /usr/bin/pira /usr/bin/pira-desktop "$desktop" "$icon"; do
      [[ ! -e "$path" && ! -L "$path" ]] || fail "Purge left $path behind."
    done
    ;;
  retained)
    fixture_env "$@"
    (cd "$HOME" && sha256sum --strict --check "$fixture/preferences.sha256")
    ;;
  *) fail "Unknown lifecycle phase: $phase" ;;
esac
