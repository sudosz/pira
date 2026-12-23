#!/usr/bin/env bash
# Review an independently pinned older package or rehearse its real upgrade in CI.
set -euo pipefail
export LC_ALL=C
script=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
root=$(cd -- "$script/../.." && pwd)
fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 5 ]] || fail 'Usage: verify-linux-upgrade.sh review|preflight|accept BASELINE_DEB BASELINE_SHA256 CANDIDATE_DIR CANDIDATE_COMMIT'
phase=$1
baseline=$2
baseline_pin=$3
bundle=$4
commit=$5
case "$phase" in
  review|preflight) ;;
  accept)
    [[ ${PIRA_TEST_DISPOSABLE:-} == 1 && $EUID == 0 &&
       ( -f /.dockerenv || -f /run/.containerenv ) ]] &&
      grep -Fxq 'ID=ubuntu' /etc/os-release &&
      grep -Fxq 'VERSION_ID="24.04"' /etc/os-release ||
      fail 'Upgrade acceptance requires an explicitly disposable Ubuntu 24.04 container.'
    ;;
  *) fail 'Expected review, preflight or accept.' ;;
esac
[[ "$baseline_pin" =~ ^[0-9a-f]{64}$ && ! -L "$baseline" && -f "$baseline" && -s "$baseline" ]] ||
  fail 'Expected a regular baseline package and its independently obtained SHA-256.'
