# Pira

**Make room for what matters.**

Pira is a native, local-first storage workspace written in Rust and GPUI. It is built to help you understand what occupies your drives before you change anything.

> **Early development alpha.** Pira is not a production-ready cleaner. Cleanup is currently preview-only. Windows and macOS are targets, not verified releases.

![Pira overview in dark mode, using synthetic sparse-file fixtures](docs/screenshots/overview-dark.png)

[Light appearance](docs/screenshots/overview-light.png) · [File view](docs/screenshots/files.png)

## Try the development build

Install Rust and the native [GPUI prerequisites](https://gpui.rs/docs/installation/), then:

```sh
git clone https://github.com/sudosz/pira.git
cd pira
cargo run --locked -p pira-desktop -- /path/to/folder
```

Or use the standalone CLI:

```sh
cargo install --locked --path apps/cli
pira scan /path/to/folder
pira duplicates /path/to/folder
pira clean /path/to/folder --dry-run
pira snapshot /path/to/folder inventory.json
pira diff before.json after.json
pira copy source.zip destination.zip
pira compare /path/to/first /path/to/second
pira packages
pira doctor
```

The scanner does not follow symbolic links by default. Logical size is not reclaimable space. The cleanup preview never deletes files. Copy refuses to overwrite an existing destination. The inventory snapshot records metadata, not file contents; it is not a backup.

In the desktop app, choose the first folder, open **Compare**, then choose the second folder. You can also launch directly with `cargo run --locked -p pira-desktop -- --compare FIRST SECOND`. Comparison checks file paths and sizes; it does not change either folder or treat matching sizes as proof of equal contents. Links and other excluded entries are not compared. The sidebar can turn off decorative transitions.

The CLI also supports local encrypted backup and verified restore through **restic**, and read-only listing of direct SFTP remotes through **rclone** with a pinned `known_hosts` file. These tools are optional; run `pira backup --help` or `pira remote --help` for their interfaces. The backup repository and password file must be outside the source folder. Use a fresh restore destination; inspect it before using it if restore reports an error. Remote writes are not enabled.

## Optional Linux alpha tools

- `pira sync SRC DST` is a read-only preview. After reviewing paths and sizes, repeat the same command with `--approve TOKEN` to copy only missing, non-hidden regular files directly inside the source. It does not recurse, overwrite, mirror or delete, and refuses a changed plan. Requires kernel and filesystem support for scoped file opening and anonymous temporary files.
- `pira quarantine-cargo PROJECT file.d` previews one generated dep-info file directly under a conventional Cargo `target/debug`. To move it after review, repeat with `--approve TOKEN`. `pira restore-cargo PROJECT RECEIPT` restores it if the name is still free. Quarantine is reversible, not a space-reclamation claim. It refuses an active Cargo build and is not a general cache cleaner.
- `pira packages` lists installed packages through dpkg or pacman. The pacman provider can show orphan candidates with `--orphans`; Pira does not remove or update packages.

## Linux alpha packaging

On Debian/Ubuntu with the native build prerequisites, run:

```sh
cargo build --release --locked -p pira-cli -p pira-desktop
bash scripts/package-linux.sh /path/to/empty/output
(cd /path/to/empty/output && sha256sum -c SHA256SUMS)
```

The script creates an unsigned local Debian package and tar archive, with application launcher, icon and license notices. Pira CI builds and smoke-tests these unsigned Linux artifacts after source, dependency and Linux checks pass. The separate cross-platform merge gate still requires Windows and macOS. See [CI and release dry-runs](docs/ci.md). The workflow does not create a public release. The artifacts are alpha builds, not stable installers for Windows or macOS.

## Development

```sh
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo check --locked -p pira-desktop
# Optional integration tests, with restic and rclone on PATH:
cargo test --locked -p pira-cli --test cli -- --ignored
```

The CLI and core can build without GPUI. Signed release packages are not yet available.

## License

MIT OR Apache-2.0, at your option, for original Pira code. Third-party dependencies retain their own licenses.
