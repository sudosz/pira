# Build Pira from source on Ubuntu 24.04

This recipe is for Ubuntu 24.04 x86-64 with a desktop session. It installs
build dependencies, not Pira. The application itself runs as your normal user.
See [platform support](platform-support.md) for other environments.

Install Git and [Rustup](https://rustup.rs/) if you do not already have them.
The repository's [toolchain file](../rust-toolchain.toml) selects the Rust
version when you run Cargo in the checkout; don't switch your global default.

On Ubuntu, install the native libraries used by the
[Linux build job](../scripts/ci/linux-deps.sh):

```sh
sudo apt update
sudo apt install git build-essential pkg-config libfontconfig-dev libwayland-dev \
  libxkbcommon-dev libxcb1-dev libvulkan-dev libssl-dev libxkbcommon-x11-dev \
  libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
```

Follow the [quick start](../README.md#try-the-alpha). After launching, **Try
sample** lets you explore without choosing or scanning one of your folders.
The CLI does not need a graphical session or the desktop libraries.
