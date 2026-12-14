#!/usr/bin/env bash
set -euo pipefail
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config libfontconfig-dev libwayland-dev libxkbcommon-dev \
  libxcb1-dev libvulkan-dev libssl-dev libxkbcommon-x11-dev libxcb-render0-dev \
  libxcb-shape0-dev libxcb-xfixes0-dev xvfb xauth xdotool mesa-vulkan-drivers
