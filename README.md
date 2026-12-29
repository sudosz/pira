<h1 align="center"><img src="docs/brand/pira-hero.svg" width="740" alt="Pira"></h1>

<p align="center">
  <a href="docs/ci.md"><img src="docs/badges/validation.svg" alt="CI and validation details"></a>
  <a href="#try-the-alpha"><img src="docs/badges/stage.svg" alt="Stage: alpha"></a>
  <a href="docs/platform-support.md"><img src="docs/badges/platform.svg" alt="CI targets: Linux, macOS Intel and Windows"></a>
  <a href="rust-toolchain.toml"><img src="docs/badges/rust.svg" alt="Pinned Rust toolchain: 1.100.1"></a>
  <a href="LICENSE"><img src="docs/badges/license.svg" alt="License: GPL-3.0-only"></a>
</p>

**See what takes up space before you change anything.**

Pira is a native, local-first storage workspace and disk-usage explorer. Inspect a drive or a selected folder, find what is taking up space, and review what to copy or clean up before changing any files. No account is needed for local use. This is an **early alpha**: Linux x86-64 has the broadest desktop test coverage; other targets are at earlier stages.

[Try the alpha](#try-the-alpha) · [User guide](docs/usage.md) · [Platform support](docs/platform-support.md) · [Report a bug](https://github.com/sudosz/pira/issues/new?template=bug_report.yml)

![Pira on Linux: a sortable file list with the Properties panel open on a sample file](docs/screenshots/files-details.jpg)

## What you can do

- **Explore storage.** Drill into rings or a treemap, sort files by name, extension, category, size or date, select all matching files without changing them, and inspect their properties. File-type hints include AI model formats, compiled libraries, fonts, databases and disk images, without reading file contents. **Space by purpose** separates recognized personal, app, cache, system and developer locations from file types, without counting a file twice. Ranked folders show their share of indexed space; the file-size chart opens the indexed files in any size range; open the scan status to review grouped read issues and copy affected paths. On Linux, browse a folder without scanning it first, page through large folders, filter loaded names, sort folders first, and toggle dotfiles. Windows has a separate experimental CLI for a selected fixed NTFS volume root, not a desktop file browser. [Explore files](docs/usage.md#try-the-alpha)
- **Find what changed.** Compare folders with separate count and logical-byte totals for each difference, review duplicate candidates, and on Linux choose a keeper before reviewing one eligible copy for Trash. Keep opt-in space history to see how much a folder grows, or a searchable local catalog of file metadata. A size match isn't proof that two files are identical; moving a file to Trash does not immediately reclaim space. The CLI can separately flag [possible copy-name variants](docs/usage.md#review-possible-copy-name-variants-cli) without reading contents or suggesting removal. [Byte-check duplicate candidates](docs/usage.md#byte-check-a-duplicate-group-before-choosing-what-to-keep)
- **Copy and verify.** Review a mix of files and folders, copy without overwriting, or compare two existing files by content. On Linux, explicitly move and undo one eligible file on the same filesystem. [Transfers](docs/usage.md#copy-selected-files-without-overwriting)
- **Inspect and verify files.** On Linux, inspect ZIP member metadata in Properties and separately review and verify one supported member’s CRC without extracting data, calculate a selected indexed file’s SHA-256 or BLAKE3 checksum, and generate or verify bounded checksum manifests through the CLI. [Checksum manifests](docs/usage.md#check-a-set-of-files-against-a-manifest-linux)
- **Check before acting.** Inspect cleanup suggestions and why they matched, including Vite, Ruff and pytest cache candidates backed by indexed project markers. Cleanup groups show indexed logical bytes, not a promise of space reclaimed. Linux has separately reviewed actions for supported individual files. Read a selected folder’s filesystem capacity without rescanning the workspace, and check disk health where telemetry is available; missing readings aren't a health verdict. [Safety and permissions](docs/permission-model.md)
- **Organize and back up.** Preview names and category rules, browse pinned SFTP connections and summarize loaded folders without reconnecting, or use an existing local restic repository to back up, browse snapshot metadata from the desktop or CLI, and restore on Linux. Preview Linux scheduling details and inspect existing Pira timer status without activating a scheduler. [Organizer](docs/usage.md#preview-numbered-filenames) · [Backups](docs/usage.md#back-up-and-restore-locally)
- **Inspect installed software.** Tools can list and search Linux desktop application descriptors with bounded local icons, and search installed package metadata in a separate aligned list. Windows has an experimental, read-only program inventory validated through native UI Automation on a disposable Windows runner. Neither inventory launches or uninstalls apps. Optional PATH tools are checked only on request. [User guide](docs/usage.md)

## Try the alpha

Download [Pira v0.1.0-alpha.4](https://github.com/sudosz/pira/releases/tag/v0.1.0-alpha.4), the immutable early-alpha release. Linux x86-64 packages, Windows x86-64 portable archives, and macOS Intel and Apple Silicon archives are available. All four target builds passed their scoped native checks; Linux still has the broadest desktop coverage. Verify the published SHA-256 and signed artifact manifest. Windows executables and macOS archives are not Authenticode-signed or notarized. Native MSI and DMG wrappers are separate from this immutable release and remain pending native installer verification; the portable downloads above are the available Windows and macOS packages. For exact coverage and platform limitations, see [platform support](docs/platform-support.md).

### Install or update

Linux (Debian/Ubuntu x86-64) and macOS (Intel/Apple Silicon with Homebrew):

```sh
s=$(curl -fsSL https://raw.githubusercontent.com/sudosz/pira/main/install.sh) && [[ $s == '#!'* ]] && bash -c "$s" -- --alpha
```

Windows x64 (PowerShell):

```powershell
$s=(iwr -useb https://raw.githubusercontent.com/sudosz/pira/main/install-alpha.ps1 -ErrorAction Stop).Content; if ([string]::IsNullOrWhiteSpace($s)) { throw 'Empty installer response' }; iex $s
```

Rerun the same command to install the version pinned by the reviewed script or update an older installation. The explicit `install-alpha.ps1` filename opts into early alpha; the compact command runs downloaded code in the active PowerShell session. Prefer downloading and inspecting it before running the file under normal execution policy. Review the [Bash script](install.sh) or [PowerShell script](install-alpha.ps1) before execution; `--review` / `-Review` verifies the pinned package without installing it. The scripts pin exact immutable release SHA-256 values. Linux uses APT's normal confirmation, macOS uses the owner-maintained [Homebrew tap](https://github.com/sudosz/homebrew-pira), and Windows installs versioned portable files per user and a Start menu shortcut without elevation. Native Windows/macOS bootstrap installation is not yet independently tested; native publisher signing/notarization is unavailable. Follow normal OS security checks. The [existing installer repository](https://github.com/sudosz/pira-install) remains available during migration.

To build from source, start with **Ubuntu 24.04 x86-64** and a desktop session, Git, and Rustup. Follow the [Ubuntu 24.04 desktop build prerequisites](docs/build-from-source.md), then build the supported default branch as your regular user. If reviewing an unmerged change, use that reviewed checkout instead:

```sh
git clone https://github.com/sudosz/pira.git
cd pira
cargo run --locked -p pira-desktop
```

The first build may download dependencies and compiles the desktop; it is not an installer. Choose **Try sample** to explore without scanning your files, or **Scan folder** to inspect a location you choose. Follow live scan activity and real counts. Long-running operations report measured progress when a total is known and an activity indicator when it is not. Start with a small folder. Press **Ctrl+F** (**⌘F** on Mac) in Files to search the index, or **Ctrl+K** (**⌘K** on Mac) to jump to a section.

Prefer the command line? From the same checkout, run a read-only scan:

```sh
cargo run --locked -p pira-cli -- scan /path/to/folder
# Summary only, without retaining file rows or estimating allocated bytes
cargo run --locked -p pira-cli -- scan /path/to/folder --summary
```

## Performance

Measured on verified Linux builds, with reproducible synthetic fixtures:

| Measurement | Result |
| --- | ---: |
| Full inventory, 200,000 mixed-extension files | 506 ms median, 54 MiB peak RSS |
| Logical-only summary, same fixture | 207 ms median, 3.4 MiB peak RSS |
| Indexed path matching, 200,000 lowercase ASCII paths | 28–34% less CPU time than the previous matcher |
| Native desktop warm startup (five launches) | 164 ms median |
| Native desktop idle, 10 minutes | 0.31% of one CPU core; 97 MiB median private memory |

The buffered full-inventory path reduced median time by **46%** and peak RSS by **77%** with exactly the same report. The summary omits per-file rows and allocation estimates. Indexed path matching is a CPU-only microbenchmark with identical results, not end-to-end search or scan latency. The scan benchmark used RAM-backed scratch, and the desktop test used a RAM-backed executable and isolated software-rendered X11; neither claims physical-disk throughput, cold-start time, or cross-platform parity. [Method, exact commits, and raw samples](docs/performance.md).

## Know the limits

A scan doesn't delete files. Cleanup suggestions are a preview, and supported file changes have a separate review. A partial scan may miss files, and apparent file size isn't the space you can necessarily reclaim. SFTP browsing is read-only; it does not transfer remote files. Backups require a trusted restic installation and an existing repository for desktop use. Retention and scheduling are previews, not automatic pruning or timers installed by Pira. Pira is not a disk repair or secure-erase utility.

- [Using Pira](docs/usage.md): file actions, transfers, backups, remotes, and CLI examples
- [Safety and permissions](docs/permission-model.md) · [Cleanup design](docs/cleanup-design.md)
- [Validation and packaging](docs/ci.md) · [Performance notes](docs/performance.md)

## Contribute

[Contribution guide](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [Feature requests](https://github.com/sudosz/pira/issues/new?template=feature_request.yml) · [Private security reporting](SECURITY.md)

## License

Original Pira code at this revision is licensed under [GPL-3.0-only](LICENSE). Earlier published revisions and third-party components keep their original licenses. See [licensing and corresponding source](docs/licensing.md).
