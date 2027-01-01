#!/usr/bin/env bash
# Pira alpha one-command installer for Linux x86_64 and macOS.
# Verifies the pinned signed release manifest and exact asset bytes, then stages
# a user-local installation without sudo, package managers, or OS trust bypass.
set -euo pipefail
export LC_ALL=C
umask 022

version=0.1.0-alpha.4
commit=d330c13828fecb23badfb53c9edabbecf35c2b2b
release_url=https://github.com/sudosz/pira/releases/download
expected_release_manifest_sha=78bf0875af9791e443c5ad89df61faf541c9bbbdcb68fb196f60c9618ae54adf
expected_manifest_sha=7f1e71422600187ad8bdee4395b4be237f111719148eb59860d83a00fbe9af71
expected_pubkey_sha=b2d5194909e30a5709bf0a77793c111049d7775ca3b173cb1fc5c80601812705
linux_asset=pira-$version-linux-amd64.tar.gz
linux_sha=3d99f767005060dcf0602fc7437ccaf6edec6f16d01055c361c53b6c95b70134
mac_arm_asset=Pira-macOS-arm64-release.tar.gz
mac_arm_sha=99cc1111664b6519f40b8f6138949405a6d683c5c17eb6e78a06b408a03db5c9
mac_x86_asset=Pira-macOS-x86_64-release.tar.gz
mac_x86_sha=43117ba4a87c95e8fca927e09cef1d9955226cbb3f160c48146b2ae42f42b12a
linux_desktop_rel=usr/share/applications/io.github.sudosz.pira.desktop
linux_desktop_base_sha=bb268a809005599d2a94e0ff5a4d5d4e9d98519449e1e6d94d1691e55618c3ba
linux_icon_rel=usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg
linux_icon_sha=07ee8ef2f88d0116db7725625866335f4e48beebd53c1c6b8a7279c5dcde638a

review=0
rollback=0
target=
asset=
asset_sha=
platform=
mac_arch=
base_url=$release_url
allowed_proto=https
test_mode=0
work=
stage=
root=
bin_dir=
app_link=
root_created=0
created_version_dir=
installed_version=
installed_current_target=
distro_id=
distro_name=
downloader=
rollback_needed=0
old_current_target=
old_previous_target=
backup_file=
asset_backup_file=
asset_backup_counter=0
asset_rollback_needed=0
legacy_roots=
app_data_paths=
marker_name=.pira-install-v2
files_manifest_name=.pira-install-files-v1
legacy_marker_name=.pira-install-v1

usage() {
  cat <<'EOF'
Pira alpha installer (user-local; no sudo)

Usage: install.sh [--alpha] [--review] [--rollback]

  --alpha      Accepted for compatibility; this script installs the pinned alpha.
  --review     Download, verify and inspect the archive; install nothing.
  --rollback   Switch to the previously installed version without network access.
EOF
}

fail() { printf 'Pira installer: %s\n' "$*" >&2; exit 1; }
say() { printf '%s\n' "$*"; }

parse_args() {
  local arg
  for arg in "$@"; do
    case "$arg" in
      --alpha) ;;
      --review) review=1 ;;
      --rollback) rollback=1 ;;
      -h|--help) usage; exit 0 ;;
      *) fail "unknown option: $arg (try --help)" ;;
    esac
  done
  if [[ $review == 1 && $rollback == 1 ]]; then
    fail '--review and --rollback cannot be combined.'
  fi
}

configure_test_mode() {
  if [[ ${PIRA_INSTALL_TEST:-} == 1 && ${PIRA_RELEASE_BASE_URL:-} =~ ^http://127\.0\.0\.1:[0-9]+$ ]]; then
    test_mode=1
    base_url=${PIRA_RELEASE_BASE_URL%/}
    allowed_proto=http,https
    expected_release_manifest_sha=${PIRA_TEST_RELEASE_MANIFEST_SHA256:-$expected_release_manifest_sha}
    expected_manifest_sha=${PIRA_TEST_MANIFEST_SHA256:-$expected_manifest_sha}
    expected_pubkey_sha=${PIRA_TEST_PUBKEY_SHA256:-$expected_pubkey_sha}
    linux_sha=${PIRA_TEST_LINUX_SHA256:-$linux_sha}
    mac_arm_sha=${PIRA_TEST_MAC_ARM64_SHA256:-$mac_arm_sha}
    mac_x86_sha=${PIRA_TEST_MAC_X86_64_SHA256:-$mac_x86_sha}
  fi
}

detect_platform() {
  local uname_s uname_m native_arm64
  uname_s=$(uname -s 2>/dev/null || true)
  uname_m=$(uname -m 2>/dev/null || true)
  if [[ $test_mode == 1 ]]; then
    uname_s=${PIRA_TEST_UNAME_S:-$uname_s}
    uname_m=${PIRA_TEST_UNAME_M:-$uname_m}
  fi
  case "$uname_s" in
    Linux)
      case "$uname_m" in
        x86_64|amd64)
          platform=linux-amd64
          target=Linux
          asset=$linux_asset
          asset_sha=$linux_sha
          ;;
        *)
          fail "unsupported Linux architecture: $uname_m. Pira $version publishes linux-amd64 only."
          ;;
      esac
      ;;
    Darwin)
      native_arm64=0
      if [[ $test_mode == 0 ]] && command -v sysctl >/dev/null 2>&1; then
        if [[ $(sysctl -n hw.optional.arm64 2>/dev/null || true) == 1 ]]; then
          native_arm64=1
        fi
      fi
      if [[ $native_arm64 == 1 ]]; then
        uname_m=arm64
      fi
      case "$uname_m" in
        arm64|aarch64)
          mac_arch=arm64
          platform=macos-arm64
          target=Darwin
          asset=$mac_arm_asset
          asset_sha=$mac_arm_sha
          ;;
        x86_64|amd64)
          mac_arch=x86_64
          platform=macos-x86_64
          target=Darwin
          asset=$mac_x86_asset
          asset_sha=$mac_x86_sha
          ;;
        *)
          fail "unsupported macOS architecture: $uname_m. Pira $version publishes macOS arm64 and x86_64 only."
          ;;
      esac
      ;;
    MINGW*|MSYS*|CYGWIN*)
      fail 'use the PowerShell installer on Windows: iwr -useb https://raw.githubusercontent.com/sudosz/pira/main/install.ps1 | iex'
      ;;
    *)
      fail "unsupported operating system: $uname_s. Pira $version publishes Linux x86_64, macOS Intel/Apple Silicon and Windows x64 builds."
      ;;
  esac
}

stat_owner() {
  local path=$1 owner
  if owner=$(stat -c '%u' -- "$path" 2>/dev/null); then
    :
  elif owner=$(stat -f '%u' "$path" 2>/dev/null); then
    :
  else
    fail "cannot read ownership for $path"
  fi
  [[ $owner =~ ^[0-9]+$ ]] || fail "cannot parse ownership for $path"
  printf '%s\n' "$owner"
}

