# Changelog

## [Unreleased]

### Browse and understand storage

- Start with a folder scan, sample data, or direct browsing. The app distinguishes live browsing from indexed search.
- Follow real scan counts and stop at any time. Partial results stay visible, but stopping does not prepare Cleanup suggestions. Progress respects reduced motion and does not estimate a percentage.
- In Linux Live Files, open a nested folder, copy its exact path, use Back and Forward, or refresh only the current folder. Page through large directories on demand, filter loaded names with Ctrl+F, reverse the name order without moving folders behind files, and show or hide dotfiles. The location and empty or unreadable folder messages are available to assistive technology. Return to indexed Files before rescanning.
- Explore indexed folders with two interactive size rings, a keyboard-accessible ranking, and direct links to Files. The whole-scan file size distribution opens exact size-filtered files (including zero-byte files) and retains filters on sort without rescanning. Search, filter by category, sort, or open read-only details without walking the disk again. Use Alt+Up (Command+Up on macOS) to go up one indexed folder.
- Compare folders without modifying them. Refresh keeps both locations selected, and file tables reveal shortened paths.
- In the CLI, stream serialization of the collected scan report directly rather than duplicating the full JSON tree; JSON schema and partial-scan reporting are unchanged. Optional `scan --summary` returns logical totals and traversal coverage without retaining individual file rows or claiming allocated bytes. A separate `scan --share-summary` provides versioned aggregate diagnostics with grouped coverage counts and no paths or raw error text. Exclude relative directories, optionally cross filesystem boundaries, refresh a SQLite catalog atomically, and search it literally. Opt-in space history stores no per-file data and does not calculate growth across incomplete scans. Catalog refresh now streams metadata into SQLite without keeping or sorting the full entry list; refused incomplete refreshes preserve the previous snapshot. An explicit rule-aware refresh stores the exact lexical category rules with the new index; previous results and ordinary scan/Cleanup behavior are unchanged.

### Review and move files

- Linux Properties can inspect bounded ZIP32 central metadata on explicit request, with exact declared member names/sizes and warnings. Initial inspection does not read member data. Properties and the Linux CLI can separately review local headers and verify one supported member’s CRC32 and exact decoded size after explicit approval, without extraction or archive writes.

- Cleanup explains why each file matched and leaves candidates unselected. A Vite prebundle suggestion requires exact project and optimizer markers from the existing scan; it does not read marker contents or remove files. Cargo checks are reused within a scan. Linux Cleanup can quarantine one reviewed Cargo debug dep-info file and recover it from a receipt without replacing an existing file or claiming reclaimed space. New holds are refused in recognized browser, Trash, and recovery folders.
- Review duplicate fingerprints, select visible candidates together, and copy a byte-check report without modifying files. Results distinguish cancellation from incomplete scans, and all groups and paths are scrollable.
- Pause and resume desktop Copy between files without affecting completed files. On Linux, review a receipt-backed move of one eligible file and explicitly undo it; this is not a cross-filesystem or batch move. Verify-only compares file contents without copying, the Linux CLI can create and review bounded SHA-256/BLAKE3 manifests for exact selected files, and the Linux desktop can save a private transfer report after a copy attempt. The CLI also supports verified local copy and Linux copy-new synchronization with a reviewed preview and no replacement.
- Read filesystem capacity separately from hardware health. Linux SMART reads are on demand for supported SATA and NVMe devices; NVMe reads require explicit wake consent. Tools can list installed dpkg or pacman packages on Linux and review pacman orphan candidates without removing packages. Apps adds explicit Linux desktop descriptor inventory and a Windows read-only registry metadata provider (disposable native runner verified), and experimental macOS shallow application-folder inventory (native macOS acceptance pending; directory names only). Optional PATH tool discovery is now an explicit cancellable metadata check, not startup work.

### Remote and backups

- Browse SFTP with optional rclone and a pinned host key. Filter the loaded folder without reconnecting, or open an immediate-entry summary of reported logical sizes and filename categories. Persian ی/ي and ک/ك match in search while names and paths remain exact.
- SFTP CLI review can inspect a proposed local destination without opening file content, creating a file, or transferring data.
- Use optional local encrypted restic backups, integrity checks, and verified restore to a fresh destination. The CLI can explicitly browse one snapshot directory without restoring its contents. Browse retention groups, page independently through the exact source paths and snapshot IDs, and copy those values without pruning. Proposed retention is not proof of recoverability.
- Preview source and repository paths before creating a snapshot, or check the proposed destination and snapshot ID before restoring. These CLI previews do not start restic, write files, verify snapshot contents, or authorize a backup or restore.
- Preview scheduled backup times and generate Linux systemd user timer and service drafts. Pira does not install or enable them. Explicitly inspect the two fixed installed-file and observed runtime statuses without contacting backup data or changing the scheduler.

### Desktop and distribution

- Open the Go to palette with Ctrl+K or ⌘K. The independently scrolling sidebar keeps the active or keyboard-focused destination visible, including compact windows. The GPUI desktop includes persistent light/dark and motion preferences, keyboard navigation, bundled Inter and Vazirmatn with license notices, and the Pira app mark.
- Added a visitor quick start, privacy-conscious contribution forms, and a reproducible scan benchmark. New revisions of original Pira code are GPL-3.0-only; older grants and third-party terms are unchanged.
- Linux alpha packaging includes checksums and native startup and desktop interaction checks. A clean APT install/launch/purge rehearsal and an opt-in alpha.1 to alpha.2 upgrade rehearsal have passed on synthetic Ubuntu 24.04 amd64 environments, including preference preservation. These are unsigned rehearsals, not public release installers. See [platform support](docs/platform-support.md) for the tested configurations.

No production release or installer has been published.
