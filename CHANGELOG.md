# Changelog

## [Unreleased]

### Browse and understand storage

- Start with a folder scan, sample data, or direct browsing. The app distinguishes live browsing from indexed search.
- Follow real scan counts and stop at any time. Partial results stay visible, but stopping does not prepare Cleanup suggestions. Progress respects reduced motion and does not estimate a percentage.
- In Linux Live Files, open a nested folder, copy its exact path, use Back and Forward, or refresh only the current folder. The location and empty or unreadable folder messages are available to assistive technology. Return to indexed Files before rescanning.
- Explore indexed folders with two interactive size rings, a keyboard-accessible ranking, and direct links to Files. Search, filter by category, sort, or open read-only details without walking the disk again. Use Alt+Up (Command+Up on macOS) to go up one indexed folder.
- Compare folders without modifying them. Refresh keeps both locations selected, and file tables reveal shortened paths.
- In the CLI, exclude relative directories, optionally cross filesystem boundaries, refresh a SQLite catalog atomically, and search it literally. Opt-in space history stores no per-file data and does not calculate growth across incomplete scans.

### Review and move files

- Cleanup explains why each file matched and leaves candidates unselected. Cargo checks are reused within a scan. Linux Cleanup can quarantine one reviewed Cargo debug dep-info file and recover it from a receipt without replacing an existing file or claiming reclaimed space. New holds are refused in recognized browser, Trash, and recovery folders.
- Review duplicate fingerprints, select visible candidates together, and copy a byte-check report without modifying files. Results distinguish cancellation from incomplete scans, and all groups and paths are scrollable.
- Pause and resume desktop Copy between files without affecting completed files. The CLI also supports verified local copy and Linux copy-new synchronization with a reviewed preview and no replacement.
- Read filesystem capacity separately from hardware health. Linux SMART reads are on demand for supported SATA and NVMe devices; NVMe reads require explicit wake consent. Tools can list installed dpkg or pacman packages on Linux and review pacman orphan candidates without removing packages.

### Remote and backups

- Browse SFTP with optional rclone and a pinned host key. Filter the loaded folder without reconnecting. Persian ی/ي and ک/ك match in search while names and paths remain exact.
- SFTP CLI review can inspect a proposed local destination without opening file content, creating a file, or transferring data.
- Use optional local encrypted restic backups, integrity checks, and verified restore to a fresh destination. Browse retention groups and copy full snapshot IDs without pruning.
- Preview source and repository paths before creating a snapshot, or check the proposed destination and snapshot ID before restoring. These CLI previews do not start restic, write files, verify snapshot contents, or authorize a backup or restore.
- Preview scheduled backup times and generate Linux systemd user timer and service drafts. Pira does not install or enable them.

### Desktop and distribution

- Open the Go to palette with Ctrl+K or ⌘K. The GPUI desktop includes persistent light/dark and motion preferences, keyboard navigation, bundled Inter and Vazirmatn with license notices, and the Pira app mark.
- Added a visitor quick start, privacy-conscious contribution forms, and a reproducible scan benchmark. New revisions of original Pira code are GPL-3.0-only; older grants and third-party terms are unchanged.
- Linux alpha packaging includes checksums and a native startup smoke test. The opt-in upgrade rehearsal checks that legacy and System appearance preferences survive. See [platform support](docs/platform-support.md) for the tested configurations.

No production release or installer has been published.
