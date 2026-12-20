# Changelog

## [Unreleased]

- Browse installed dpkg or pacman packages from Linux Tools, and review pacman orphan candidates without removing packages.
- Offer scan-free starting actions, with a clear distinction between direct browsing and indexed search.
- Open a nested folder or copy an exact path directly from Linux live browse.
- Show actual scan counts and a stop control, with reduced-motion support and no estimated percentage.
- Keep Live Files refresh local to the displayed directory; return to indexed Files before rescanning.
- Keep partial file results after Stop without starting a Cleanup review.
- Show what matched each Cleanup rule without selecting or approving files for removal.
- Mark SFTP file inspection as metadata-only in both its review and result.

- Search workspace sections from the Go to palette with Ctrl+K or ⌘K.
- Pause and resume desktop Copy at file boundaries, without changing completed files.
- Select visible duplicate candidates together and copy an exact byte-check report without changing files.
- Browse retention groups and copy full kept or older-candidate snapshot IDs without pruning a backup.
- Add an opt-in Linux package upgrade rehearsal that tests retention of legacy and System appearance files.

- Added an opt-in SQLite file catalog to the CLI, with atomic refresh and literal search.

- Local storage scan and file categorization.
- Opt-in local space history via the CLI, with no per-file data and no growth deltas across incomplete scans.
- Explicit relative directory exclusions and optional filesystem boundary crossing in the CLI.
- Two interactive folder-size rings with a keyboard-accessible ranked alternative.
- On-demand SMART diagnostics for supported Linux SATA and NVMe devices; no automatic probes. Explicit wake consent is required for NVMe.
- On-demand Linux filesystem capacity in Health (total, free and available). Hardware diagnostics are separate.
- Use Alt+Up, or Command+Up on macOS, to navigate to the parent indexed folder.
- Overview shows a ranked logical-size map of indexed folders with direct navigation to Files.
- Browse folders represented in Files without rereading the disk. Overview and Files keep partial-scan warnings visible.
- Cleanup previews reuse Cargo project checks within a scan; Compare stops on incomplete inventory or cancellation.
- Linux desktop Cleanup can review and quarantine one Cargo debug dep-info artifact, then recover it using a receipt without overwriting a replacement or claiming reclaimed space.
- Search and category filters over existing Files results, with clickable sort and a read-only details panel.
- Short file-details transition that honors reduced motion, and stronger heading/selection typography.
- Visitor quick start, privacy-conscious contribution forms, and a reproducible scan benchmark.
- New revisions of original Pira code ship under GPL-3.0-only; older grants and third-party terms are unchanged.
- Duplicate fingerprint candidates and review-only cleanup hints.
- Inventory snapshots, size diffs and verified local copy.
- Native GPUI workspace with dark/light appearance and optional short transitions.
- Read-only folder comparison in the desktop app and CLI.
- Optional local encrypted restic backup, integrity checks and verified restore to a fresh destination.
- Optional read-only rclone browsing for direct SFTP with a pinned host key.
- Embedded Inter and non-Latin Vazirmatn with font license notices.
- New Pira app mark, keyboard navigation and persistent theme and motion preferences.
- Folder comparison refresh preserves both selected locations; file tables align and reveal shortened paths.
- Duplicate results show incomplete scans and cancellation accurately, with all groups and paths scrollable.
- Linux copy-new synchronization with a reviewed preview and no replacement.
- Reversible quarantine/restore of one generated Cargo debug dep-info file.
- Read-only dpkg and pacman package inventory.
- Linux alpha packaging with checksums and native startup smoke test.
- Linux core, CLI, and optional provider integration tests.

No production release or installer has been published.
