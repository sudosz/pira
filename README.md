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
pira doctor
```

The scanner does not follow symbolic links by default. Logical size is not reclaimable space. The cleanup preview never deletes files. Copy refuses to overwrite an existing destination. The inventory snapshot records metadata, not file contents; it is not a backup.

In the desktop app, choose the first folder, open **Compare**, then choose the second folder. You can also launch directly with `cargo run --locked -p pira-desktop -- --compare FIRST SECOND`. Comparison checks file paths and sizes; it does not change either folder or treat matching sizes as proof of equal contents. Links and other excluded entries are not compared. The sidebar can turn off decorative transitions.

The CLI also supports local encrypted backup and verified restore through **restic**, and read-only listing of direct SFTP remotes through **rclone** with a pinned `known_hosts` file. These tools are optional; run `pira backup --help` or `pira remote --help` for their interfaces. The backup repository and password file must be outside the source folder. Use a fresh restore destination; inspect it before using it if restore reports an error. Synchronization and remote writes are not enabled.

## Development

```sh
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo check --locked -p pira-desktop
# Optional integration tests, with restic and rclone on PATH:
cargo test --locked -p pira-cli --test cli -- --ignored
```

The CLI and core can build without GPUI. Native package installers and releases are not yet available.

## License

MIT OR Apache-2.0, at your option, for original Pira code. Third-party dependencies retain their own licenses.
