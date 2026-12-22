#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
script=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
root=$(cd -- "$script/../.." && pwd)
phase=${1:?supply a lifecycle phase}
shift

fail() { printf '%s\n' "$*" >&2; exit 1; }
installed() {
  [[ $(dpkg-query -W -f='${db:Status-Status}' pira 2>/dev/null || true) == installed ]]
}
disposable_root() {
  [[ ${PIRA_TEST_DISPOSABLE:-} == 1 && $EUID == 0 &&
     ( -f /.dockerenv || -f /run/.containerenv ) ]] ||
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

# This entry point expects a trusted unsigned build bundle, not a download
# from an unverified source. Stage before verification; never hand APT the
# original paths after validating different bytes.
prepare_candidate() {
  local directory=$1 commit=$2 version arch base name
  [[ "$commit" =~ ^[0-9a-f]{40}$ ]] || fail 'Expected a full commit SHA.'
  version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\([^"]*\)"$/\1/p' "$root/Cargo.toml")
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+$ ]] || fail 'Expected an alpha workspace version.'
  arch=$(dpkg --print-architecture)
  case "$arch" in amd64|arm64) ;; *) fail "Unsupported machine architecture: $arch" ;; esac
  base="pira-$version-linux-$arch"
  work=$(mktemp -d -- /tmp/pira-install.XXXXXX)
  trap 'rm -rf -- "$work"' EXIT
  (
    cd -- "$directory"
    shopt -s dotglob nullglob
    entries=(*)
    [[ ${#entries[@]} == 5 ]] || fail 'Expected exactly five bundle files.'
    for name in "$base.deb" "$base.tar.gz" BUILD-INFO.txt Pira-Source.tar.zst SHA256SUMS; do
      [[ ! -L "$name" && -f "$name" && -s "$name" ]] || fail "Expected a nonempty regular file: $name"
      [[ $(stat -c '%s' -- "$name") -le 1073741824 ]] || fail "Bundle file exceeds rehearsed size limit: $name"
      cp --no-dereference --reflink=never -- "$name" "$work/$name"
    done
  )
  bash "$script/verify-linux-inventory.sh" "$work" "$commit"
  package="$work/$base.deb"
  deb_version=${version/-alpha./~alpha.}
  python3 "$root/scripts/release/deb_control.py" "$package"
  [[ $(dpkg-deb --field "$package" Architecture) == "$arch" &&
     $(dpkg-deb --field "$package" Version) == "$deb_version" ]] ||
    fail 'Debian package does not match the reviewed architecture and workspace version.'
  python3 "$script/verify-linux-payload.py" "$package" "$work/$base.tar.gz"
  chmod 0600 "$work"/*
  printf '%s\n' 'Reviewed the unsigned Debian package and portable payload without installing.'
}

desktop=/usr/share/applications/io.github.sudosz.pira.desktop
icon=/usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg
case "$phase" in
  accept)
    disposable_root
    [[ $# == 2 ]] || fail 'Usage: verify-linux-install.sh accept BUNDLE COMMIT'
    [[ $(dpkg --print-architecture) == amd64 ]] ||
      fail 'The clean Ubuntu acceptance rehearsal is scoped to amd64.'
    # Only a private synthetic home is writable by the desktop test user.
    # Each child phase keeps its own privilege/container guard.
    fixture=$(mktemp -d -- /tmp/pira-apt-fixture.XXXXXX)
    trap 'rm -rf -- "$fixture"' EXIT
    chown nobody:nogroup "$fixture"
    runuser -u nobody -- bash "$script/verify-linux-install.sh" prepare "$fixture"
    bash "$script/verify-linux-install.sh" install "$@"
    runuser -u nobody -- bash "$script/verify-linux-install.sh" cli "$fixture"
    apt-get install -y --no-install-recommends xvfb xauth xdotool desktop-file-utils libglib2.0-bin
    bash "$script/verify-linux-install.sh" prepare-x11
    runuser -u nobody -- bash "$script/verify-linux-install.sh" desktop "$fixture"
    bash "$script/verify-linux-install.sh" purge
    runuser -u nobody -- bash "$script/verify-linux-install.sh" retained "$fixture"
    printf '%s\n' 'Ubuntu amd64 installed the exact unsigned .deb with APT, launched Pira as non-root, and purged it while preserving synthetic preferences.'
    ;;
  prepare|prepare-system)
    [[ $# == 1 ]] || fail 'Supply exactly one empty synthetic fixture directory.'
    fixture_env "$@"
    [[ ! -e "$HOME" ]] || fail 'Refusing to overwrite an existing user home.'
    mkdir -p "$XDG_CONFIG_HOME/pira" "$fixture/scan"
    install -d -m 0700 "$XDG_RUNTIME_DIR"
    if [[ "$phase" == prepare-system ]]; then
      printf '{"theme_mode":"system","motion":false}\n' > "$XDG_CONFIG_HOME/pira/appearance.json"
    else
      printf '{"dark":false,"motion":false}\n' > "$XDG_CONFIG_HOME/pira/appearance.json"
    fi
    printf 'fixture' > "$fixture/scan/report.txt"
    (cd "$HOME" && sha256sum .config/pira/appearance.json) > "$fixture/preferences.sha256"
    ;;
  review|install)
    [[ "$phase" != install ]] || disposable_root
    [[ $# == 2 ]] || fail 'Usage: verify-linux-install.sh review|install BUNDLE COMMIT'
    prepare_candidate "$1" "$2"
    [[ "$phase" != review ]] || exit 0
    if installed || [[ -e /usr/bin/pira || -e /usr/bin/pira-desktop || -e "$desktop" || -e "$icon" ]]; then
      fail 'The disposable environment already contains Pira.'
    fi
    # Use APT's normal dependency/recommendation resolver. No test-only GUI
    # packages are installed before checking the resolved runtime and CLI.
    apt-get update
    # APT's _apt account needs read access to the already verified .deb,
    # but no non-root user can write it or its parent directories.
    chmod 0711 "$work"
    chmod 0644 "$package"
    apt-get -y --no-remove install "$package"
    installed || fail 'APT did not install the Pira package.'
    [[ $(dpkg-query -W -f='${Version}' pira) == "$deb_version" ]] ||
      fail 'APT installed a different Pira version.'
    for path in /usr/bin/pira /usr/bin/pira-desktop "$desktop" "$icon"; do
      [[ -f "$path" && ! -L "$path" ]] || fail "Missing installed file: $path"
      dpkg-query -S "$path" | grep -Fx "pira: $path"
    done
    python3 "$script/verify-linux-installed-payload.py" "$package" /
    for binary in /usr/bin/pira /usr/bin/pira-desktop; do
      dependencies=$(ldd "$binary")
      printf '%s\n' "$dependencies"
      if grep -Fq 'not found' <<<"$dependencies"; then fail "Unresolved runtime dependency for $binary"; fi
    done
    ;;
  cli|cli-baseline)
    fixture_env "$@"
    /usr/bin/pira --version
    /usr/bin/pira scan "$fixture/scan" > "$fixture/installed-scan.json"
    grep -Eq '"logical_bytes"[[:space:]]*:[[:space:]]*7([,[:space:]]|$)' "$fixture/installed-scan.json"
    grep -Eq '"truncated"[[:space:]]*:[[:space:]]*false([,[:space:]]|$)' "$fixture/installed-scan.json"
    grep -Eq '"error_count"[[:space:]]*:[[:space:]]*0([,[:space:]]|$)' "$fixture/installed-scan.json"
    # Only the installed candidate is held to today's transfer contract.
    if [[ "$phase" == cli ]]; then
      TMPDIR="$fixture" python3 "$script/smoke-portable-cli-transfer.py" /usr/bin/pira
    fi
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