canonicalize_path() {
  local raw=$1 part norm="" probe suffix="" resolved out old_ifs
  [[ -n $raw && $raw == /* ]] || fail "path must be absolute: ${raw:-<empty>}"
  [[ $raw != *$'\n'* && $raw != *$'\t'* ]] || fail "path contains control characters: $raw"
  case "/$raw/" in
    */../*) fail "path traversal is not allowed: $raw" ;;
  esac
  old_ifs=$IFS
  IFS=/
  for part in $raw; do
    IFS=$old_ifs
    case "$part" in
      ''|.) ;;
      ..) fail "path traversal is not allowed: $raw" ;;
      *) norm="$norm/$part" ;;
    esac
    IFS=/
  done
  IFS=$old_ifs
  [[ -n $norm ]] || fail 'filesystem root / is not a safe user-local path.'
  probe=$norm
  while [[ ! -e $probe && ! -L $probe && $probe != / ]]; do
    suffix="/$(basename "$probe")$suffix"
    probe=$(dirname "$probe")
  done
  if [[ -e $probe || -L $probe ]]; then
    resolved=$(cd -P -- "$probe" 2>/dev/null && pwd -P) || fail "cannot resolve path: $raw"
  else
    resolved=/
  fi
  if [[ $resolved == / ]]; then
    out="/${suffix#/}"
  else
    out="$resolved$suffix"
  fi
  [[ -n $out && $out != / ]] || fail 'filesystem root / is not a safe user-local path.'
  [[ $out != *$'\n'* && $out != *$'\t'* ]] || fail "resolved path contains control characters: $raw"
  printf '%s\n' "$out"
}

check_owned_existing_ancestor() {
  local path=$1 label=$2 probe=$1
  while [[ ! -e $probe && ! -L $probe && $probe != / ]]; do
    probe=$(dirname "$probe")
  done
  [[ ! -L $probe && -d $probe ]] || fail "$label has an unsafe or non-directory ancestor: $path"
  [[ $(stat_owner "$probe") == $(id -u) ]] || fail "$label is not user-owned: $path"
}

resolve_user_dir() {
  local raw=$1 label=$2 resolved
  [[ $raw == /* ]] || fail "$label must be an absolute path: $raw"
  [[ ! -L $raw ]] || fail "$label must not be a symbolic link: $raw"
  resolved=$(canonicalize_path "$raw")
  [[ $resolved != / && $resolved == "$HOME"/* ]] || fail "$label must be inside HOME: $resolved"
  check_owned_existing_ancestor "$resolved" "$label"
  printf '%s\n' "$resolved"
}

assert_no_overlap() {
  local a=$1 b=$2 label=$3
  if [[ $a == "$b" || $a == "$b"/* || $b == "$a"/* ]]; then
    fail "$label overlap: $a and $b"
  fi
}

assert_not_app_data() {
  local path=$1 label=$2 item
  while IFS= read -r item; do
    [[ -n $item ]] || continue
    if [[ $path == "$item" || $path == "$item"/* || $item == "$path"/* ]]; then
      fail "$label overlaps Pira app data ($item): $path"
    fi
  done <<EOF
$app_data_paths
EOF
}

configure_paths() {
  local raw_home data_home raw_data_home raw_config_home raw_cache_home raw_state_home
  local raw_root raw_bin config_home cache_home state_home
  local raw_applications raw_icons raw_app_parent
  [[ $(id -u) == 0 ]] && fail 'refusing to run as root; run as your normal user without sudo.'
  raw_home=${HOME:-}
  [[ -n $raw_home && $raw_home == /* && $raw_home != *$'\n'* ]] || fail 'HOME must be an absolute path.'
  HOME=$(canonicalize_path "$raw_home")
  [[ $HOME != / && -d $HOME ]] || fail "HOME is not a safe user directory: $HOME"
  [[ $(stat_owner "$HOME") == $(id -u) ]] || fail "HOME is not owned by the current user: $HOME"

  if [[ $target == Linux ]]; then
    raw_data_home=${XDG_DATA_HOME:-$HOME/.local/share}
    data_home=$(resolve_user_dir "$raw_data_home" 'XDG_DATA_HOME')
    raw_config_home=${XDG_CONFIG_HOME:-$HOME/.config}
    config_home=$(resolve_user_dir "$raw_config_home" 'XDG_CONFIG_HOME')
    raw_cache_home=${XDG_CACHE_HOME:-$HOME/.cache}
    cache_home=$(resolve_user_dir "$raw_cache_home" 'XDG_CACHE_HOME')
    raw_state_home=${XDG_STATE_HOME:-$HOME/.local/state}
    state_home=$(resolve_user_dir "$raw_state_home" 'XDG_STATE_HOME')
    app_data_paths="$data_home/pira
$config_home/pira
$cache_home/pira
$state_home/pira
$HOME/.local/share/pira
$HOME/.config/pira"
    legacy_roots="$data_home/pira
$HOME/.local/share/pira"

    raw_root=${PIRA_INSTALL_ROOT:-$HOME/.local/opt/pira}
    root=$(resolve_user_dir "$raw_root" 'install root')
    assert_not_app_data "$root" 'install root'
    raw_bin=${PIRA_BIN_DIR:-$HOME/.local/bin}
    bin_dir=$(resolve_user_dir "$raw_bin" 'bin directory')
    assert_not_app_data "$bin_dir" 'bin directory'
    raw_applications=$data_home/applications
    applications_dir=$(resolve_user_dir "$raw_applications" 'applications directory')
    assert_not_app_data "$applications_dir" 'applications directory'
    raw_icons=$data_home/icons/hicolor/scalable/apps
    icons_dir=$(resolve_user_dir "$raw_icons" 'icon directory')
    assert_not_app_data "$icons_dir" 'icon directory'
    assert_no_overlap "$root" "$bin_dir" 'install root and bin directory'
    assert_no_overlap "$root" "$applications_dir" 'install root and applications directory'
    assert_no_overlap "$root" "$icons_dir" 'install root and icon directory'
  else
    app_data_paths="$HOME/Library/Application Support/Pira
$HOME/Library/Application Support/pira
$HOME/Library/Caches/Pira
$HOME/Library/Caches/pira"
    legacy_roots="$HOME/Library/Application Support/Pira
$HOME/Library/Application Support/pira"
    raw_root=${PIRA_INSTALL_ROOT:-$HOME/.local/opt/pira}
    root=$(resolve_user_dir "$raw_root" 'install root')
    assert_not_app_data "$root" 'install root'
    raw_bin=${PIRA_BIN_DIR:-$HOME/.local/bin}
    bin_dir=$(resolve_user_dir "$raw_bin" 'bin directory')
    assert_not_app_data "$bin_dir" 'bin directory'
    raw_app_parent=$HOME/Applications
    [[ ! -L $raw_app_parent ]] || fail "applications directory must not be a symbolic link: $raw_app_parent"
    app_parent=$(resolve_user_dir "$raw_app_parent" 'applications directory')
    app_link=$app_parent/Pira.app
    assert_not_app_data "$app_parent" 'applications directory'
    assert_no_overlap "$root" "$bin_dir" 'install root and bin directory'
    assert_no_overlap "$root" "$app_link" 'install root and application link'
  fi
  if [[ -e $root && ( ! -d $root || -L $root ) ]]; then
    fail "install root must be a plain user directory: $root"
  fi
  if [[ -L $bin_dir ]]; then
    fail "bin directory must not be a symbolic link: $bin_dir"
  fi
}

sha256_of() {
  local file=$1 digest
  if command -v sha256sum >/dev/null 2>&1; then
    digest=$(sha256sum -- "$file" | awk '{print $1}')
  elif command -v shasum >/dev/null 2>&1; then
    digest=$(shasum -a 256 "$file" | awk '{print $1}')
  elif command -v openssl >/dev/null 2>&1; then
    digest=$(openssl dgst -sha256 "$file" | awk '{print $NF}')
  else
    fail 'sha256sum, shasum or openssl is required.'
  fi
  [[ $digest =~ ^[0-9a-f]{64}$ ]] || fail "could not compute SHA-256 for $file"
  printf '%s\n' "$digest"
}

check_sha256() {
  local file=$1 expected=$2 label=$3 actual
  actual=$(sha256_of "$file")
  [[ $actual == "$expected" ]] || fail "SHA-256 mismatch for $label (expected $expected, got $actual)."
}

require_tools() {
  command -v tar >/dev/null 2>&1 || fail 'tar is required.'
  command -v uname >/dev/null 2>&1 || fail 'uname is required.'
  if [[ $review == 0 ]]; then
    if [[ $target == Linux ]]; then
      command -v ldd >/dev/null 2>&1 || fail 'ldd is required to check Linux runtime dependencies.'
    fi
  fi
  if command -v curl >/dev/null 2>&1; then
    downloader=curl
  elif command -v wget >/dev/null 2>&1; then
    downloader=wget
  else
    fail 'curl or wget is required to download Pira.'
  fi
  if [[ $review == 1 && $rollback == 0 ]]; then
    : # review still needs the downloader for the verified archive
  fi
}

download() {
  local url=$1 dest=$2
  if [[ $downloader == curl ]]; then
    curl -fsSL --proto "=$allowed_proto" --proto-redir "=$allowed_proto" \
      --connect-timeout 15 --max-time 240 --retry 2 --retry-delay 1 \
      --max-redirs 5 --max-filesize 268435456 -o "$dest" "$url"
  else
    if [[ $allowed_proto == https ]]; then
      if ! wget --help 2>&1 | grep -q -- '--https-only'; then
        fail 'curl is required because this wget cannot enforce HTTPS-only downloads.'
      fi
      wget -q --https-only --timeout=240 --tries=2 -O "$dest" "$url"
    else
      wget -q --timeout=240 --tries=2 -O "$dest" "$url"
    fi
  fi
}

read_os_release() {
  distro_id=
  distro_name=
  if [[ $test_mode == 1 ]]; then
    distro_id=${PIRA_TEST_DISTRO_ID:-}
    distro_name=${PIRA_TEST_DISTRO_NAME:-}
  fi
  if [[ -z $distro_id && -r /etc/os-release ]]; then
    local key value
    while IFS='=' read -r key value; do
      value=${value%\"}
      value=${value#\"}
      case "$key" in
        ID) distro_id=$value ;;
        PRETTY_NAME) distro_name=$value ;;
      esac
    done < /etc/os-release
  fi
  [[ -n $distro_id ]] || distro_id=unknown
  [[ -n $distro_name ]] || distro_name=$distro_id
}

dependency_hint() {
  read_os_release
  case "$distro_id" in
    arch|archarm|manjaro|endeavouros)
      printf '%s\n' '  Arch: sudo pacman -S --needed libxcb libxkbcommon libxkbcommon-x11' >&2
      ;;
    fedora|rhel|centos|rocky|almalinux|ol)
      printf '%s\n' '  Fedora: sudo dnf install libxcb libxkbcommon libxkbcommon-x11' >&2
      ;;
    debian|ubuntu|linuxmint|pop)
      printf '%s\n' '  Debian/Ubuntu: sudo apt-get install libxcb1 libxkbcommon0 libxkbcommon-x11-0' >&2
      ;;
    *)
      printf '%s\n' '  Install libxcb, libxkbcommon and libxkbcommon-x11 with your distribution package manager.' >&2
      ;;
  esac
}

check_linux_glibc() {
  local host_glibc major minor
  if [[ $test_mode == 1 && -n ${PIRA_TEST_GLIBC_VERSION:-} ]]; then
    host_glibc=$PIRA_TEST_GLIBC_VERSION
  else
    if ! command -v getconf >/dev/null 2>&1; then
      fail 'getconf is required to check the Linux glibc version.'
    fi
    host_glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}' || true)
  fi
  [[ -n $host_glibc ]] ||
    fail "Pira $version requires glibc 2.39 or newer; musl/Alpine and other non-glibc systems are not supported."
  [[ $host_glibc =~ ^([0-9]+)\.([0-9]+) ]] ||
    fail "could not parse glibc version: $host_glibc"
  major=${BASH_REMATCH[1]}
  minor=${BASH_REMATCH[2]}
  if (( major < 2 || (major == 2 && minor < 39) )); then
    fail "Pira $version requires glibc 2.39 or newer; this system has glibc $host_glibc. Debian 12, Ubuntu 22.04 and older releases are not supported."
  fi
}

verify_release_metadata() {
  local meta=$work/meta
  mkdir -p "$meta"
  chmod 700 "$meta"
  download "$base_url/v$version/release-manifest.json" "$meta/release-manifest.json"
  check_sha256 "$meta/release-manifest.json" "$expected_release_manifest_sha" 'release-manifest.json'
  download "$base_url/v$version/release-manifest.sig" "$meta/release-manifest.sig"
  download "$base_url/v$version/pira-release-ed25519.der" "$meta/pira-release-ed25519.der"
  check_sha256 "$meta/pira-release-ed25519.der" "$expected_pubkey_sha" 'release public key'
  download "$base_url/v$version/manifest.json" "$meta/manifest.json"
  check_sha256 "$meta/manifest.json" "$expected_manifest_sha" 'Linux release manifest'
  grep -Eq '"version"[[:space:]]*:[[:space:]]*"'"$version"'"' "$meta/release-manifest.json" ||
    fail 'signed release manifest version differs.'
  grep -Eq '"commit"[[:space:]]*:[[:space:]]*"'"$commit"'"' "$meta/release-manifest.json" ||
    fail 'signed release manifest commit differs.'
  grep -Eq '"release_asset"[[:space:]]*:[[:space:]]*"'"$asset"'"' "$meta/release-manifest.json" ||
    fail 'signed release manifest does not list the expected asset.'
  grep -Eq '"sha256"[[:space:]]*:[[:space:]]*"'"$asset_sha"'"' "$meta/release-manifest.json" ||
    fail 'signed release manifest digest differs for the expected asset.'

  if command -v openssl >/dev/null 2>&1; then
    local help
    help=$(openssl pkeyutl -help 2>&1 || true)
    if printf '%s\n' "$help" | grep -q -- '-rawin'; then
      openssl pkey -pubin -inform DER -in "$meta/pira-release-ed25519.der" \
        -out "$meta/pira-release-ed25519.pem" >/dev/null 2>&1 ||
        fail 'could not parse the release public key.'
      openssl pkeyutl -verify -pubin -inkey "$meta/pira-release-ed25519.pem" \
        -rawin -in "$meta/release-manifest.json" \
        -sigfile "$meta/release-manifest.sig" >/dev/null 2>&1 ||
        fail 'Ed25519 release manifest signature verification failed.'
      say 'Verified Ed25519 release manifest signature and pinned SHA-256 digests.'
    else
      say 'Note: this OpenSSL cannot verify Ed25519 raw signatures; verified pinned manifest SHA-256 digests instead.'
    fi
  else
    say 'Note: openssl not found; verified pinned manifest SHA-256 digests instead.'
  fi
}

validate_archive_members() {
  local archive=$1 listing types line
  listing=$work/archive-entries.txt
  tar -tzf "$archive" > "$listing" || fail 'could not list the release archive.'
  [[ -s $listing ]] || fail 'release archive is empty.'
  while IFS= read -r line; do
    [[ -n $line ]] || fail 'release archive contains an empty member name.'
    case "$line" in
      /*|..|../*|*/..|*/../*|*//*|./*|*/. )
        fail "unsafe path in release archive: $line"
        ;;
    esac
    [[ $line =~ ^[A-Za-z0-9._+/-]+$ ]] || fail "unexpected characters in archive member: $line"
  done < "$listing"
  types=$work/archive-types.txt
  tar -tvzf "$archive" > "$types" || fail 'could not inspect release archive types.'
  while IFS= read -r line; do
    case "$line" in
      -*|d*) ;;
      *) fail "release archive contains a link or special file: $line" ;;
    esac
  done < "$types"
}

