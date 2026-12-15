#!/usr/bin/env bash
set -euo pipefail

packages=(
  build-essential pkg-config libfontconfig-dev libwayland-dev libxkbcommon-dev
  libxcb1-dev libvulkan-dev libssl-dev libxkbcommon-x11-dev libxcb-render0-dev
  libxcb-shape0-dev libxcb-xfixes0-dev xvfb xauth xdotool mesa-vulkan-drivers
)
case "${1:-native}" in
  native) ;;
  platform) packages+=(restic) ;;
  explorer) packages=(imagemagick tesseract-ocr) ;;
  *) echo 'Expected native, platform or explorer' >&2; exit 2 ;;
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
sudo apt-get "${apt_options[@]}" install -y --no-install-recommends "${packages[@]}"
