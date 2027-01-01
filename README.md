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

[Pira v0.1.0-alpha.4](https://github.com/sudosz/pira/releases/tag/v0.1.0-alpha.4) is the current immutable application pre-release. It includes a Debian package and portable archive for Linux x64, a Windows x64 portable ZIP, and Intel and Apple Silicon macOS archives. The [native installer companion](https://github.com/sudosz/pira/releases/tag/v0.1.0-alpha.4-installers.1) adds rehearsal-built unsigned Windows x64 MSI and macOS DMG wrappers for both Mac architectures without changing the application binaries; these are not standard-user bootstrap acceptance or publisher signing.

The canonical user-local installers live at the repository root on `main`: `install.sh` for Linux and macOS and `install.ps1` for Windows. The legacy [pira-install](https://github.com/sudosz/pira-install) repository is superseded; its README commands are outdated Debian/APT and Homebrew/Scoop-era instructions and must not be substituted for the canonical commands below. Older installer URLs remain available for compatibility but are not required for new installs.

> [!IMPORTANT]
> Early alpha. Linux has the broadest desktop test coverage. Native Windows and macOS installer checks passed in their scoped rehearsals, but the installers have no Windows Authenticode or Apple Developer ID signing/notarization. The one-command platform bootstraps have not been independently installed on their native Windows or macOS operating systems. Branded icon assets are absent from the Alpha.4 Windows ZIP and macOS app bundle; those shortcuts and app bundles use platform defaults until signed icon sources are added. Follow normal OS trust checks and do not bypass warnings.

### Install or update

One command works on Linux x86-64 (glibc 2.39+ and required runtime libraries), macOS Intel/Apple Silicon (no mandatory Homebrew), and Windows x64 (no mandatory Scoop). The installer detects the OS and architecture, verifies the pinned Alpha.4 release metadata and exact archive bytes, and installs or updates without sudo, Homebrew, AUR, or Scoop:

Linux and macOS:

```bash
curl -fsSL https://raw.githubusercontent.com/sudosz/pira/main/install.sh | bash
```

Windows x64 (PowerShell):

```powershell
iwr -useb https://raw.githubusercontent.com/sudosz/pira/main/install.ps1 | iex
```

Rerun the command to check the installed version or update to the version pinned in the reviewed script. Unsupported architectures and platforms fail closed: Alpha.4 publishes Linux x86-64, macOS arm64/x86-64, and Windows x64 only.

The shell installer pins the Ed25519-signed release manifest and asset SHA-256 digests, verifies the Ed25519 signature with OpenSSL when supported (otherwise the pinned manifest SHA-256), validates archive paths, metadata, and the reviewed Alpha.4 Linux icon/desktop template, and checks Linux glibc, runtime libraries, and the CLI before activating. Each installed version records a per-file SHA-256 manifest plus the exact signed release manifest, signature, and public key used for verification. Same-version checks verify the current marker against the pinned commit, manifest, key fingerprint, and asset digest; rollback verifies the stored signature/provenance with the same pinned release public key and every file, including the previous executable, before launching it. Markerless, legacy v1, and tampered installs are refused. It never calls sudo and never installs a package manager.

Linux installs under `~/.local/opt/pira`, links `~/.local/bin/pira`/`pira-desktop`, and installs regular copies of the signed desktop entry and SVG icon into the user's XDG applications and hicolor icon directories with an absolute `Icon` path and `StartupWMClass=io.github.sudosz.pira` (matching the app's Wayland `app_id`). Rerunning the same version repairs old symlink-based desktop/icon entries without downloading again, and unmanaged existing desktop/icon files are not overwritten. macOS installs under `~/.local/opt/pira`, links `~/Applications/Pira.app` and `~/.local/bin/pira`, preserves Internet-origin quarantine on the app bundle and executables, and does not bypass Gatekeeper. These install paths are separate from Pira app data (`$XDG_DATA_HOME/pira`, app config, and macOS `Application Support/Pira`). Earlier installs at `$XDG_DATA_HOME/pira` or `Application Support/Pira` are left untouched, including app data; the verified Alpha.4 release is installed separately and those legacy payloads are never migrated or executed. Path overrides are canonicalized; traversal, symlinks, non-user-owned paths, overlap with app data, and root are refused. Updates are staged and atomically activated; a failed update rolls back, older versions are retained, and `--rollback` switches to the previous version. `--review` verifies and inspects the download without installing. Missing Linux dependencies fail with a distro-specific package hint (for example `pacman`, `dnf`, or `apt-get`) and no change is made.

Windows x64 installs the verified portable ZIP under `%LOCALAPPDATA%\Programs\Pira Alpha`, creates a per-user Start menu shortcut, retains older versions and settings, preserves Internet-origin marks for SmartScreen, and accepts `-Rollback` when saved as a script (`-Review` verifies without installing). It verifies the pinned release manifest SHA-256, ZIP inventory, metadata, exact SHA-256 digest, and per-file version manifests; markerless or tampered versions are refused. Windows has no built-in Ed25519 check in this script; the signed manifest hash, pinned commit, and asset digest are checked, and rollback to a different release commit is refused rather than accepted without verification.

The scripts use per-platform SHA-256 digests verified against the signed Alpha.4 inventory, not native publisher signatures. The macOS app is unsigned and not notarized; Gatekeeper may block launch. The Windows ZIP and companion MSI are unsigned; SmartScreen warnings remain. Do not bypass OS security controls. Native MSI/DMG companions remain separate in the [installer companion release](https://github.com/sudosz/pira/releases/tag/v0.1.0-alpha.4-installers.1). The legacy `-Alpha` switch is accepted by `install.ps1`.

The bootstrap script fetched from `main` is itself served over HTTPS from GitHub and is not separately cryptographically signed. Inspect [install.sh](install.sh) or [install.ps1](install.ps1) before piping it into your shell. To verify the pinned release download without installing, review with `curl -fsSL https://raw.githubusercontent.com/sudosz/pira/main/install.sh | bash -s -- --review`, or save `install.ps1` and run `./install.ps1 -Review` (the one-line install commands stay unchanged).

Optional owner-maintained channels: the experimental [Homebrew tap](https://github.com/sudosz/homebrew-pira) and [Scoop bucket](https://github.com/sudosz/scoop-pira) are not required by the canonical commands and have not been independently installed/uninstalled on native platforms. No AUR package is published; an AUR submission needs a native Arch test and maintainer approval. Native Microsoft Store/winget packages are not published.

To build from source instead, start with **Ubuntu 24.04 x86-64** and a desktop session, Git and Rustup. Follow the [Ubuntu 24.04 desktop build prerequisites](https://github.com/sudosz/pira/blob/v0.1.0-alpha.4/docs/build-from-source.md), then build the exact published [Alpha.4 source tag](https://github.com/sudosz/pira/tree/v0.1.0-alpha.4) as your regular user:

```sh
git clone --branch v0.1.0-alpha.4 https://github.com/sudosz/pira.git
cd pira
cargo run --locked -p pira-desktop
```

The first build may download dependencies and compiles the desktop; it is not an installer. Choose **Try sample** to explore without scanning your files, or **Scan a folder** to inspect a location you choose. Follow live scan activity and real counts. Long-running operations report measured progress when a total is known and an activity indicator when it is not. Start with a small folder. Press **Ctrl+F** (**⌘F** on Mac) in Files to search the index, or **Ctrl+K** (**⌘K** on Mac) to jump to a section.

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