check_regular_file() {
  local file=$1 label=$2
  [[ -f $file && ! -L $file && -s $file ]] || fail "missing or unsafe $label in release archive."
}

verify_linux_layout() {
  local extract=$1 name icon_sha desktop_sha
  [[ -d $extract/usr/bin && -d $extract/usr/share ]] || fail 'unexpected Linux archive layout.'
  for name in usr/bin/pira usr/bin/pira-desktop; do
    check_regular_file "$extract/$name" "$name"
    [[ -x $extract/$name ]] || fail "release binary is not executable: $name"
  done
  for name in "$linux_desktop_rel" "$linux_icon_rel" \
    usr/share/doc/pira/LICENSE usr/share/doc/pira/README.md; do
    check_regular_file "$extract/$name" "$name"
  done
  icon_sha=$(sha256_of "$extract/$linux_icon_rel")
  [[ $icon_sha == "$linux_icon_sha" ]] || fail 'Linux archive icon differs from the reviewed Alpha.4 SVG.'
  desktop_sha=$(sha256_of "$extract/$linux_desktop_rel")
  [[ $desktop_sha == "$linux_desktop_base_sha" ]] || fail 'Linux archive desktop entry differs from the reviewed Alpha.4 template.'
  [[ -z $(find "$extract" -type l -print -quit 2>/dev/null) ]] || fail 'release archive extracted unexpected symbolic links.'
}

verify_linux_runtime() {
  local extract=$1 bin output
  for name in pira pira-desktop; do
    bin=$extract/usr/bin/$name
    output=$(ldd "$bin" 2>&1 || true)
    if printf '%s\n' "$output" | grep -Eq 'not found|version .*not found'; then
      dependency_hint
      fail "missing runtime library for $name. Install the packages above and rerun; nothing was installed."
    fi
  done
  if ! output=$("$extract/usr/bin/pira" --version 2>&1); then
    dependency_hint
    fail "Pira CLI failed to start on this system: $output"
  fi
  [[ $output == *"$version"* ]] || fail "unexpected Pira CLI version output: $output"
}

desktop_exec_value() {
  local value=$root/current/usr/bin/pira-desktop
  value=${value//\\/\\\\}
  value=${value//\"/\\\"}
  value=${value//%/%%}
  printf '"%s"' "$value"
}

render_linux_desktop_entry() {
  local source=$1 dest=$2 line saw_exec=0 saw_icon=0 exec_quoted icon_path
  exec_quoted=$(desktop_exec_value)
  icon_path="$icons_dir/io.github.sudosz.pira.svg"
  while IFS= read -r line || [[ -n $line ]]; do
    case "$line" in
      Exec=*) printf 'Exec=%s\n' "$exec_quoted"; saw_exec=1 ;;
      Icon=*) printf 'Icon=%s\n' "$icon_path"; saw_icon=1 ;;
      StartupWMClass=*) ;;
      *) printf '%s\n' "$line" ;;
    esac
  done < "$source" > "$dest"
  [[ $saw_exec == 1 && $saw_icon == 1 ]] || fail 'Linux desktop entry is missing Exec or Icon.'
  printf 'StartupWMClass=io.github.sudosz.pira\n' >> "$dest"
}

