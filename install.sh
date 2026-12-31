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
      fail 'use the PowerShell installer on Windows: irm https://raw.githubusercontent.com/sudosz/pira/install/install.ps1 | iex'
      ;;
    *)
      fail "unsupported operating system: $uname_s. Pira $version publishes Linux x86_64, macOS Intel/Apple Silicon and Windows x64 builds."
      ;;
  esac
}

configure_paths() {
  [[ -n ${HOME:-} && ${HOME} == /* && ${HOME} != *$'\n'* ]] || fail 'HOME must be an absolute path.'
  local data_home
  if [[ $target == Linux ]]; then
    data_home=${XDG_DATA_HOME:-}
    if [[ -z $data_home || $data_home != /* ]]; then
      data_home=$HOME/.local/share
    fi
    root=${PIRA_INSTALL_ROOT:-$data_home/pira}
    bin_dir=${PIRA_BIN_DIR:-$HOME/.local/bin}
    applications_dir=$data_home/applications
    icons_dir=$data_home/icons/hicolor/scalable/apps
    [[ $root != "$HOME" && $root != "$data_home" && $root != *$'\n'* ]] ||
      fail 'install root must be a user-local subdirectory.'
    [[ $root == "$data_home"/* || $root == "$HOME"/* ]] ||
      fail 'install root must be inside XDG_DATA_HOME or HOME.'
  else
    root="$HOME/Library/Application Support/Pira"
    bin_dir=$HOME/.local/bin
    app_link=$HOME/Applications/Pira.app
    [[ $root != "$HOME" && $root != *$'\n'* ]] || fail 'install root must be a user-local subdirectory.'
    [[ $root == "$HOME"/* ]] || fail 'install root must be inside HOME.'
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
  local extract=$1 name
  [[ -d $extract/usr/bin && -d $extract/usr/share ]] || fail 'unexpected Linux archive layout.'
  for name in usr/bin/pira usr/bin/pira-desktop; do
    check_regular_file "$extract/$name" "$name"
    [[ -x $extract/$name ]] || fail "release binary is not executable: $name"
  done
  for name in \
    usr/share/applications/io.github.sudosz.pira.desktop \
    usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg \
    usr/share/doc/pira/LICENSE usr/share/doc/pira/README.md; do
    check_regular_file "$extract/$name" "$name"
  done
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

prepare_linux_stage() {
  local archive=$1 extract=$2 exec_path exec_quoted line tmp_desktop desktop_rel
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
  exec_path="$root/current/usr/bin/pira-desktop"
  exec_quoted=$exec_path
  exec_quoted=${exec_quoted//\\/\\\\}
  exec_quoted=${exec_quoted//\"/\\\"}
  exec_quoted=${exec_quoted//%/%%}
  exec_quoted="\"$exec_quoted\""
  desktop_rel=usr/share/applications/io.github.sudosz.pira.desktop
  tmp_desktop="$extract/$desktop_rel.tmp.$$"
  while IFS= read -r line || [[ -n $line ]]; do
    case "$line" in
      Exec=*) printf 'Exec=%s\n' "$exec_quoted" ;;
      *) printf '%s\n' "$line" ;;
    esac
  done < "$extract/$desktop_rel" > "$tmp_desktop"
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
}

on_exit() {
  local status=$?
  trap - EXIT
  if [[ $rollback_needed == 1 ]]; then
    rollback_activation || true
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
      fail "existing Pira data directory has no current version marker; refusing to overwrite: $root"
    return 0
  fi
  [[ -L $root/current ]] || fail "existing install has an unexpected current entry: $root/current"
  installed_current_target=$(readlink "$root/current" || true)
  [[ $installed_current_target =~ ^versions/([0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+)$ ]] ||
    fail "unexpected current version link: $installed_current_target"
  installed_version=${BASH_REMATCH[1]}
  validate_version_dir "$root/versions/$installed_version" "$installed_version" "$platform"
}

marker_value() {
  local file=$1 key=$2
  sed -n "s/^$key=//p" "$file" | head -n 1
}

validate_version_dir() {
  local dir=$1 expected_version=$2 expected_platform=$3 marker schema mver mplat msha mcommit asset_value
  [[ -d $dir && ! -L $dir ]] || fail "installed version directory is missing or unsafe: $dir"
  marker=$dir/.pira-install-v1
  [[ -f $marker && ! -L $marker ]] || fail "installed version marker is missing: $dir"
  schema=$(marker_value "$marker" schema)
  mver=$(marker_value "$marker" version)
  mplat=$(marker_value "$marker" platform)
  msha=$(marker_value "$marker" sha256)
  mcommit=$(marker_value "$marker" commit)
  asset_value=$(marker_value "$marker" asset)
  [[ $schema == pira-user-install-v1 ]] || fail "unexpected install marker schema in $marker"
  [[ $mver == "$expected_version" ]] || fail "install marker version differs in $marker"
  [[ $mplat == "$expected_platform" ]] || fail "install marker platform differs in $marker"
  [[ $mcommit =~ ^[0-9a-f]{40}$ ]] || fail "install marker commit is invalid in $marker"
  [[ $msha =~ ^[0-9a-f]{64}$ ]] || fail "install marker digest is invalid in $marker"
  [[ $asset_value =~ ^[A-Za-z0-9._-]+$ ]] || fail "install marker asset is invalid in $marker"
  if [[ $expected_platform == linux-amd64 ]]; then
    [[ -x $dir/usr/bin/pira && -x $dir/usr/bin/pira-desktop ]] ||
      fail "installed Linux payload is incomplete: $dir"
  else
    [[ -x $dir/pira && -x $dir/Pira.app/Contents/MacOS/pira-desktop ]] ||
      fail "installed macOS payload is incomplete: $dir"
  fi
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

check_owned_link() {
  local link=$1
  if [[ -e $link || -L $link ]]; then
    [[ -L $link ]] || fail "refusing to overwrite existing file or directory: $link"
    local old
    old=$(readlink "$link" || true)
    case "$old" in
      "$root"/*) ;;
      *) fail "refusing to replace an unmanaged symbolic link: $link -> $old" ;;
    esac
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
  printf '%s\t%s\n' "$applications_dir/io.github.sudosz.pira.desktop" "$root/current/usr/share/applications/io.github.sudosz.pira.desktop"
  printf '%s\t%s\n' "$icons_dir/io.github.sudosz.pira.svg" "$root/current/usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg"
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
  swap_current "$prev_version"
  swap_previous "$cur_version"
  if [[ $target == Linux ]]; then
    if ! "$root/current/usr/bin/pira" --version 2>/dev/null | grep -Fq "$prev_version"; then
      restore_current || true
      restore_previous || true
      fail "rolled-back Pira CLI did not start as $prev_version; restored $cur_version."
    fi
  else
    if ! "$root/current/pira" --version 2>/dev/null | grep -Fq "$prev_version"; then
      restore_current || true
      restore_previous || true
      fail "rolled-back Pira CLI did not start as $prev_version; restored $cur_version."
    fi
  fi
  say "Rolled back Pira to $prev_version (previous version $cur_version retained)."
}

perform_rollback() {
  configure_paths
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
        marker_sha=$(marker_value "$root/versions/$installed_version/.pira-install-v1" sha256)
        [[ $marker_sha == "$asset_sha" ]] ||
          fail "installed Pira $version has a different asset digest; refusing to overwrite. Use --rollback or remove $root manually."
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
  cat > "$stage/.pira-install-v1" <<EOF
schema=pira-user-install-v1
version=$version
commit=$commit
asset=$asset
sha256=$asset_sha
platform=$platform
EOF
  chmod 644 "$stage/.pira-install-v1"

  old_installed_version=$installed_version
  old_current_target=$(readlink "$root/current" 2>/dev/null || true)
  old_previous_target=$(readlink "$root/previous" 2>/dev/null || true)

  mv "$stage" "$version_dir"
  stage=
  created_version_dir=$version_dir
  rollback_needed=1

  swap_current "$version"
  apply_links
  if ! output=$("$root/current/usr/bin/pira" --version 2>&1); then
    fail "installed Pira CLI failed verification: $output"
  fi
  [[ $output == *"$version"* ]] || fail "installed Pira CLI version differs: $output"
  if [[ -n $old_installed_version && $old_installed_version != "$version" ]]; then
    swap_previous "$old_installed_version"
  fi
  rollback_needed=0
  created_version_dir=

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
        marker_sha=$(marker_value "$root/versions/$installed_version/.pira-install-v1" sha256)
        [[ $marker_sha == "$asset_sha" ]] ||
          fail "installed Pira $version has a different asset digest; refusing to overwrite. Use --rollback or remove $root manually."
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
  cp -Rp "$work/macos-extract/." "$stage/"
  cat > "$stage/.pira-install-v1" <<EOF
schema=pira-user-install-v1
version=$version
commit=$commit
asset=$asset
sha256=$asset_sha
platform=$platform
EOF
  chmod 644 "$stage/.pira-install-v1"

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
  if [[ $rollback == 1 ]]; then
    perform_rollback
    trap - EXIT
    exit 0
  fi
  require_tools
  prepare_work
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