baseline=$(realpath -e -- "$baseline")
actual=$(sha256sum < "$baseline")
[[ ${actual%% *} == "$baseline_pin" ]] || fail 'Baseline package hash differs from the independent pin.'
bash "$script/verify-linux-inventory.sh" "$bundle" "$commit"
bundle=$(realpath -e -- "$bundle")
arch=$(dpkg --print-architecture)
[[ "$arch" == amd64 ]] || fail 'Upgrade acceptance covers Ubuntu amd64 only.'
workspace_version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\([^"]*\)"$/\1/p' "$root/Cargo.toml")
new_version=${workspace_version/-alpha./~alpha.}
candidate="$bundle/pira-$workspace_version-linux-$arch.deb"
package_version() {
  local package=$1
  [[ $(dpkg-deb --field "$package" Package) == pira &&
     $(dpkg-deb --field "$package" Architecture) == "$arch" ]] ||
    fail 'Both packages must be Pira for the native architecture.'
  dpkg-deb --field "$package" Version
}
old_version=$(package_version "$baseline")
[[ "$old_version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(~alpha\.[0-9]+)?$ &&
   $(package_version "$candidate") == "$new_version" ]] ||
  fail 'Package versions must match the supported baseline and current workspace version.'
dpkg --compare-versions "$old_version" lt "$new_version" ||
  fail 'The authentic baseline must be strictly older; a reinstall is not an upgrade.'
printf 'Reviewed Pira amd64 package pair: %s -> %s.\n' "$old_version" "$new_version"
[[ "$phase" != review ]] || exit 0

# Preflight checks the exact staged pair without APT or a user lookup.
umask 077
work=$(mktemp -d)
legacy=
system=
cleanup() {
  [[ -z "$legacy" ]] || rm -rf -- "$legacy"
  [[ -z "$system" ]] || rm -rf -- "$system"
  rm -rf -- "$work"
}
trap cleanup EXIT
mkdir "$work/packages"
staged_candidate="$work/packages/${candidate##*/}"
# Use private copies of the reviewed bytes. The candidate digest is read from
# the exact allowlisted manifest verified above, never used as a path.
recorded=$(awk -v name="${candidate##*/}" '$2 == name { print $1 }' "$bundle/SHA256SUMS")
[[ "$recorded" =~ ^[0-9a-f]{64}$ ]] || fail 'Missing verified candidate digest.'
install -m 644 -- "$baseline" "$work/packages/baseline.deb"
install -m 644 -- "$candidate" "$staged_candidate"
(
  cd -- "$work/packages"
  printf '%s  baseline.deb\n%s  %s\n' "$baseline_pin" "$recorded" "${staged_candidate##*/}" |
    sha256sum --strict --check
)
# Check the copies APT will actually open. No maintainer scripts or other
# control members are needed for either version of this application.
for pkg in "$work/packages/baseline.deb" "$staged_candidate"; do
  python3 "$root/scripts/release/deb_control.py" "$pkg"
done
# Keep the portable pair in the same private staging area so the comparison
# operates on checked bytes, not on filenames a caller can redirect later.
portable="$bundle/pira-$workspace_version-linux-$arch.tar.gz"
portable_pin=$(awk -v name="${portable##*/}" '$2 == name { print $1 }' "$bundle/SHA256SUMS")
[[ "$portable_pin" =~ ^[0-9a-f]{64}$ ]] || fail 'Missing verified portable digest.'
staged_portable="$work/${portable##*/}"
install -m 600 -- "$portable" "$staged_portable"
printf '%s  %s\n' "$portable_pin" "$staged_portable" | sha256sum --strict --check --status
python3 "$script/verify-linux-payload.py" "$staged_candidate" "$staged_portable"
[[ "$phase" == accept ]] || exit 0

# Only disposable acceptance makes the checked copies available to APT.
paths=(usr/bin/pira usr/bin/pira-desktop
       usr/share/applications/io.github.sudosz.pira.desktop
       usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg)
[[ -z $(dpkg-query -W -f='${db:Status-Status}' pira 2>/dev/null || true) ]] ||
  fail 'The disposable container already knows a Pira package.'
for path in "${paths[@]}"; do
  [[ ! -e "/$path" && ! -L "/$path" ]] || fail "Pira files already exist: /$path"
done
# Verify opens every directory in a path for reading. The APT staging
# directory is search-only for non-root users, so keep both fixture homes
# directly under /tmp, like the clean-install rehearsal.
legacy=$(mktemp -d -- /tmp/pira-apt-upgrade-legacy.XXXXXX)
system=$(mktemp -d -- /tmp/pira-apt-upgrade-system.XXXXXX)
chown nobody:nogroup "$legacy" "$system"
chmod 0711 "$work"
chmod 0755 "$work/packages"
dpkg_status_version() {
  [[ $(dpkg-query -W -f='${db:Status-Status}' pira) == installed ]] &&
    [[ $(dpkg-query -W -f='${Version}' pira) == "$1" ]]
}
assert_package_files() {
  local expected_archive=$1 path
  # Compare each installed file with the exact verified .deb, not merely the
  # package database which could say upgraded while stale files still exist.
  for path in "${paths[@]}"; do
    local owned
    owned=$(dpkg-query -S "/$path")
    [[ "$owned" == "pira: /$path" && -f "/$path" && ! -L "/$path" ]] ||
      fail "Missing installed package file: /$path"
  done
  python3 "$script/verify-linux-installed-payload.py" "$expected_archive" /
}
lifecycle="$script/verify-linux-install.sh"
as_test_user() { runuser -u nobody -- bash "$lifecycle" "$1" "$2"; }
launch_and_check_preferences() {
  local home
  for home in "$legacy" "$system"; do
    as_test_user desktop "$home"
    as_test_user retained "$home"
  done
}

export DEBIAN_FRONTEND=noninteractive
as_test_user prepare "$legacy"
as_test_user prepare-system "$system"
apt-get update
apt-get -y --no-remove install "$work/packages/baseline.deb"
dpkg_status_version "$old_version" || fail 'APT did not install the exact baseline version.'
assert_package_files "$work/packages/baseline.deb"
as_test_user cli-baseline "$legacy"
apt-get -y --no-install-recommends install xvfb xauth xdotool desktop-file-utils libglib2.0-bin
bash "$lifecycle" prepare-x11
launch_and_check_preferences
apt-get -y --no-remove install "$staged_candidate"
dpkg_status_version "$new_version" || fail 'APT did not replace the baseline with the exact candidate version.'
assert_package_files "$staged_candidate"
as_test_user cli "$legacy"
launch_and_check_preferences
bash "$lifecycle" purge
as_test_user retained "$legacy"
as_test_user retained "$system"
printf '%s\n' 'APT upgraded Pira in place; installed bytes, unprivileged CLI and launcher, synthetic preferences, and purge passed.'