prepare_linux_stage() {
  local archive=$1 extract=$2 line tmp_desktop desktop_rel
  local top="pira-$version-linux-amd64"
  validate_archive_members "$archive"
  while IFS= read -r line; do
    case "$line" in
      "$top"|"$top"/*) ;;
      *) fail "unexpected Linux archive member outside $top: $line" ;;
    esac
  done < "$work/archive-entries.txt"
  mkdir -p "$extract"
  tar --strip-components=1 -xzf "$archive" -C "$extract" || fail 'could not extract the verified Linux archive.'
  verify_linux_layout "$extract"
  desktop_rel=$linux_desktop_rel
  tmp_desktop="$extract/$desktop_rel.tmp.$$"
  render_linux_desktop_entry "$extract/$desktop_rel" "$tmp_desktop"
  chmod 644 "$tmp_desktop"
  mv -f "$tmp_desktop" "$extract/$desktop_rel"
  printf '%s\n' "$extract"
}

macho_arch() {
  local bin=$1 header
  header=$(od -An -tx1 -N8 "$bin" 2>/dev/null | tr -d ' \n' || true)
  case "$header" in
    cffaedfe07000001) printf '%s\n' x86_64 ;;
    cffaedfe0c000001) printf '%s\n' arm64 ;;
    cffaedfe07000001*) printf '%s\n' x86_64 ;;
    cffaedfe0c000001*) printf '%s\n' arm64 ;;
    *) printf '%s\n' unknown ;;
  esac
}

verify_macos_metadata() {
  local extract=$1 info=$1/BUILD-INFO.json name actual
  [[ -f $info && ! -L $info ]] || fail 'BUILD-INFO.json is missing from the macOS archive.'
  grep -Eq '"commit"[[:space:]]*:[[:space:]]*"'"$commit"'"' "$info" || fail 'macOS BUILD-INFO commit differs.'
  grep -Eq '"arch"[[:space:]]*:[[:space:]]*"'"$mac_arch"'"' "$info" || fail 'macOS BUILD-INFO architecture differs.'
  grep -Eq '"profile"[[:space:]]*:[[:space:]]*"release"' "$info" || fail 'macOS BUILD-INFO profile differs.'
  grep -Eq '"version"[[:space:]]*:[[:space:]]*"'"$version"'"' "$info" || fail 'macOS BUILD-INFO version differs.'
  for name in \
    BUILD-INFO.json \
    Pira.app/Contents/Info.plist \
    Pira.app/Contents/MacOS/pira-desktop \
    notices/LICENSE notices/README.md pira; do
    check_regular_file "$extract/$name" "$name"
  done
  grep -Fq 'io.github.sudosz.pira' "$extract/Pira.app/Contents/Info.plist" || fail 'macOS bundle identifier differs.'
  [[ -x $extract/Pira.app/Contents/MacOS/pira-desktop && -x $extract/pira ]] ||
    fail 'macOS release executables are not executable.'
  for name in Pira.app/Contents/MacOS/pira-desktop pira; do
    actual=$(macho_arch "$extract/$name")
    [[ $actual == "$mac_arch" ]] ||
      fail "macOS executable $name has architecture $actual, expected $mac_arch."
  done
  [[ -z $(find "$extract" -type l -print -quit 2>/dev/null) ]] || fail 'macOS archive extracted unexpected symbolic links.'
}

prepare_work() {
  work=$(mktemp -d "${TMPDIR:-/tmp}/pira-install.XXXXXX")
  chmod 700 "$work"
  backup_file=$work/link-backups.txt
  : > "$backup_file"
  asset_backup_file=$work/asset-backups.txt
  : > "$asset_backup_file"
}

on_exit() {
  local status=$?
  trap - EXIT
  if [[ $rollback_needed == 1 ]]; then
    rollback_activation || true
  fi
  if [[ $asset_rollback_needed == 1 ]]; then
    rollback_assets || true
  fi
  if [[ -n ${stage:-} && -d $stage ]]; then
    rm -rf -- "$stage" || true
  fi
  if [[ -n ${work:-} && -d $work ]]; then
    rm -rf -- "$work" || true
  fi
  if [[ $root_created == 1 ]]; then
    cleanup_empty_root || true
  fi
  exit "$status"
}

cleanup_empty_root() {
  if [[ -n ${root:-} && -d $root && ! -L $root ]]; then
    if [[ -d $root/versions && ! -L $root/versions && -z $(find "$root/versions" -mindepth 1 -maxdepth 1 -print -quit 2>/dev/null || true) ]]; then
      rmdir -- "$root/versions" 2>/dev/null || true
    fi
    if [[ -z $(find "$root" -mindepth 1 -maxdepth 1 -print -quit 2>/dev/null || true) ]]; then
      rmdir -- "$root" 2>/dev/null || true
    fi
  fi
}

read_installed_state() {
  installed_version=
  installed_current_target=
  if [[ ! -e $root && ! -L $root ]]; then
    return 0
  fi
  [[ -d $root && ! -L $root ]] || fail "install root is not a plain directory: $root"
  if [[ ! -e $root/current && ! -L $root/current ]]; then
    local entries
    entries=$(find "$root" -mindepth 1 -maxdepth 1 -print -quit 2>/dev/null || true)
    [[ -z $entries ]] ||
      fail "existing Pira install directory has no current version marker; refusing to overwrite: $root"
    return 0
  fi
  [[ -L $root/current ]] || fail "existing install has an unexpected current entry: $root/current"
  installed_current_target=$(readlink "$root/current" || true)
  [[ $installed_current_target =~ ^versions/([0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+)$ ]] ||
    fail "unexpected current version link: $installed_current_target"
  installed_version=${BASH_REMATCH[1]}
  validate_version_dir "$root/versions/$installed_version" "$installed_version" "$platform"
  if [[ -e $root/previous || -L $root/previous ]]; then
    [[ -L $root/previous ]] || fail "refusing to overwrite existing previous entry: $root/previous"
    local previous_target previous_version
    previous_target=$(readlink "$root/previous" || true)
    [[ $previous_target =~ ^versions/([0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+)$ ]] ||
      fail "unexpected previous version link: $previous_target"
    previous_version=${BASH_REMATCH[1]}
    validate_version_dir "$root/versions/$previous_version" "$previous_version" "$platform"
  fi
}

marker_value() {
  local file=$1 key=$2
  sed -n "s/^$key=//p" "$file" | head -n 1
}

validate_rel_path() {
  local rel=$1
  [[ -n $rel && $rel != /* && $rel =~ ^[A-Za-z0-9._+/-]+$ ]] || return 1
  case "/$rel/" in
    */../*|*/./*) return 1 ;;
  esac
  return 0
}

write_files_manifest() {
  local dir=$1 manifest=$2 list="$work/manifest-list.txt" sorted="$work/manifest-list.sorted"
  local tmp="$manifest.tmp.$$" rel sha
  [[ -d $dir ]] || fail "payload directory missing: $dir"
  if [[ -n $(find "$dir" ! -type d ! -type f -print -quit 2>/dev/null || true) ]]; then
    fail "payload contains a symbolic link or special file: $dir"
  fi
  (cd "$dir" && find . -type f ! -name "$marker_name" ! -name "$files_manifest_name" ! -name "$legacy_marker_name" -print) > "$list" ||
    fail "could not list payload files: $dir"
  LC_ALL=C sort "$list" > "$sorted"
  : > "$tmp"
  while IFS= read -r rel; do
    [[ -n $rel ]] || continue
    rel=${rel#./}
    validate_rel_path "$rel" || fail "unsafe payload path: $rel"
    sha=$(sha256_of "$dir/$rel")
    printf '%s  %s\n' "$sha" "$rel" >> "$tmp"
  done < "$sorted"
  chmod 644 "$tmp"
  mv -f "$tmp" "$manifest"
}

write_version_marker() {
  local dir=$1 marker_version=$2 marker_commit=$3 marker_asset=$4 marker_sha=$5
  local marker_platform=$6
  local files_manifest="$dir/$files_manifest_name"
  local manifest_sha
  write_files_manifest "$dir" "$files_manifest"
  manifest_sha=$(sha256_of "$files_manifest")
  cat > "$dir/$marker_name" <<EOF
schema=pira-user-install-v2
version=$marker_version
commit=$marker_commit
asset=$marker_asset
sha256=$marker_sha
platform=$marker_platform
trust=signed-release-manifest-v1
provenance_dir=.pira-provenance
release_manifest_sha256=$expected_release_manifest_sha
pubkey_sha256=$expected_pubkey_sha
files_manifest=$files_manifest_name
files_manifest_sha256=$manifest_sha
EOF
  chmod 644 "$dir/$marker_name"
}

verify_provenance_signature() {
  local key_der=$1 manifest=$2 signature=$3 pem="$work/validate-provenance.pem" help
  command -v openssl >/dev/null 2>&1 || return 3
  help=$(openssl pkeyutl -help 2>&1 || true)
  printf '%s\n' "$help" | grep -q -- '-rawin' || return 3
  openssl pkey -pubin -inform DER -in "$key_der" -out "$pem" >/dev/null 2>&1 || return 2
  openssl pkeyutl -verify -pubin -inkey "$pem" -rawin -in "$manifest" -sigfile "$signature" >/dev/null 2>&1 || return 2
  return 0
}

validate_version_dir() {
  local dir=$1 expected_version=$2 expected_platform=$3 expected_target_sha=${4:-}
  local marker="$dir/$marker_name" legacy_marker="$dir/$legacy_marker_name"
  local schema mver mplat msha mcommit asset_value trust mrmsha mpubsha mmanifest mfilesha
  local expected_asset files_manifest actual_manifest_sha provenance_dir prov_manifest prov_sig prov_key
  local prov_status expected_list="$work/validate-expected.txt" actual_list="$work/validate-actual.txt"
  local sorted_list="$work/validate-sorted.txt" line hash rel file actual req
  [[ -d $dir && ! -L $dir ]] || fail "installed version directory is missing or unsafe: $dir"
  if [[ ! -f $marker || -L $marker ]]; then
    fail "legacy or markerless Pira installation cannot be verified; refusing to use $dir"
  fi
  [[ ! -e $legacy_marker && ! -L $legacy_marker ]] || fail "unexpected legacy marker beside $marker"
  if [[ -n $(find "$dir" ! -type d ! -type f -print -quit 2>/dev/null || true) ]]; then
    fail "installed payload contains a symbolic link or special file: $dir"
  fi
  schema=$(marker_value "$marker" schema)
  mver=$(marker_value "$marker" version)
  mcommit=$(marker_value "$marker" commit)
  asset_value=$(marker_value "$marker" asset)
  msha=$(marker_value "$marker" sha256)
  mplat=$(marker_value "$marker" platform)
  trust=$(marker_value "$marker" trust)
  mrmsha=$(marker_value "$marker" release_manifest_sha256)
  mpubsha=$(marker_value "$marker" pubkey_sha256)
  mmanifest=$(marker_value "$marker" files_manifest)
  mfilesha=$(marker_value "$marker" files_manifest_sha256)
  provenance_dir=$(marker_value "$marker" provenance_dir)
  [[ $schema == pira-user-install-v2 ]] || fail "unexpected install marker schema in $marker"
  [[ $mver == "$expected_version" ]] || fail "install marker version differs in $marker"
  [[ $mplat == "$expected_platform" ]] || fail "install marker platform differs in $marker"
  [[ $mcommit =~ ^[0-9a-f]{40}$ ]] || fail "install marker commit is invalid in $marker"
  [[ $msha =~ ^[0-9a-f]{64}$ ]] || fail "install marker asset digest is invalid in $marker"
  [[ $trust == signed-release-manifest-v1 ]] || fail "install marker trust basis is invalid in $marker"
  [[ $provenance_dir == .pira-provenance ]] || fail "install marker provenance path differs in $marker"
  [[ $mrmsha =~ ^[0-9a-f]{64}$ ]] || fail "install marker release manifest digest is invalid in $marker"
  [[ $mpubsha =~ ^[0-9a-f]{64}$ ]] || fail "install marker public key digest is invalid in $marker"
  case "$expected_platform" in
    linux-amd64) expected_asset="pira-$expected_version-linux-amd64.tar.gz" ;;
    macos-arm64) expected_asset="Pira-macOS-arm64-release.tar.gz" ;;
    macos-x86_64) expected_asset="Pira-macOS-x86_64-release.tar.gz" ;;
    *) fail "unknown platform in install marker validation: $expected_platform" ;;
  esac
  [[ $asset_value == "$expected_asset" ]] || fail "install marker asset differs in $marker"
  [[ $mpubsha == "$expected_pubkey_sha" ]] ||
    fail "install marker public key differs from pinned release signer: $marker"
  if [[ $expected_version == "$version" && $expected_platform == "$platform" ]]; then
    [[ $mcommit == "$commit" ]] || fail "current install marker commit differs from pinned release."
    [[ $mrmsha == "$expected_release_manifest_sha" ]] || fail "current install marker release manifest differs from pinned release."
    [[ $msha == "$asset_sha" ]] || fail "current install marker asset digest differs from pinned release."
  fi
  if [[ -n $expected_target_sha && $msha != "$expected_target_sha" ]]; then
    fail "installed Pira $expected_version uses a different asset digest than the pinned release."
  fi
  prov_manifest="$dir/$provenance_dir/release-manifest.json"
  prov_sig="$dir/$provenance_dir/release-manifest.sig"
  prov_key="$dir/$provenance_dir/pira-release-ed25519.der"
  for file in "$prov_manifest" "$prov_sig" "$prov_key"; do
    [[ -f $file && ! -L $file && -s $file ]] || fail "signed release provenance is missing in $dir"
  done
  [[ $(sha256_of "$prov_manifest") == "$mrmsha" ]] || fail "release manifest provenance digest differs in $dir"
  [[ $(sha256_of "$prov_key") == "$mpubsha" ]] || fail "release public key provenance digest differs in $dir"
  grep -Eq '"version"[[:space:]]*:[[:space:]]*"'"$expected_version"'"' "$prov_manifest" ||
    fail "signed release manifest version differs in $dir"
  grep -Eq '"commit"[[:space:]]*:[[:space:]]*"'"$mcommit"'"' "$prov_manifest" ||
    fail "signed release manifest commit differs in $dir"
  grep -Eq '"release_asset"[[:space:]]*:[[:space:]]*"'"$asset_value"'"' "$prov_manifest" ||
    fail "signed release manifest asset differs in $dir"
  grep -Eq '"sha256"[[:space:]]*:[[:space:]]*"'"$msha"'"' "$prov_manifest" ||
    fail "signed release manifest asset digest differs in $dir"
  prov_status=0
  verify_provenance_signature "$prov_key" "$prov_manifest" "$prov_sig" || prov_status=$?
  if [[ $prov_status == 2 ]]; then
    fail "signed release provenance signature verification failed in $dir"
  elif [[ $prov_status == 3 ]]; then
    if [[ $expected_version != "$version" || $expected_platform != "$platform" ]]; then
      fail "cannot verify prior signed release provenance without OpenSSL Ed25519 support: $dir"
    fi
  fi
  [[ $mmanifest == "$files_manifest_name" ]] || fail "install marker payload manifest differs in $marker"
  [[ $mfilesha =~ ^[0-9a-f]{64}$ ]] || fail "install marker payload manifest digest is invalid in $marker"
  files_manifest="$dir/$files_manifest_name"
  [[ -f $files_manifest && ! -L $files_manifest ]] || fail "payload manifest is missing or unsafe in $dir"
  actual_manifest_sha=$(sha256_of "$files_manifest")
  [[ $actual_manifest_sha == "$mfilesha" ]] || fail "payload manifest digest differs in $dir"
  : > "$expected_list"
  while IFS= read -r line || [[ -n $line ]]; do
    [[ -n $line ]] || fail "empty line in payload manifest for $dir"
    [[ $line =~ ^([0-9a-f]{64})\ \ ([A-Za-z0-9._+/-]+)$ ]] || fail "invalid payload manifest line in $dir"
    hash=${BASH_REMATCH[1]}
    rel=${BASH_REMATCH[2]}
    validate_rel_path "$rel" || fail "unsafe path in payload manifest: $rel"
    [[ $rel != "$marker_name" && $rel != "$files_manifest_name" && $rel != "$legacy_marker_name" ]] ||
      fail "reserved path in payload manifest: $rel"
    file="$dir/$rel"
    [[ -f $file && ! -L $file ]] || fail "payload file is missing or unsafe: $rel"
    actual=$(sha256_of "$file")
    [[ $actual == "$hash" ]] || fail "payload digest mismatch for $rel in $dir"
    printf '%s\n' "$rel" >> "$expected_list"
  done < "$files_manifest"
  (cd "$dir" && find . -type f ! -name "$marker_name" ! -name "$files_manifest_name" ! -name "$legacy_marker_name" -print) |
    sed 's#^\./##' | LC_ALL=C sort > "$actual_list"
  LC_ALL=C sort "$expected_list" > "$sorted_list"
  if [[ -n $(uniq -d "$sorted_list" || true) ]]; then
    fail "duplicate paths in payload manifest for $dir"
  fi
  cmp -s "$sorted_list" "$actual_list" || fail "payload inventory differs from manifest in $dir"
  case "$expected_platform" in
    linux-amd64)
      for req in usr/bin/pira usr/bin/pira-desktop usr/share/applications/io.github.sudosz.pira.desktop usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg; do
        grep -Fqx "$req" "$sorted_list" || fail "installed Linux payload is incomplete: $req"
      done
      [[ -x $dir/usr/bin/pira && -x $dir/usr/bin/pira-desktop ]] ||
        fail "installed Linux payload is not executable: $dir"
      ;;
    macos-arm64|macos-x86_64)
      for req in pira Pira.app/Contents/MacOS/pira-desktop Pira.app/Contents/Info.plist BUILD-INFO.json; do
        grep -Fqx "$req" "$sorted_list" || fail "installed macOS payload is incomplete: $req"
      done
      [[ -x $dir/pira && -x $dir/Pira.app/Contents/MacOS/pira-desktop ]] ||
        fail "installed macOS payload is not executable: $dir"
      ;;
  esac
}

report_legacy_roots() {
  local legacy
  while IFS= read -r legacy; do
    [[ -n $legacy ]] || continue
    if [[ -e $legacy/current || -L $legacy/current ]]; then
      say "Existing legacy Pira path $legacy was left untouched; installing verified Pira $version separately in $root."
    fi
  done <<EOF
$legacy_roots
EOF
}

macos_preserve_quarantine() {
  local dir=$1 file existing value
  [[ $target == Darwin ]] || return 0
  command -v xattr >/dev/null 2>&1 ||
    fail 'xattr is required to preserve macOS Internet-origin quarantine.'
  value="0081;$(printf '%x' "$(date +%s)");pira-installer;00000000-0000-0000-0000-000000000000"
  for file in "$dir/Pira.app" "$dir/Pira.app/Contents/MacOS/pira-desktop" "$dir/pira"; do
    [[ -e $file || -L $file ]] || continue
    if existing=$(xattr -p com.apple.quarantine "$file" 2>/dev/null); then
      [[ -n $existing ]] || fail "existing quarantine attribute is empty on $file"
    else
      xattr -w com.apple.quarantine "$value" "$file" ||
        fail "could not apply Internet-origin quarantine to $file"
      xattr -p com.apple.quarantine "$file" >/dev/null 2>&1 ||
        fail "could not verify Internet-origin quarantine on $file"
    fi
  done
}

version_compare() {
  local a=$1 b=$2 a1 a2 a3 a4 b1 b2 b3 b4
  [[ $a =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)-alpha\.([0-9]+)$ ]] || fail "unknown installed version: $a"
  a1=${BASH_REMATCH[1]}; a2=${BASH_REMATCH[2]}; a3=${BASH_REMATCH[3]}; a4=${BASH_REMATCH[4]}
  [[ $b =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)-alpha\.([0-9]+)$ ]] || fail "unknown target version: $b"
  b1=${BASH_REMATCH[1]}; b2=${BASH_REMATCH[2]}; b3=${BASH_REMATCH[3]}; b4=${BASH_REMATCH[4]}
  if (( a1 != b1 )); then if (( a1 < b1 )); then printf '%s\n' -1; else printf '%s\n' 1; fi; return 0; fi
  if (( a2 != b2 )); then if (( a2 < b2 )); then printf '%s\n' -1; else printf '%s\n' 1; fi; return 0; fi
  if (( a3 != b3 )); then if (( a3 < b3 )); then printf '%s\n' -1; else printf '%s\n' 1; fi; return 0; fi
  if (( a4 != b4 )); then if (( a4 < b4 )); then printf '%s\n' -1; else printf '%s\n' 1; fi; return 0; fi
  printf '%s\n' 0
}

legacy_root_is_managed() {
  local legacy=$1 cur_target cur_version cur_dir
  [[ -d $legacy && ! -L $legacy && -L $legacy/current ]] || return 1
  cur_target=$(readlink "$legacy/current" || true)
  [[ $cur_target =~ ^versions/([0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+)$ ]] || return 1
  cur_version=${BASH_REMATCH[1]}
  cur_dir="$legacy/versions/$cur_version"
  [[ -d $cur_dir && ! -L $cur_dir ]] || return 1
  [[ -f $cur_dir/$legacy_marker_name || -f $cur_dir/$marker_name ]] || return 1
  return 0
}

is_owned_link_target() {
  local target=$1 legacy
  case "$target" in
    "$root"/*) return 0 ;;
  esac
  while IFS= read -r legacy; do
    [[ -n $legacy ]] || continue
    case "$target" in
      "$legacy/current/"*) ;;
      *) continue ;;
    esac
    if legacy_root_is_managed "$legacy"; then
      return 0
    fi
  done <<EOF
$legacy_roots
EOF
  return 1
}

check_owned_link() {
  local link=$1
  if [[ -e $link || -L $link ]]; then
    [[ -L $link ]] || fail "refusing to overwrite existing file or directory: $link"
    local old
    old=$(readlink "$link" || true)
    is_owned_link_target "$old" ||
      fail "refusing to replace an unmanaged symbolic link: $link -> $old"
  fi
}

record_link_state() {
  local link=$1 old=""
  check_owned_link "$link"
  if [[ -L $link ]]; then
    old=$(readlink "$link" || true)
  fi
  printf '%s\t%s\n' "$link" "$old" >> "$backup_file"
}

replace_symlink_raw() {
  local link=$1 target=$2 tmp
  mkdir -p "$(dirname "$link")"
  if [[ $(uname -s) == Linux ]]; then
    tmp="$link.pira-tmp.$$"
    ln -s "$target" "$tmp"
    mv -Tf "$tmp" "$link"
  else
    ln -sfn "$target" "$link"
  fi
}

replace_link() {
  local link=$1 target=$2
  replace_symlink_raw "$link" "$target"
}

swap_current() {
  local new_version=$1 tmp
  if [[ $(uname -s) == Linux ]]; then
    tmp="$root/.current.tmp.$$"
    ln -s "versions/$new_version" "$tmp"
    mv -Tf "$tmp" "$root/current"
  else
    ln -sfn "versions/$new_version" "$root/current"
  fi
}

swap_previous() {
  local version_name=$1 tmp
  if [[ $(uname -s) == Linux ]]; then
    tmp="$root/.previous.tmp.$$"
    ln -s "versions/$version_name" "$tmp"
    mv -Tf "$tmp" "$root/previous"
  else
    ln -sfn "versions/$version_name" "$root/previous"
  fi
}

restore_current() {
  if [[ -n $old_current_target ]]; then
    local tmp="$root/.current.restore.$$"
    if [[ $(uname -s) == Linux ]]; then
      ln -s "$old_current_target" "$tmp"
      mv -Tf "$tmp" "$root/current"
    else
      ln -sfn "$old_current_target" "$root/current"
    fi
  else
    rm -f -- "$root/current"
  fi
}

restore_previous() {
  if [[ -n $old_previous_target ]]; then
    local tmp="$root/.previous.restore.$$"
    if [[ $(uname -s) == Linux ]]; then
      ln -s "$old_previous_target" "$tmp"
      mv -Tf "$tmp" "$root/previous"
    else
      ln -sfn "$old_previous_target" "$root/previous"
    fi
  elif [[ -L $root/previous ]]; then
    rm -f -- "$root/previous"
  fi
}

rollback_links() {
  local link old
  [[ -f $backup_file ]] || return 0
  while IFS=$'\t' read -r link old; do
    [[ -n $link ]] || continue
    if [[ -z $old ]]; then
      rm -f -- "$link" || true
    else
      replace_symlink_raw "$link" "$old" || true
    fi
  done < "$backup_file"
}

rollback_activation() {
  rollback_needed=0
  rollback_links
  rollback_assets
  if [[ -n $root && ( -e $root || -L $root ) ]]; then
    restore_current || true
    restore_previous || true
    if [[ -n $created_version_dir && -d $created_version_dir && ! -L $created_version_dir ]]; then
      case "$created_version_dir" in
        "$root"/versions/*) rm -rf -- "$created_version_dir" || true ;;
      esac
    fi
  fi
  if [[ $root_created == 1 ]]; then
    cleanup_empty_root || true
  fi
}

linux_link_specs() {
  printf '%s\t%s\n' "$bin_dir/pira" "$root/current/usr/bin/pira"
  printf '%s\t%s\n' "$bin_dir/pira-desktop" "$root/current/usr/bin/pira-desktop"
}

linux_asset_specs() {
  printf '%s\t%s\n' "$linux_desktop_rel" "$applications_dir/io.github.sudosz.pira.desktop"
  printf '%s\t%s\n' "$linux_icon_rel" "$icons_dir/io.github.sudosz.pira.svg"
}

check_owned_asset_path() {
  local dest=$1 rel=$2 current_dir=$3 label=$4 old source_current
  if [[ -e $dest || -L $dest ]]; then
    if [[ -L $dest ]]; then
      old=$(readlink "$dest" || true)
      is_owned_link_target "$old" ||
        fail "refusing to overwrite unmanaged $label: $dest"
    elif [[ -f $dest ]]; then
      source_current=
      if [[ -n $current_dir ]]; then
        source_current="$current_dir/$rel"
      fi
      if [[ -z $source_current || ! -f $source_current || -L $source_current ]] ||
        ! cmp -s -- "$dest" "$source_current"; then
        fail "refusing to overwrite unmanaged $label: $dest"
      fi
    else
      fail "refusing to overwrite existing file or directory: $dest"
    fi
  fi
}

record_asset_state() {
  local dest=$1 backup
  if [[ -L $dest ]]; then
    printf 'link\t%s\t%s\n' "$dest" "$(readlink "$dest" || true)" >> "$asset_backup_file"
  elif [[ -f $dest ]]; then
    asset_backup_counter=$((asset_backup_counter + 1))
    backup="$work/asset-backup-$asset_backup_counter"
    cp -p -- "$dest" "$backup" || fail "could not back up existing asset: $dest"
    printf 'file\t%s\t%s\n' "$dest" "$backup" >> "$asset_backup_file"
  else
    printf 'absent\t%s\t\n' "$dest" >> "$asset_backup_file"
  fi
}

precheck_assets() {
  local current_dir=$1 rel dest
  : > "$asset_backup_file"
  asset_backup_counter=0
  while IFS=$'\t' read -r rel dest; do
    [[ -n $rel ]] || continue
    check_owned_asset_path "$dest" "$rel" "$current_dir" "asset"
    record_asset_state "$dest"
  done < "$work/asset-specs.txt"
}

install_linux_asset() {
  local source_dir=$1 rel=$2 dest=$3 tmp rendered="$work/desktop-render.$$"
  mkdir -p "$(dirname "$dest")"
  tmp="${dest}.pira-tmp.$$"
  rm -f -- "$tmp"
  if [[ $rel == "$linux_desktop_rel" ]]; then
    render_linux_desktop_entry "$source_dir/$rel" "$rendered"
    cp -p -- "$rendered" "$tmp" || fail "could not stage desktop entry: $dest"
  elif [[ $rel == "$linux_icon_rel" ]]; then
    cp -p -- "$source_dir/$rel" "$tmp" || fail "could not stage icon: $dest"
  else
    fail "unexpected Linux desktop asset: $rel"
  fi
  chmod 644 "$tmp"
  mv -Tf -- "$tmp" "$dest"
}

apply_linux_assets() {
  local source_dir=$1 rel dest
  while IFS=$'\t' read -r rel dest; do
    [[ -n $rel ]] || continue
    install_linux_asset "$source_dir" "$rel" "$dest"
  done < "$work/asset-specs.txt"
}

verify_linux_assets() {
  local desktop="$applications_dir/io.github.sudosz.pira.desktop"
  local icon="$icons_dir/io.github.sudosz.pira.svg" exec_quoted
  exec_quoted=$(desktop_exec_value)
  [[ -f $desktop && ! -L $desktop && -s $desktop ]] || fail "installed desktop entry is missing or unsafe: $desktop"
  [[ -f $icon && ! -L $icon && -s $icon ]] || fail "installed icon is missing or unsafe: $icon"
  [[ $(sha256_of "$icon") == "$linux_icon_sha" ]] || fail "installed Linux icon differs from the reviewed Alpha.4 SVG: $icon"
  grep -Fqx 'Type=Application' "$desktop" || fail "installed desktop entry type differs: $desktop"
  grep -Fqx "Exec=$exec_quoted" "$desktop" || fail "installed desktop entry Exec differs: $desktop"
  grep -Fqx "Icon=$icon" "$desktop" || fail "installed desktop entry Icon differs: $desktop"
  grep -Fqx 'StartupWMClass=io.github.sudosz.pira' "$desktop" || fail "installed desktop entry WM class differs: $desktop"
  [[ $(grep -c '^Exec=' "$desktop") == 1 && $(grep -c '^Icon=' "$desktop") == 1 && $(grep -c '^StartupWMClass=' "$desktop") == 1 ]] ||
    fail "installed desktop entry has duplicate launch fields: $desktop"
  [[ -x $root/current/usr/bin/pira-desktop ]] || fail "installed desktop executable is missing: $root/current/usr/bin/pira-desktop"
}

rollback_assets() {
  local kind dest value tmp
  [[ -f $asset_backup_file ]] || return 0
  while IFS=$'\t' read -r kind dest value; do
    [[ -n $kind ]] || continue
    case "$kind" in
      absent) rm -f -- "$dest" || true ;;
      link) replace_symlink_raw "$dest" "$value" || true ;;
      file)
        if [[ -f $value ]]; then
          tmp="${dest}.pira-restore.$$"
          if mkdir -p "$(dirname "$dest")" && cp -p -- "$value" "$tmp" && chmod 644 "$tmp"; then
            mv -Tf -- "$tmp" "$dest" || true
          fi
        fi
        ;;
    esac
  done < "$asset_backup_file"
}

repair_linux_assets() {
  local installed=$1
  local version_dir=$root/versions/$installed
  validate_version_dir "$version_dir" "$installed" "$platform" "$asset_sha"
  linux_asset_specs > "$work/asset-specs.txt"
  precheck_assets "$version_dir"
  asset_rollback_needed=1
  apply_linux_assets "$version_dir"
  verify_linux_assets
  asset_rollback_needed=0
  : > "$asset_backup_file"
  asset_backup_counter=0
}

mac_link_specs() {
  printf '%s\t%s\n' "$app_link" "$root/current/Pira.app"
  printf '%s\t%s\n' "$bin_dir/pira" "$root/current/pira"
}

precheck_links() {
  local link target
  while IFS=$'\t' read -r link target; do
    [[ -n $link ]] || continue
    record_link_state "$link"
  done < "$work/link-specs.txt"
}

apply_links() {
  local link target
  while IFS=$'\t' read -r link target; do
    [[ -n $link ]] || continue
    replace_link "$link" "$target"
  done < "$work/link-specs.txt"
}

rollback_previous() {
  local cur prev cur_version prev_version tmp
  [[ -L $root/current ]] || fail 'no installed Pira current version to roll back.'
  [[ -L $root/previous ]] || fail 'no previous Pira version is recorded.'
  cur=$(readlink "$root/current" || true)
  prev=$(readlink "$root/previous" || true)
  [[ $cur =~ ^versions/([0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+)$ ]] || fail "unexpected current version link: $cur"
  cur_version=${BASH_REMATCH[1]}
  [[ $prev =~ ^versions/([0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+)$ ]] || fail "unexpected previous version link: $prev"
  prev_version=${BASH_REMATCH[1]}
  validate_version_dir "$root/versions/$prev_version" "$prev_version" "$platform"
  validate_version_dir "$root/versions/$cur_version" "$cur_version" "$platform"
  old_current_target=$cur
  old_previous_target=$prev
  if [[ $target == Linux ]]; then
    linux_asset_specs > "$work/asset-specs.txt"
    precheck_assets "$root/versions/$cur_version"
  fi
  rollback_needed=1
  swap_current "$prev_version"
  swap_previous "$cur_version"
  if [[ $target == Linux ]]; then
    apply_linux_assets "$root/versions/$prev_version"
    verify_linux_assets
    if ! "$root/current/usr/bin/pira" --version 2>/dev/null | grep -Fq "$prev_version"; then
      fail "rolled-back Pira CLI did not start as $prev_version; restored $cur_version."
    fi
  else
    if ! "$root/current/pira" --version 2>/dev/null | grep -Fq "$prev_version"; then
      fail "rolled-back Pira CLI did not start as $prev_version; restored $cur_version."
    fi
  fi
  rollback_needed=0
  : > "$asset_backup_file"
  say "Rolled back Pira to $prev_version (previous version $cur_version retained)."
}

perform_rollback() {
  rollback_previous
}

install_linux() {
  local version_dir=$root/versions/$version old_installed_version output
  local marker_sha cmp
  if [[ $review == 0 ]]; then
    read_installed_state
    read_os_release
    check_linux_glibc
    if [[ -n $installed_version ]]; then
      if [[ $installed_version == "$version" ]]; then
        marker_sha=$(marker_value "$root/versions/$installed_version/$marker_name" sha256)
        [[ $marker_sha == "$asset_sha" ]] ||
          fail "installed Pira $version has a different asset digest; refusing to overwrite. Use --rollback or remove $root manually."
        repair_linux_assets "$installed_version"
        say "Pira $version is already installed in $root."
        return 0
      fi
      cmp=$(version_compare "$installed_version" "$version")
      if [[ $cmp == 1 ]]; then
        fail "installed Pira $installed_version is newer than pinned $version; refusing to downgrade."
      fi
    fi
  fi

  verify_release_metadata
  download "$base_url/v$version/$asset" "$work/$asset"
  check_sha256 "$work/$asset" "$asset_sha" "$asset"
  say "Verified $asset SHA-256."

  mkdir -p "$work/linux-extract"
  prepare_linux_stage "$work/$asset" "$work/linux-extract" >/dev/null
  if [[ $review == 1 ]]; then
    say "Verified Pira $version Linux x86_64 archive layout and signed release metadata. Review only; nothing installed."
    return 0
  fi
  verify_linux_runtime "$work/linux-extract"

  linux_link_specs > "$work/link-specs.txt"
  precheck_links
  linux_asset_specs > "$work/asset-specs.txt"
  current_dir=
  if [[ -n $installed_version ]]; then
    current_dir=$root/current
  fi
  precheck_assets "$current_dir"

  if [[ ! -e $root ]]; then
    mkdir -p "$root"
    root_created=1
  fi
  [[ -d $root && ! -L $root ]] || fail "install root is not a plain directory: $root"
  versions_dir=$root/versions
  if [[ -e $versions_dir && ! -d $versions_dir || -L $versions_dir ]]; then
    fail "versions path is not a plain directory: $versions_dir"
  fi
  mkdir -p "$versions_dir"
  version_dir=$versions_dir/$version
  if [[ -e $version_dir || -L $version_dir ]]; then
    fail "refusing to overwrite existing version directory: $version_dir"
  fi

  stage=$(mktemp -d "$root/.stage.XXXXXX")
  chmod 755 "$stage"
  cp -Rp "$work/linux-extract/." "$stage/"
  mkdir -p "$stage/.pira-provenance"
  cp -p "$work/meta/release-manifest.json" "$stage/.pira-provenance/release-manifest.json"
  cp -p "$work/meta/release-manifest.sig" "$stage/.pira-provenance/release-manifest.sig"
  cp -p "$work/meta/pira-release-ed25519.der" "$stage/.pira-provenance/pira-release-ed25519.der"
  write_version_marker "$stage" "$version" "$commit" "$asset" "$asset_sha" "$platform"
  validate_version_dir "$stage" "$version" "$platform" "$asset_sha"

  old_installed_version=$installed_version
  old_current_target=$(readlink "$root/current" 2>/dev/null || true)
  old_previous_target=$(readlink "$root/previous" 2>/dev/null || true)

  mv "$stage" "$version_dir"
  stage=
  created_version_dir=$version_dir
  rollback_needed=1

  swap_current "$version"
  apply_links
  apply_linux_assets "$version_dir"
  verify_linux_assets
  if ! output=$("$root/current/usr/bin/pira" --version 2>&1); then
    fail "installed Pira CLI failed verification: $output"
  fi
  [[ $output == *"$version"* ]] || fail "installed Pira CLI version differs: $output"
  if [[ -n $old_installed_version && $old_installed_version != "$version" ]]; then
    swap_previous "$old_installed_version"
  fi
  rollback_needed=0
  created_version_dir=
  : > "$asset_backup_file"
  asset_backup_counter=0

  say "Installed Pira $version for Linux x86_64 in $root."
  say "Launch Pira from your application menu or run $bin_dir/pira. No sudo was used; user data was not modified."
  case ":${PATH:-}:" in
    *":$bin_dir:"*) ;;
    *) say "Note: add $bin_dir to PATH to run pira directly." ;;
  esac
  if [[ -n $old_installed_version && $old_installed_version != "$version" ]]; then
    say "Updated from $old_installed_version; --rollback switches to the previous version."
  fi
}

install_macos() {
  local version_dir=$root/versions/$version old_installed_version output
  local marker_sha cmp
  if [[ $review == 0 ]]; then
    read_installed_state
    if [[ -n $installed_version ]]; then
      if [[ $installed_version == "$version" ]]; then
        marker_sha=$(marker_value "$root/versions/$installed_version/$marker_name" sha256)
        [[ $marker_sha == "$asset_sha" ]] ||
          fail "installed Pira $version has a different asset digest; refusing to overwrite. Use --rollback or remove $root manually."
        repair_linux_assets "$installed_version"
        say "Pira $version is already installed in $root."
        return 0
      fi
      cmp=$(version_compare "$installed_version" "$version")
      if [[ $cmp == 1 ]]; then
        fail "installed Pira $installed_version is newer than pinned $version; refusing to downgrade."
      fi
    fi
  fi

  verify_release_metadata
  download "$base_url/v$version/$asset" "$work/$asset"
  check_sha256 "$work/$asset" "$asset_sha" "$asset"
  say "Verified $asset SHA-256."

  validate_archive_members "$work/$asset"
  mkdir -p "$work/macos-extract"
  tar -xzf "$work/$asset" -C "$work/macos-extract" || fail 'could not extract the verified macOS archive.'
  verify_macos_metadata "$work/macos-extract"
  if [[ $review == 1 ]]; then
    say "Verified Pira $version $platform archive layout, executable architecture and signed release metadata. Review only; nothing installed."
    say 'macOS app is unsigned and not notarized; Gatekeeper may block launch. No signature or trust bypass is applied.'
    return 0
  fi

  if [[ -L $HOME/Applications || ( -e $HOME/Applications && ! -d $HOME/Applications ) ]]; then
    fail "applications directory is not a plain directory: $HOME/Applications"
  fi
  mac_link_specs > "$work/link-specs.txt"
  precheck_links

  if [[ ! -e $root ]]; then
    mkdir -p "$root"
    root_created=1
  fi
  [[ -d $root && ! -L $root ]] || fail "install root is not a plain directory: $root"
  versions_dir=$root/versions
  if [[ -e $versions_dir && ! -d $versions_dir || -L $versions_dir ]]; then
    fail "versions path is not a plain directory: $versions_dir"
  fi
  mkdir -p "$versions_dir"
  version_dir=$versions_dir/$version
  if [[ -e $version_dir || -L $version_dir ]]; then
    fail "refusing to overwrite existing version directory: $version_dir"
  fi

  stage=$(mktemp -d "$root/.stage.XXXXXX")
  chmod 755 "$stage"
  macos_preserve_quarantine "$work/macos-extract"
  cp -Rp "$work/macos-extract/." "$stage/"
  macos_preserve_quarantine "$stage"
  mkdir -p "$stage/.pira-provenance"
  cp -p "$work/meta/release-manifest.json" "$stage/.pira-provenance/release-manifest.json"
  cp -p "$work/meta/release-manifest.sig" "$stage/.pira-provenance/release-manifest.sig"
  cp -p "$work/meta/pira-release-ed25519.der" "$stage/.pira-provenance/pira-release-ed25519.der"
  write_version_marker "$stage" "$version" "$commit" "$asset" "$asset_sha" "$platform"
  validate_version_dir "$stage" "$version" "$platform" "$asset_sha"

  old_installed_version=$installed_version
  old_current_target=$(readlink "$root/current" 2>/dev/null || true)
  old_previous_target=$(readlink "$root/previous" 2>/dev/null || true)
  mv "$stage" "$version_dir"
  stage=
  created_version_dir=$version_dir
  rollback_needed=1
  swap_current "$version"
  apply_links
  if ! output=$("$root/current/pira" --version 2>&1); then
    fail "installed Pira CLI failed verification: $output"
  fi
  [[ $output == *"$version"* ]] || fail "installed Pira CLI version differs: $output"
  if [[ -n $old_installed_version && $old_installed_version != "$version" ]]; then
    swap_previous "$old_installed_version"
  fi
  rollback_needed=0
  created_version_dir=

  say "Installed Pira $version ($platform) in $root."
  say "Open $app_link or run $bin_dir/pira. No sudo was used; user data was not modified."
  case ":${PATH:-}:" in
    *":$bin_dir:"*) ;;
    *) say "Note: add $bin_dir to PATH to run pira directly." ;;
  esac
  say 'Pira alpha is unsigned and not notarized. macOS Gatekeeper may block launch; this installer does not bypass Gatekeeper or remove quarantine.'
  if [[ -n $old_installed_version && $old_installed_version != "$version" ]]; then
    say "Updated from $old_installed_version; --rollback switches to the previous version."
  fi
}

main() {
  parse_args "$@"
  configure_test_mode
  detect_platform
  configure_paths
  trap on_exit EXIT
  prepare_work
  if [[ $review == 0 ]]; then
    report_legacy_roots
  fi
  if [[ $rollback == 1 ]]; then
    perform_rollback
    trap - EXIT
    cleanup_work
    exit 0
  fi
  require_tools
  if [[ $target == Linux ]]; then
    install_linux
  else
    install_macos
  fi
  trap - EXIT
  cleanup_work
}

cleanup_work() {
  if [[ -n ${work:-} && -d $work ]]; then
    rm -rf -- "$work" || true
  fi
}

main "$@"
