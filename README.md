<h1 align="center"><img src="docs/brand/pira-hero.svg" width="740" alt="Pira"></h1>

<p align="center">
  <a href="docs/ci.md"><img src="docs/badges/validation.svg" alt="CI and validation details"></a>
  <a href="#try-the-alpha"><img src="docs/badges/stage.svg" alt="Stage: alpha"></a>
  <a href="docs/platform-support.md"><img src="docs/badges/platform.svg" alt="CI targets: Linux, macOS Intel and Windows"></a>
  <a href="rust-toolchain.toml"><img src="docs/badges/rust.svg" alt="Pinned Rust toolchain: 1.100.1"></a>
  <a href="LICENSE"><img src="docs/badges/license.svg" alt="License: GPL-3.0-only"></a>
</p>

**See what takes up space before you change anything.**

Pira is a native, local-first storage workspace. Inspect a full drive or a single folder, find what's taking up space, and review what to copy or clean up before changing any files. No account is needed for local use.

[Try the alpha](#try-the-alpha) · [User guide](docs/usage.md) · [Platform support](docs/platform-support.md) · [Report a bug](https://github.com/sudosz/pira/issues/new?template=bug_report.yml)

![Pira on Linux: a sortable file list with the Properties panel open on a sample file](docs/screenshots/files-details.jpg)

## What you can do

- **Explore storage.** Drill into rings or a treemap, sort the largest files, and look up categories and sizes. On Linux, browse a folder without scanning it first.
- **Find what changed.** Compare folders, review duplicate candidates, or keep opt-in space history and a searchable local catalog. A size match isn't proof that two files are identical.
- **Copy and verify.** Review a mix of files and folders, copy to a new location without overwriting, or compare two existing files by content. [Transfer guide](docs/usage.md#copy-selected-files-without-overwriting)
- **Check before acting.** Inspect cleanup suggestions and why they matched. Check disk health where telemetry is available; missing readings aren't a health verdict.

## Try the alpha

The desktop is tested on **Linux x86-64**. Windows and Intel Mac have build and CLI checks, not equivalent desktop or installer coverage. See [platform support](docs/platform-support.md) for details.

There is no public one-command installer or signed release yet. Follow the [Ubuntu 24.04 desktop build prerequisites](docs/build-from-source.md), then try the experimental branch:

```sh
git clone --branch feat/pira-alpha-compare https://github.com/sudosz/pira.git
cd pira
cargo run --locked -p pira-desktop
```

Choose **Try sample** to explore without scanning your files, or **Scan a folder** to inspect a location you choose. Press **Ctrl+K** (**⌘K** on Mac) to jump to a section.

Prefer the command line? From the same checkout, run a read-only scan:

```sh
cargo run --locked -p pira-cli -- scan /path/to/folder
```

## Know the limits

A scan doesn't delete files. Cleanup suggestions are a preview, and supported file changes have a separate review. A partial scan may miss files, and apparent file size isn't the space you can necessarily reclaim. Remote browsing is read-only; it doesn't transfer remote files. The CLI can [review local backup paths](docs/usage.md#back-up-and-restore-locally) without starting restic, and can back up or restore explicitly. Pira does not configure the experimental Linux scheduler.

- [Using Pira](docs/usage.md): file actions, transfers, backups, remotes, and CLI examples
- [Safety and permissions](docs/permission-model.md) · [Cleanup design](docs/cleanup-design.md)
- [Validation and packaging](docs/ci.md) · [Performance notes](docs/performance.md)

## Contribute

[Contribution guide](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [Feature requests](https://github.com/sudosz/pira/issues/new?template=feature_request.yml) · [Private security reporting](SECURITY.md)

## License

Original Pira code at this revision is licensed under [GPL-3.0-only](LICENSE). Earlier published revisions and third-party components keep their original licenses. See [licensing and corresponding source](docs/licensing.md).
