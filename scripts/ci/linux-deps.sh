#!/usr/bin/env bash
set -euo pipefail

build=(
  build-essential pkg-config libfontconfig-dev libwayland-dev libxkbcommon-dev
  libxcb1-dev libvulkan-dev libssl-dev libxkbcommon-x11-dev libxcb-render0-dev
  libxcb-shape0-dev libxcb-xfixes0-dev
)
smoke=(xvfb xauth xdotool)
operation=(install)
case "${1:-native}" in
  native) packages=("${build[@]}" "${smoke[@]}" mesa-vulkan-drivers) ;;
  platform) packages=("${build[@]}" "${smoke[@]}" mesa-vulkan-drivers restic) ;;
  package) packages=("${build[@]}") ;;
  explorer) packages=(imagemagick tesseract-ocr xclip) ;;
  transfer-verify) packages=(imagemagick tesseract-ocr dbus-daemon libglib2.0-bin at-spi2-core python3-gi gir1.2-atspi-2.0 python3-pyflakes) ;;
  consumer)
    dir=${2:?pass the verified artifact directory}
    shopt -s nullglob
    debs=("$dir"/*.deb)
    if [[ ${#debs[@]} != 1 || $(dpkg-deb --field "${debs[0]}" Package) != pira ||
          $(dpkg-deb --field "${debs[0]}" Architecture) != "$(dpkg --print-architecture)" ]]; then
      echo 'Expected exactly one Pira package matching the runner architecture.' >&2
      exit 1
    fi
    depends=$(dpkg-deb --field "${debs[0]}" Depends)
    recommends=$(dpkg-deb --field "${debs[0]}" Recommends)
    # Make the smoke renderer's recommended runtime available without installing Pira itself.
    # This runner still validates extracted artifacts; the clean lifecycle tests real installation.
    : "${depends:?Pira package is missing runtime dependencies}"
    operation=(satisfy --no-remove)
    packages=("$depends" "${smoke[@]}")
    if [[ -n $recommends ]]; then packages+=("$recommends"); fi
    ;;
  *) echo 'Expected native, platform, package, explorer, transfer-verify or consumer' >&2; exit 2 ;;
esac

apt_options=()
if [[ ${GITHUB_ACTIONS:-} == true && ${RUNNER_ENVIRONMENT:-} == github-hosted ]]; then
  # Keep the runner's Ubuntu mirror failover and keyring, not unrelated vendor feeds.
  # Reject unexpected Noble source stanzas instead of falling back to all sources.
  sources=/etc/apt/sources.list.d/ubuntu.sources
  if [[ ! -f $sources || ! -r $sources || ! -s $sources ]] || ! awk '
    function finish() {
      if (active && !(deb && uri && suite && key && components)) bad = 1
      active = deb = uri = suite = key = components = 0
    }
    /^[[:space:]]*#/ { next }
    !NF { finish(); next }
    { active = 1; field = tolower($1) }
    field == "types:" && $2 == "deb" { deb = 1; next }
    field == "uris:" && NF == 2 && ($2 == "mirror+file:/etc/apt/apt-mirrors.txt" ||
      $2 ~ /^https?:\/\/(([a-zA-Z0-9-]+\.)*archive|security)\.ubuntu\.com\/ubuntu\/?$/) { uri = 1; next }
    field == "suites:" && NF > 1 {
      for (i = 2; i <= NF; i++) {
        if ($i !~ /^noble(-(updates|backports|security))?$/) bad = 1
        if ($i == "noble") base = 1
      }
      suite = 1; next
    }
    field == "signed-by:" && NF == 2 && $2 == "/usr/share/keyrings/ubuntu-archive-keyring.gpg" { key = 1; next }
    field == "components:" && NF > 1 { components = 1; next }
    field == "architectures:" || (field == "enabled:" && tolower($2) == "yes") { next }
    { bad = 1 }
    END { finish(); exit (bad || !base) }
  ' "$sources"; then
    echo "Expected signed Ubuntu 24.04 archive sources in $sources" >&2
    exit 1
  fi
  apt_options=(
    -o "Dir::Etc::sourcelist=$sources" -o Dir::Etc::sourceparts=-
    -o APT::Get::List-Cleanup=false -o APT::Update::Error-Mode=any
  )
fi
sudo apt-get "${apt_options[@]}" update
sudo apt-get "${apt_options[@]}" "${operation[@]}" -y --no-install-recommends -- "${packages[@]}"
