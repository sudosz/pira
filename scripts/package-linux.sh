#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
umask 022
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"
profile=${PIRA_PROFILE:-release}
case "$profile" in release|debug) ;; *) echo 'PIRA_PROFILE must be release or debug' >&2; exit 2 ;; esac
out=${1:-"$root/dist"}
mkdir -p -- "$out"
out=$(realpath -- "$out")
version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+$ ]] || {
  echo 'This packager only produces alpha artifacts' >&2; exit 2;
}
arch=$(dpkg --print-architecture)
case "$arch" in amd64|arm64) ;; *) echo "Unsupported architecture: $arch" >&2; exit 2 ;; esac
release_id="pira-${version}-linux-${arch}"
deb_version="${version/-alpha./~alpha.}"
if [[ "$profile" == debug ]]; then
  release_id+="-local-debug"
  deb_version+="+localdebug"
fi
for binary in pira pira-desktop; do
  test -x "$root/target/$profile/$binary" || { echo "Missing binary: $binary ($profile)" >&2; exit 1; }
done
test ! -e "$out/$release_id.tar.gz" && test ! -e "$out/$release_id.deb" && test ! -e "$out/SHA256SUMS" || {
  echo "Destination already contains a package or checksum file" >&2; exit 1;
}
work=$(mktemp -d -- "$out/.pira-package.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
stage="$work/$release_id"
install -Dm755 "$root/target/$profile/pira" "$stage/usr/bin/pira"
install -Dm755 "$root/target/$profile/pira-desktop" "$stage/usr/bin/pira-desktop"
strip --strip-unneeded "$stage/usr/bin/pira" "$stage/usr/bin/pira-desktop"
install -Dm644 packaging/linux/io.github.sudosz.pira.desktop "$stage/usr/share/applications/io.github.sudosz.pira.desktop"
install -Dm644 packaging/linux/io.github.sudosz.pira.svg "$stage/usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg"
for doc in README.md CHANGELOG.md LICENSE LICENSE-APACHE; do
  install -Dm644 "$doc" "$stage/usr/share/doc/pira/$doc"
done
install -Dm644 docs/licenses/MIT-legacy.txt "$stage/usr/share/doc/pira/MIT-legacy.txt"
install -Dm644 docs/licensing.md "$stage/usr/share/doc/pira/licensing.md"
# Every bundled font notice is part of the strict package inventory.
# Never expand a glob that silently changes the package payload.
for notice in Inter-OFL.txt JetBrainsMono-OFL.txt Vazirmatn-OFL.txt; do
  install -Dm644 "$root/apps/desktop/fonts/$notice" "$stage/usr/share/doc/pira/$notice"
done
SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}
export SOURCE_DATE_EPOCH
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$SOURCE_DATE_EPOCH" -C "$work" -cf - "$release_id" | gzip -n > "$work/$release_id.tar.gz"
install -d -m755 "$stage/DEBIAN"
cat > "$stage/DEBIAN/control" <<EOF
Package: pira
Version: $deb_version
Section: utils
Priority: optional
Architecture: $arch
Maintainer: Pira maintainers
Depends: libc6 (>= 2.39), libgcc-s1, libxcb1, libxkbcommon0, libxkbcommon-x11-0
Recommends: fonts-dejavu-core, libvulkan1, mesa-vulkan-drivers
Homepage: https://github.com/sudosz/pira
Description: Native storage workspace (alpha)
 Scan and compare files without automatic cleanup or telemetry.
EOF
chmod 0644 "$stage/DEBIAN/control"
dpkg-deb --root-owner-group --build "$stage" "$work/$release_id.deb"
(
  cd "$work"
  sha256sum "$release_id.deb" "$release_id.tar.gz" > SHA256SUMS
  sha256sum -c SHA256SUMS
)
for artifact in "$release_id.deb" "$release_id.tar.gz" SHA256SUMS; do
  # Same-filesystem hard links make publication of each file refuse clobbering atomically.
  ln -- "$work/$artifact" "$out/$artifact"
done
