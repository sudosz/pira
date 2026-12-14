# KNOWLEDGE_BASE.md

> **The canonical product, design, architecture, implementation, testing, security, and release specification for a native, cross-platform storage management application.**
>
> Status: pre-implementation specification | Revision: 1.0 | 2026-12-14
> Audience: maintainers, contributors, designers, security reviewers, release engineers, and coding agents.

## Contents

- [0. Read this first](#0-read-this-first)
- [1. Product vision and identity](#1-product-vision-and-identity)
- [2. Complete product surface and capability map](#2-complete-product-surface-and-capability-map)
- [3. Visual and interaction design](#3-visual-and-interaction-design)
- [4. Storage domain model and core invariants](#4-storage-domain-model-and-core-invariants)
- [5. Overview, disk analysis and file management](#5-overview-disk-analysis-and-file-management)
- [6. Selective cleanup and rules engine](#6-selective-cleanup-and-rules-engine)
- [7. Smart categorization, organization and search](#7-smart-categorization-organization-and-search)
- [8. Duplicate finder and redundant data](#8-duplicate-finder-and-redundant-data)
- [9. Package, application, dependency and developer maintenance](#9-package-application-dependency-and-developer-maintenance)
- [10. Devices, drives, volumes, filesystem health and snapshots](#10-devices-drives-volumes-filesystem-health-and-snapshots)
- [11. Remote file browser, host management, remote cleanup and transfers](#11-remote-file-browser-host-management-remote-cleanup-and-transfers)
- [12. Backup, restore, redundancy and disaster recovery](#12-backup-restore-redundancy-and-disaster-recovery)
- [13. Synchronization, comparison, migration and automation-friendly transfers](#13-synchronization-comparison-migration-and-automation-friendly-transfers)
- [14. Safety architecture, privacy, threat model and recovery](#14-safety-architecture-privacy-threat-model-and-recovery)
- [15. Automation, profiles, tasks and notifications](#15-automation-profiles-tasks-and-notifications)
- [16. Intelligence and Jev: optional, constrained, explainable](#16-intelligence-and-jev-optional-constrained-explainable)
- [17. Technical stack and architecture](#17-technical-stack-and-architecture)
- [18. Performance, lightweight design and native quality gates](#18-performance-lightweight-design-and-native-quality-gates)
- [19. Engineering quality, repository conventions and developer experience](#19-engineering-quality-repository-conventions-and-developer-experience)
- [20. Testing and verification strategy](#20-testing-and-verification-strategy)
- [21. CI/CD, release engineering and supply chain](#21-cicd-release-engineering-and-supply-chain)
- [22. Delivery roadmap and implementation sequencing](#22-delivery-roadmap-and-implementation-sequencing)
- [23. Acceptance and traceability checklist](#23-acceptance-and-traceability-checklist)
- [24. Research notes and upstream references](#24-research-notes-and-upstream-references)
- [25. Final implementation directive](#25-final-implementation-directive)

## 0. Read this first

This is a build specification, not a claim that anything has already been implemented or benchmarked. The owner wants the entire capability set, not a reduced cleaner prototype. Deliver it in small, safe, independently testable milestones without quietly dropping requirements. Every optional feature must be genuinely optional. A roadmap is an ordering mechanism, not permission to remove a feature.

### 0.1 Owner decisions and open decisions

| Decision | Status |
| --- | --- |
| Public open-source repository under `sudosz` | Owner-approved direction |
| Public repository | `sudosz/pira` — owner approved 2026-12-14. |
| Product name | **Pira** (پیرا) — owner approved 2026-12-14. |
| Product scope | Local and remote storage intelligence, file management, selective cleanup, organization, packages, transfers, backups, synchronization, storage health, and recovery. All capabilities retained. |
| Platform priorities | Windows, macOS, Linux as first-class peers. Native desktop, not a browser wrapper. x86-64 and ARM64 release targets, subject to actual build/test support. |
| UI | Matte monochrome black and white; modern, minimal, beautiful, broad, sophisticated, responsive, keyboard-friendly; no generic generated-looking dashboard. Excellent English and Persian typography. |
| Implementation stack | Rust + GPUI preferred; accepted stack from the proposal. Core independent of GUI. Iced is an engineering fallback only if GPUI fails documented platform gates; Dioxus Desktop is not the preferred WebView route. |
| AI | Optional Jev integration; rules-first, local-first; never required, never authorized to execute a destructive action. |
| Distribution | Fast, trusted installation; native packages; easy one-command paths; high-quality releases, README and changelog; GoReleaser-like automation for Rust. |
| License | Proposed MIT OR Apache-2.0 for original application code, subject to dependency/license audit and owner confirmation. |
| Defaults | Read-only discovery, no telemetry, no account, no always-on service, no forced upgrades, no forced cleanup, no auto-selected personal files, no remote write until enabled. |

Use `pira` for the product slug and `Pira` for display. Earlier placeholder examples refer to this product. Verify package namespace, trademark and distribution availability before registering package identifiers; do not make unverified etymological claims.

### 0.2 How to use this knowledge base

- Normative terms: **MUST** = release gate; **SHOULD** = strong default unless an ADR justifies an alternative; **MAY** = optional design choice. All feature families marked `REQ-*` are in scope for the complete product; advanced operations can ship only when supported and safe.
- No requirement is considered done because a UI exists. A working implementation, safety invariants, tested negative paths, documentation, platform capability matrix, and real acceptance evidence are required.
- Maintain `docs/requirements/traceability.md` mapping each `REQ-*` group to issues, implementation modules, tests, documentation, and platform status. Add child IDs as tasks are decomposed. Use `planned`, `in-progress`, `implemented`, `verified`, `unsupported`, `blocked`; do not conflate them.
- Create `docs/adr/` for consequential decisions. Resolve uncertainty with measured prototypes and upstream documentation, not speculation. Keep this file updated through review; do not erase original requirements without an explicit owner decision.
- Do not perform destructive operations on developer machines, real user data, or actual remote hosts for tests. Never commit credentials, SSH keys, customer paths, scan databases, or personal data. Do not publish or deploy without explicit scope and permissions.
- Each implementation slice should pass lint, type checks, relevant tests, and a clean commit before adding a new slice. Prefer incremental delivery and an honest `unsupported` state over fake cross-platform parity.

## 1. Product vision and identity

### REQ-01 — Product mission

Build a **Storage Intelligence & Management App**: a unified, explainable view of the files, folders, devices, applications, packages, remote hosts, cloud locations, and backups that occupy or protect a user's storage. Enable the user to understand where space went, safely reclaim space, organize content, move data, maintain packages, and preserve valuable files. It must be useful even with no network or AI configured.

The complete product combines the best concepts of DaisyDisk, WizTree, TreeSize, BleachBit, Czkawka/Krokiet, Kondo, modern two-pane file managers, Cyberduck/WinSCP, rclone, restic/Kopia/Borg, smartmontools, and Parch utilities, without becoming a superficial wrapper around a dozen unrelated programs.

**Product promise:** Native. Private. Precise. Open source. Everything optional. Everything transparent. Nothing destructive by default.

- A user should want to install it immediately because the screenshots are beautiful, the install is easy, the core is fast, and the behavior is trustworthy.
- The primary job is disk-space management and selective cleanup, not a software marketplace, antivirus, system optimizer, AI chatbot, or operating-system replacement.
- Secondary capabilities should share a coherent model and interface. File browser, cleanup, transfer, backup, sync, and maintenance must be composable rather than isolated miniature applications.
- Personal files belong to the user. An unusual filename, old access time, large size, unfamiliar owner, or AI opinion is not proof that a file is junk.
- Do not promise universal recovery, total secure erasure, perfect reclaimed-byte estimates, guaranteed hardware failure prediction, or identical privileges across OSes.

### 1.1 Personas and jobs

| Persona | Needs | Default workflow |
| --- | --- | --- |
| Everyday laptop user | Quickly find safe caches and large downloads; simple clean-up | Open → scan → understand → select → review → execute → report |
| Developer | Reclaim dependency/build/container space, clean local/remote dev machines, preserve source | Developer profile → project evidence → safe backend actions → inspect results |
| Power user / sysadmin | Multi-host exploration, package ownership, CLI, controlled remote transfers, disk health | Choose source → advanced view → plan → dry run → explicit apply |
| Photographer/media creator | Large files, duplicates and similar images, archives, storage migration, backups | Compare sources → preview media → select keepers → copy/backup → verify |
| Privacy-conscious user | Offline use, clear data flow, no telemetry, minimal metadata | Install → local scan → optional capabilities only |
| Persian/RTL user | Native-feeling English/Persian UI, correct paths and numbers, keyboard access | Choose language/system theme → fully functional RTL workflows |

### 1.2 User principles

- Time to first useful result matters more than the number of features advertised.
- First-run onboarding is skippable. No compulsory account, cloud enrollment, payment, permission barrage, AI key, or background agent.
- Default install and default runtime should be small. Optional capabilities must not consume CPU, RAM, disk, network, or permissions when unused.
- Provide simple and advanced views. Advanced options are discoverable, not concealed behind unexplained icons; ordinary users never need to learn shell commands to use the core.
- Every estimate states units, scope, completeness, confidence, and whether the number is logical, allocated, potential, or observed.
- No dark patterns: no scare banners, countdowns, fake risk scores, automatic opt-in, invented malware claims, ads, upsells, or misleading one-click irreversible cleanup.
- Treat offline, partial, unsupported, locked, stale, inaccessible, and empty as different states.

### 1.3 Non-goals and safety boundary

Not a full partition editor, registry cleaner, antivirus, driver updater, bootloader manager, disk firmware flasher, enterprise fleet management system, forensic imaging suite, or filesystem repair engine at first release. Advanced storage inspection and vetted native operations are in scope; destructive block-device operations require a separate design/security review, hardware-backed tests, and explicit owner approval. Do not expose them through a generic cleaner or arbitrary command executor. Recovery means supported undo, trash, quarantine, backups, and snapshots; undelete of arbitrary overwritten blocks is not guaranteed. Secure erase and drive sanitization, if ever offered, are a separately gated specialist module with truthful device-specific limitations.

## 2. Complete product surface and capability map

### REQ-02 — Unified workspace

The product must expose a consistent source picker, search, action plan, operation queue, history, settings, and permission model across all modules. A workspace is a user-defined set of storage sources, not an assumption that all paths belong to the local system. Users can hide modules, pin shortcuts, choose compact mode, and start on any page.

| Feature family | Default surface | Required complete-product capability |
| --- | --- | --- |
| Home / Overview | Enabled | All sources, usable disk space, scan coverage, actionable findings, storage trends, health notices, optional backups status |
| Explore / Disk Analyzer | Enabled | Tree, table, treemap, sunburst/rings, filters, search, biggest/oldest files, space accounting, drill-down |
| Files / File Browser | Enabled | Native file browser, tabs, dual panes, metadata, previews, all safe file operations, batch tools |
| Clean / Cleanup | Enabled, no auto selection | Verified cache/temp/junk rules, profile-based review, dry run, per-item control, effects and recovery |
| Develop / Developer Cleanup | Optional profile | Build artifacts, toolchains, containers, environments, package caches, safe project-aware cleanup |
| Organize | Enabled as an on-demand tool | Categories, tags, rules, bulk rename, classification, inboxes, previewed moves |
| Duplicates | On demand | Exact file/folder duplicates, near-duplicates, similar media, keeper policy, cross-source matching |
| Search / Catalog | On demand | Indexed search, saved queries, metadata, offline-drive catalog, opt-in content index |
| Packages / Apps | On demand | Inventory, ownership, dependencies, orphan candidates, cache and optional update/uninstall |
| Drives / Health | On demand | Disk/volume/mount inventory, health, SMART/NVMe, capacity/quota, snapshots and read-only diagnostics |
| Connections / Remote | Opt-in | Host profiles, SSH/SFTP, later protocols, remote browse/scan/clean, transfer and sync |
| Transfers | On demand | Upload/download/copy/move, progress, resume, verification, explicit conflict handling |
| Backup / Restore | Opt-in | Encrypted versioned backups, scheduling, verification, retention, restore and portable recovery |
| Sync / Compare | Opt-in | One-way copy, mirror and safe two-way sync with explicit delete/conflict policies |
| Archives / Integrity | On demand | Secure archive browse/create/extract, checksums, manifests, compare, corruption reports |
| History / Recovery | Enabled | Action journal, scan comparison, undo where supported, trash/quarantine/restore, exports |
| Rules / Automation | Opt-in | Declarative rules, reusable profiles, watched folders and scheduled tasks, guarded limits |
| Intelligence / Jev | Disabled | Optional explainable classification and suggestions, strict privacy boundary |
| Settings / Help / Doctor | Enabled | Permissions, sources, profiles, resources, diagnostics, installation/update policy, accessibility |
| CLI | Available independently | Same core and policy as GUI, structured outputs, dry runs, no hidden behavior |

The complete UI may group several families into fewer top-level navigation items to avoid a cluttered sidebar. The user must be able to find every module using the command palette and contextual actions.

## 3. Visual and interaction design

### REQ-03 — Native interface and design language

**Design references:** Zed's precision and native feel, Linear's information hierarchy, Raycast's keyboard-driven interactions, DaisyDisk's understandable storage visuals. Study their principles, not their proprietary assets or exact layout. Avoid gradients, glassmorphism, neumorphism, decorative blobs, excessive rounded cards, giant whitespace, marketing statistics with no utility, inconsistent icon packs, meaningless AI sparkle, and visual noise. Make the app look like a lovingly engineered desktop tool, not a website masquerading as one.

#### 3.1 Visual tokens (initial design proposal)

| Token | Dark | Light | Notes |
| --- | --- | --- | --- |
| Canvas | `#0C0C0C` | `#F5F5F3` | Matte, low glare |
| Surface | `#141414` | `#FFFFFF` | Main panels |
| Raised surface | `#202020` | `#F0F0EE` | Menus, hover, selection context |
| Border | `#333333` | `#D8D8D6` | Thin, intentional dividers |
| Text primary | `#F5F5F5` | `#171717` | Validate contrast |
| Text secondary | `#B4B4B4` | `#535353` | Do not use dim unreadable gray |
| Muted | `#888888` | `#626262` | Secondary metadata, contrast tested |
| Inverted action | `#EDEDED` / dark text | `#202020` / white text | Strong primary action without color |

Use a restrained set of accessible semantic colors for warning, failure, success, and active transfer state. Color is never the sole signal; include labels/icons/patterns. Charts use carefully chosen monochrome levels, outlines, patterns and readable labels, with an optional accessible category-color palette. No meaningless saturated accents in the default theme. Offer automatic system theme, Light, Dark, High Contrast, and optionally user-selectable restrained theme accents. No need to ship numerous themes by default.
- Typography: English UI Geist or Inter (select based on measured rendering and license); Persian Vazirmatn or Estedad (evaluate glyph shaping, metrics, numerals, fallback). Optional system fonts and user font scaling. Monospaced paths/code use a legible system/Geist Mono-like font. Tabular digits in sizes, rates, dates and columns; no bundled font without redistribution permission and license notice.
- Scale: baseline 13–14 px desktop UI, 12 px secondary metadata where accessible, 15–16 px comfortable mode, headings ~18–24 px, key numeric figures ~28–36 px. Respect OS scaling and minimum legibility; no fixed pixel assumptions for Persian. Users may increase text size. Use typographic hierarchy, not giant hero cards.
- Spacing system 4/8/12/16/24/32 logical px; 1 px borders; 4–8 px radius for controls/panels, 8–12 for dialogs. Native menus, window decorations and OS conventions where feasible; no unnecessary custom window chrome that breaks tiling, snapping, drag, resize, system menus or accessibility.
- Motion: roughly 80–180 ms purposeful hover/expand/transition; no blocking animation; reduced-motion setting; no animation on millions of rows. Progress state is truthful, cancellable, and visible without flashy effects.
- Icon system: consistent Lucide-style outline icons with proper license and attribution if used. Use recognizable standard glyphs and labels. Do not mimic another app's logo. Build monochrome brand marks for app icons, tray, file associations and documentation; provide SVG source, platform icon sizes, dark/light/contrast-safe variants.

#### 3.2 Desktop layout

Use a three-region architecture: narrow collapsible navigation rail, main work surface, optional right inspection panel. Provide resizable splitters and remember layout per workspace/window. Target comfortable behavior at 1024x720 and strong use of 1440p/4K widescreen; handle smaller windows with adaptive layouts, collapse rails and inspectors, keep essential controls visible. Support multiple windows or independent tabs where appropriate, not a mobile-styled giant centered column.

```text
+-----------------------------------------------------------------------------------+
| <APP>       [Workspace / Source: Local SSD v]   Search / Command palette   Jobs  o |
+-------------+------------------------------------------------------+--------------+
| Overview    | SSD / Users / ...                           [Scan]  | Inspector    |
| Explore     | Free / Used / Available estimate / Scan completeness | Selected 12  |
| Files       | [Tree] [Treemap] [Table] [Rings]  Sort Filter Compare | 8.42 GB      |
| Clean       |                                                      | Category     |
| Organize    |  Virtualized data surface, split panes, or charts     | Evidence     |
| Duplicates  |                                                      | Effects      |
| Packages    |  Selection / review bar                              | Protection   |
| Drives      |                                                      | [Add to plan]|
| Connections |                                                      |              |
| Backup      |                                                      |              |
| More...     |                                                      |              |
+-------------+------------------------------------------------------+--------------+
| Read-only scan | 4 sources | Indexed 1.2M | Jobs 2 | Last refresh 14:30            |
+-----------------------------------------------------------------------------------+
```

- Sidebar sections: Workspace (Overview, Explore, Files, Clean, Organize, Duplicates), Maintenance (Packages, Drives), Locations (Connections, removable devices, pinned folders), Protection (Backup, Sync, History/Recovery), Utilities (Archives/Integrity, Rules, Settings). Adapt based on feature enablement; hidden modules remain discoverable in Settings. Developer Cleanup can be a subview/profile of Clean.
- Top bar: source selector, breadcrumbs, contextual search, command palette, current job queue, back/forward, optional split view. Clearly differentiate remote sources with a persistent host label; no relying on color alone.
- Status bar: read-only/write-enabled, scan completeness, selected count and bytes, connection state, errors, active job count. Avoid inaccurate blanket "All systems ready" when some sources are unavailable.
- Right inspector: path/owner/source/identity, logical and allocated size, MIME/category, timestamps, hash status, tags, evidence, confidence, risk, backup status, action effects, contextual operations. Allow panel to collapse or open in another window.
- Overview: show usable/free vs used vs reserved/unavailable; breakdown by source/category; reclaimable estimates separate from observed bytes; recent changes; pending jobs; backup freshness; source health; helpful empty state. Use one or two compact panels and a table, not a sea of metric cards.

#### 3.3 Controls and shared components

Build reusable GPUI components for buttons, toggle, segmented control, native-feeling select/combobox, editable path input, keyboard-focusable checkbox, mixed/indeterminate checkbox, radio, slider, search field, date range, modal, sheet, menu/context menu, tooltip, toast, alert, inline progress, skeleton, banner, tab strip, breadcrumb, resizable panes, virtualized table/tree/list, inspector, property list, chart, transfer row, job card, code/path viewer, empty/error/partial/offline state. Inputs must not look like unstyled browser defaults. Each component has loading, disabled, read-only, invalid, focus, hover, pressed, selected, high-contrast and RTL states.

Design system catalog/storybook-style gallery (native debug tool or examples, not a required web dependency) should display components under all themes, densities, locales, scaling factors and states. Test with long labels, mixed scripts, large values, inaccessible files, zero candidates, no internet, permission denial, and failed jobs.

#### 3.4 Keyboard, accessibility, and language

- `Ctrl/Cmd+K` command palette; `Ctrl/Cmd+F` search; native shortcuts for select all, copy path, paste, refresh, open, new tab, tab switching, escape cancel. Configure shortcuts; obey OS-specific conventions. No global hooks by default. Actions must be discoverable in menus and keyboard help.
- Full keyboard traversal and clear focus rings, visible active row, focus restoration after dialogs, logical tab order, accessible names/roles/states, screen-reader support, no focus traps outside modals. GPUI/AccessKit capability must be proven on target OSes, not assumed.
- Charts have table alternatives; every icon-only action has a label or tooltip; warnings use text; contrast goals WCAG 2.2 AA for ordinary text/UI, and respect system accessibility preferences. Provide reduced motion, increased text scale and high contrast.
- Fluent-based i18n with English and Persian (`en`, `fa`) first; no string concatenation for grammar or plurals. All status messages, dialogs, errors, settings, CLI help (where practical) and notifications are localizable. RTL containers mirror appropriately; file paths, hashes, URLs, command flags, IP addresses, identifiers and inline code remain LTR with bidi isolation. Preserve raw names without normalization-changing writes. Correct Persian yeh/kaf in UI, not in actual file paths. Allow locale-dependent dates/numerals and an unambiguous ISO timestamp in logs. Consider Jalali date display as an optional locale preference; store UTC timestamps and explicit zones.
- Verify Persian shaping, line breaks, cursor movement, selection, clipboard, IME, Arabic-script ligatures, combining marks, emoji, CJK, non-UTF8 paths, and mixed-direction filenames. Dangerous bidi controls in filenames must be made visible in security-sensitive dialogs.
- Window resizing, fractional DPI scaling, multiple monitors, system dark mode, Wayland/X11, Windows, macOS, native file dialogs and clipboard all require real testing. No unsupported accessibility claims in README.

#### 3.5 UX patterns for trust

Every page supports precise state: scanning, ready, incomplete, stale, offline, not permitted, feature unsupported, empty, stopped, failed. Use progressive results; user can cancel/pause where safe and continue browsing while jobs run. All important actions have a review step, impact estimate, clear next action, and result report. Do not block app-wide UI during I/O or render millions of rows. Show recovery semantics at action time, not in fine print.

A cleanup plan should show: source/host and scope, number of entries, candidate category, reason, exact paths or expandable groups, selected/total, risk, logical bytes, estimated actual reclaim, cost of regeneration, whether backup or app-level recovery exists, privileges, exclusions, warnings, and expected side effects. Confirmation should name the destination/host and affected count; high-risk actions require explicit review and additional confirmation. No hidden global checkbox that selects protected files.

### REQ-04 — First-run, install-to-value, and help

- First launch: optional welcome with short product promise, preferred locale/theme, pick a source or immediately explore local volumes. Explain scan reads metadata; permission prompts appear only when the user requests a relevant scope. No default deep home-content scan or network discovery. Provide sample/demo view without touching actual files.
- A "Quick scan" of selected user-safe cache roots and a separate full-scan option; show scan scope before starting. Quick scan and full scan must not imply full coverage if paths were skipped. Show first results as soon as available.
- Use good default actions: Explore, Review Cleanup, Connect Host, Create Backup, not an alarming "Fix everything" button. First-run discovery is local and read-only.
- A polished command palette with search by module, verb, host, source, path, settings and recent jobs; show shortcut and action intent. No destructive command executes merely because its name was typed.
- Contextual docs for categories, reclaimable space, backup verification, remote trust, package risks. Offline help bundled selectively; full docs online only if requested. `doctor` checks capabilities and dependencies without sending diagnostics automatically.

## 4. Storage domain model and core invariants

### REQ-05 — Source abstraction and capability negotiation

A `StorageSource` is a scoped, identifiable location. Examples: a local directory, disk volume, removable drive, network mount, SFTP root, WebDAV collection, S3-compatible bucket/prefix, backup snapshot, offline catalog, or a supported cloud provider. A single unified interface does NOT imply identical semantics. Distinguish local paths, remote paths, object keys, snapshot IDs, and display labels with typed IDs; never pass raw concatenated strings into a shell or use local path rules on remote object keys.

```text
WorkspaceId -> SourceId -> ScopeId -> EntryId / ObjectVersion / FileIdentity
                               -> Capabilities + PermissionState
                               -> ScanGeneration + Coverage + Timestamp
                               -> Findings + Evidence + Estimates
                               -> User-reviewed ActionPlan -> ExecutionReport
```

Source records include stable generated ID, type, display name, provider version, root scope, trusted identity (volume ID, host key binding, bucket/account scope), writable/read-only configuration, capability probe, availability, latest successful scan, errors, device/failure-domain information, optional encryption and privacy policy, and references to secrets (never secret material). For removable disks, distinguish reinserted same volume from a different device with the same label or mount path. For SSH hosts bind identity to host key and port/user/profile; a host-key change invalidates prior mutation plans. For cloud, bind account/bucket/region/prefix and object-version semantics.

Capability flags (illustrative): `list`, `stat`, `stream_read`, `stream_write`, `random_read`, `random_write`, `atomic_rename`, `exclusive_create`, `remove`, `trash`, `safe_quarantine`, `symlink`, `hardlink`, `reflink`, `metadata_preservation`, `stable_identity`, `allocated_size`, `space_info`, `checksum`, `server_copy`, `versioning`, `snapshot`, `quota`, `watch`, `package_inventory`, `privileged_operation`, `resume_upload`, `resume_download`, `conditional_write`, `consistent_listing`, `permissions`, `acl`, `xattrs`. Include provenance and probe time. Unsupported operations are disabled with explanation; no unsafe fallback.

Local adapters should use platform-native APIs for identity/attributes and safe mutation. Remote providers expose only verified operations; an SFTP server may lack stable file IDs, safe rename flags or hash extensions. Object storage has prefixes instead of true directories and may implement move as copy + delete. Offline catalogs and backup snapshots are read-only. Do not advertise actions whose prerequisites cannot be guaranteed.

### REQ-06 — Filesystem identity, accounting, and correctness

Use a separate `Entry` (directory record/name), `FileIdentity` (underlying object) and `ContentIdentity` (hash/version) model. Preserve exact native path representation: Unix `OsString`/bytes, Windows wide-path semantics, remote protocol encoding, object key bytes/strings as specified. Keep a display-safe representation separately. A normalized search key must never replace the real write path. IDs must survive moves where the backend supports stable identity; otherwise label them as weaker. Protect against inode reuse and changed identities by binding generation/metadata and, when appropriate, handle-level verification. Avoid traversing device nodes, sockets, FIFOs, reparse points, unknown junctions, or symlinks by default.

- Track apparent/logical bytes, allocated bytes (if known), unique physical allocation estimates, shared extents, sparse extents, compression and dedup hints, link count, mount scope, filesystem type, timestamps (creation/access/modified/change as supported), attributes, owner/group, ACL and xattrs when explicitly needed, file type, native identity, optional content hashes and hash freshness.
- Account hardlinks once when estimating physical usage of the same identity; do not claim space reclaim if another link remains. Reflinks, snapshots, filesystem-level dedup/compression, RAID, cloud versioning, thin provisioning, deleted-open files, reserved blocks, metadata, quotas and purgeable space complicate accounting. Show distinct values rather than a fabricated exact sum. Do not double count nested candidates or overlapping scans.
- Use `u64` for sizes with checked/saturating arithmetic and explicit overflow errors; report human-readable decimal GB and binary GiB according to user preferences. Never mix them silently. Show OS-reported capacity/free/available separately from scan sum. Reconcile differences as unknown/unscanned/shared/system/reserved, not as deletable junk.
- Restrict scan to selected filesystem/mount by default. Never silently cross into other partitions, removable media, network mounts, bind mounts, system pseudo-filesystems or container mounts. Detect cycles and visited identities. A folder size is the total within the defined scope; report exclusions.
- Windows: account for NTFS file IDs, hardlinks, ADS (optional inspection), sparse/compressed files, reparse points/junctions, long/UNC paths, case-insensitive vs case-sensitive directories, locked files, cloud placeholders. Do not hydrate cloud placeholders by default. macOS: APFS shared containers, clones, snapshots, package bundles, resource forks and xattrs, TCC/Full Disk Access, case-sensitive and insensitive volumes. Linux: mount namespaces, device IDs/inodes, btrfs subvolumes, extents/quotas, ZFS datasets, sparse files, permission errors, deleted-open files, hidden bind mounts, proc/sys/dev. Other supported filesystems include FAT/exFAT and removable/network filesystems, with accurate limitations.
- Mark per-entry and per-scan data as `known`, `estimated`, `unknown`, `stale`, `inaccessible`, `not_supported`. Never manufacture timestamps, ownership, hashes or allocated sizes. A fast metadata pass is not a full content audit.

### REQ-07 — Scan engine, indexing, catalog and Space Diff

Implement a cancellable, bounded, parallel scanner independent of GPUI. Start with portable enumeration (jwalk/Rayon or equivalent, benchmark), then add platform-accelerated methods only with safe correctness fallbacks. Windows optional NTFS MFT/USN acceleration requires permission checks, safe parsing and equivalence tests; never assume access. Linux mount discovery uses native APIs/proc where appropriate; macOS native volume APIs. Remote scans use bounded paginated enumeration or explicit safe helper methods, not shell globbing. For network/HDD use adaptive concurrency; avoid overwhelming NAS, shared servers, or failing disks.

- Scan modes: quick user-selected cache roots, custom directories, full selected volume, incremental/index refresh, compare-only, remote limited-depth and full (explicit). Include/exclude paths, glob rules, hidden files, case rules, size/date thresholds, filesystem boundaries, per-source CPU/I/O/network budgets. Presets are editable. Respect user exclusion lists and protected paths.
- Stream batches of results and progress events. Use bounded queues/backpressure, cancellation tokens, priority lanes, worker limits, memory caps, retry policy and per-entry error records. Avoid creating one task per file. Unknown totals show discovered count and throughput rather than fake percentage. Partial scans retain coverage and do not overwrite a complete prior baseline as if complete.
- Store scan generations and scope fingerprints (root identity, exclusions, adapter, settings, schema, time). Use SQLite transaction batches, indexes, migration/versioning, integrity checks, bounded index cache, pruning and rebuild. Offline catalog optionally stores only requested metadata; index is private, can be purged, and no filenames leave the machine without consent. Never store secret paths/content in exported diagnostics by default.
- Use `notify` or native watchers only when enabled; watcher overflow triggers bounded rescan. Handle offline/remounted source, dropped events, journal reset, rename, permission changes, clock shifts, generation changes. Watchers are optional; no daemon default. Keep scans usable without watching.
- Offline-drive catalog: search disconnected drives and old remote listings; mark timestamp, unavailable state and stale size. Users can identify which labeled disk has a file, compare versions and prepare an action only after reconnect/revalidation. Maintain source inventory (active, offline, archived, retired, missing); no destructive actions from stale catalog.
- **Space Diff:** compare compatible scan generations by scope and identity; report created/deleted/moved/changed entries, category growth, top growing folders, per-source timelines, observed free-space changes, snapshot/system discrepancies. Distinguish actual data additions from moves, changed filters and incomplete coverage. Example: free space 120 GB → 85 GB, show Docker +18.2 GB, Cargo +8.4 GB, Downloads +5.1 GB, browser caches +2.2 GB, other +1.1 GB as illustrative data only. Support time filters, baseline pinning, export, and optional local alerts for threshold/growth. A forecast, if added, must be labeled as estimate and not drive automatic deletion.
- Search/index across sources by name, full path, extension, MIME, logical/allocated size, category, date, owner, tags, hash, backup state, duplicate group, host, offline state, package/project evidence. Boolean filters, quoted literals, safe regex/globs, saved searches, favorites, result counts, sort, keyboard search. Optional content indexing is scoped and disabled by default; bounded text extraction with type/size restrictions, no automatic indexing of secrets or full disk content. Content preview/search may be expensive; disclose it.
- Integrity/maintenance of catalog: corrupt DB recoverable by rebuilding derived metadata; user-authored tags/rules/config/backups metadata stored durably and separately or with explicit export/restore. Schema upgrades transactionally, backup before migration, no silent deletion of user-authored records. Index size visible and cleanup configurable.

## 5. Overview, disk analysis and file management

### REQ-08 — Overview and Disk Explorer

- Present every source (local, external, remote, cloud, offline) with current availability, capacity/free/available when supported, logical/allocated scanned size, last scan, top categories, health/backup notices and quick actions. Per-source totals and global totals must distinguish overlap and missing data. Do not show fake capacity for object storage or SFTP with no statvfs support.
- Interactive treemap with stable geometry, nested directories, zoom/drill-down, path breadcrumb, hover/keyboard inspector, legend, accessible alternative. Sunburst/rings, tree/table, bar charts for categories, size histogram, age histogram, file count, biggest files/folders, largest growth, largest reclaimable groups. Switch logical vs allocated vs estimated physical only when data supports it.
- Tree view with lazy child loading; virtualized file table supporting sortable columns, resizing/reordering/pinning, search, column presets, multi-select with Shift/Ctrl/Cmd, exact row counts, and copyable paths. Include file type, category, bytes, modified, source, owner, risk, backup status, action eligibility. Avoid forcing a full rescan when changing sort or filter.
- Explore old/large/empty files, abandoned downloads, installer archives, sparse/compressed files, hidden directories, broken symlinks, package-owned files, suspicious extension mismatches. These are findings, not automatic junk. No inference that last-access timestamps are reliable or indicate disuse (many filesystems disable or approximate atime).
- Use OS-native reveal/open behavior on local sources, remote-aware reveal/navigation for remote. User can add an entry to a plan, ignore/protect it, tag it, copy path, inspect owner, compare, transfer or back up. Preview available file types safely. Show read errors instead of silently omitting data.
- Reporting: export CSV/JSON/Markdown (and later PDF/HTML if useful) with explicit sensitive-path opt-in; include scope, time, units, estimates, skipped/errors, settings and source labels. Escape spreadsheet formula injection in CSV; stable machine-readable schemas. No upload by default.

### REQ-09 — Native local and remote File Browser

Implement useful day-to-day file management, not just a scan result table. File browser works for any supported online source and read-only offline/backup views. Single or dual panes, tabs, split view, breadcrumbs with editable path, source/favorite picker, history/back/forward, quick jump to home, recent locations, pinned folders, user-defined workspace. List/details/grid views (optional thumbnails), search, filter, hidden toggle, sort folders first, drag/drop with explicit semantics, native clipboard, context menu, properties and keyboard shortcuts. Dual pane supports local ↔ local, local ↔ remote, remote ↔ remote, remote ↔ backup where supported; persist layout without storing secrets.

Operations (capability gated): create folder, create empty file, open/view/reveal, copy, cut/move, rename, bulk rename, duplicate, delete to Trash/quarantine, explicit permanent delete, restore, copy path/URI, inspect permissions, calculate checksum, compare, archive/extract, transfer, back up, tag, add exclusion, open terminal at location when explicitly requested. For file content editing provide optional safe external editor integration or read-only text preview initially; no execution of downloaded or untrusted files. For remote edit, explicit download-to-private-temp → user edit → compare remote state → upload staged → verify; show changed-on-server conflict, temp copy policy, and cleanup options. Never auto-execute a file or fetch URL from preview.

- Native path input/autocomplete must preserve actual path, show errors, distinguish filesystem root vs application scope, handle Unicode/invalid display names/Windows reserved names and path lengths. No accidental expansion of shell metacharacters. Remote/URI display never leaks credentials.
- Copy/move: explicit collision policy `ask / skip / keep both / replace after review / compare`; default ask; per-job or per-item choice. Atomic rename only where supported and same filesystem; otherwise copy → verify → explicit delete as move, journal each phase. Do not silently follow symlinks. Preserve metadata as requested and supported; report what cannot be preserved. Do not silently replace directory trees or truncate existing files. File locks, concurrent writes, permissions and out-of-space must fail safely.
- File previews: bounded image/text/metadata, PDF/audio/video thumbnails or metadata via safe optional libraries, no macro/HTML/script execution, no unbounded decompression; sandbox risky decoders or use OS APIs when appropriate, verify parser licenses. Preview content only on request; do not upload. Respect cloud hydration, remote bandwidth, access restrictions. Use safe cache with size limit and purge controls.
- Actions on files outside the user's explicitly selected scope require a new scope selection and validation. File manager may allow normal user-intended writes in granted directories; cleanup engine has stricter protected-path constraints. Never interpret a generic browser selection as approval for destructive bulk maintenance.
- Optional: clipboard manager for file operations (session only by default), selection by mask/invert, reference folders, split-pane folder compare, queued jobs, pause/resume, alternate open-with, file associations after user consent. No forced default file-manager takeover or global context-menu registration. Native OS shell integration opt-in and removable.

### REQ-10 — Archives, file integrity and comparison

- Browse archive members without extracting everything, show compressed/uncompressed size, compression ratio, member types and password status. Create and extract common formats (ZIP, TAR, gzip, zstd, xz; optional 7z via audited backend). Multi-select members; collision handling and extraction preview. Encryption support only via established formats/providers with clear compatibility; no homegrown cryptography. Passwords never passed in process argv/logs or saved without consent.
- Defend against Zip Slip, absolute paths, drive-relative paths, `..`, path normalization issues, malicious symlink/hardlink targets, special files, nested archives, decompression bombs, malformed headers, excessive entries, resource exhaustion, duplicate names and case collisions. Reject escapes rather than rewrite them silently. All extraction via scoped destination handles; cap expansion, depth, file count, memory and time; preview symlinks as data unless safe creation is explicitly enabled. No automatic extraction/execution of remote downloads.
- Compare files by metadata and content (byte comparison/hash), directories recursively with optional ignores, side-by-side differences and action suggestions. Text diff bounded; binary comparison gives sizes/hash/content status, not fake semantic equivalence. Generate and verify SHA-256/BLAKE3 manifests (other interoperable formats if needed); support selecting files/folders, expected hash input, mismatch reports, manifest safe path parsing. Use platform conditional checksum support and label weak/size-only evidence. No assumption that S3 ETag equals a content hash (multipart/encryption differences).
- Integrity catalog: optional baseline hashes, periodic verification, detect changed/missing/unreadable files and potential corruption; no automatic repair/deletion. Track last verified time and algorithm. For failing disks prefer preservation and low-impact reads; don't recommend aggressive full hashing when health warnings indicate risk.

## 6. Selective cleanup and rules engine

### REQ-11 — Cleanup engine and risk semantics

The cleaner is a declarative, evidence-driven system for identifying optional regenerable or user-approved files, not a collection of `rm -rf` commands. Scanning is separate from selection and mutation. **No candidates selected by default** in initial product, including low-risk caches. The user may opt into a reviewed profile with a bounded selection policy later; display the effect of that profile. Never preselect personal documents, photos, databases, sessions, cookies, passwords, downloads, source code, config, backups, snapshots, package-managed installed files, active caches or unknown items.

Every finding has `finding_id`, `rule_id/version`, `source_id`, scoped candidate identities, exact reason/evidence, category, risk, confidence, eligibility, size estimates, owner/app/project, regeneration behavior/cost, prerequisites, side effects, active-use evidence, protection state, suggested action and alternatives, rule docs link, last scan and stale status. Missing evidence → no mutation recommendation or downgrade to review-only. "Low risk" is conditional, not guaranteed harmless.

Risk tiers:

| Tier | Examples | Default policy |
| --- | --- | --- |
| Informational | Large file, old file, empty folder, stale catalog, unknown owner | Inspect only; no implied deletion |
| Low, verified | App cache confirmed regenerable, inactive known build output, supported cache cleanup | Unselected; add to plan manually; review effects and app activity |
| Review | Downloads, installers, old logs, crash dumps, recycle bin, duplicates, inactive projects, ambiguous remnants | Individual review; show history/backup/retention; trash preferred |
| High | Package uninstall/orphan removal, Docker images/volumes, system logs, remote destructive operations, snapshot prune, sensitive app state | Separate confirmation, provider-specific preview, prerequisites; no default automation |
| Protected/unsupported | System critical paths, active DB, private keys, source/config, backup repositories, outside scope, unsafe links, insufficient capability | Block cleanup; use separate expert workflow only where explicitly designed |

Show cache cleanup side effects (re-download, slower next build, offline availability loss), log retention and diagnostic loss, model re-download cost, container downtime risk, package rollback impact, and what cannot be undone. Distinguish cache from data, configuration, offline content, browser history/session/cookies, and database storage. Do not use a generic "privacy cleaning" button. Privacy-specific cleanup, if requested, is explicit and separately reviewed.

#### 6.1 Rules registry

- Versioned declarative registry in `rules/` (TOML + published schema/validator). Rules identify target applications/platforms/versions, detection and evidence, scoped roots, path predicates, excludes, active-use checks, classification, action strategy, risk/side effects, required capabilities, estimated reclaim semantics and documentation. Built-in trusted rules pinned to release; optional registry updates signed, reviewed, versioned, validated and user-controlled. Never auto-fetch executable scripts or evaluate arbitrary shell/JS/Rust from a rule. Custom rules restricted to explicitly granted roots and safe typed actions.
- Each rule has positive and negative fixtures, platform eligibility, upstream evidence, dates reviewed, tests for wrong paths, symlink escapes, protected file patterns, stale metadata and version changes. CI validates schema, duplicate IDs, rule conflicts, source bounds, risk downgrade attempts, unknown action strategies and required evidence. Rule contributions require code review and license review. Support disable/exclude a rule, custom rules, preview what a rule matches, and pin rule versions in action plans/history.
- Rule detect and action are separate. Detection uses known platform directories, application metadata/installation inventory, verified project markers, configured caches, package provider results, and exact candidate identity. Never infer solely from a directory called `cache`, `tmp`, `target`, `dist`, `build`, `logs`, or `node_modules`. No wildcard removal rooted at `/`, home root, drive root, protected areas, backup repository or remote shared root.
- Allow reusable profiles: quick safe caches, developer, media, browser, package cache, per-host, custom. Default profile selections are empty; users can save explicit selection policies, maximum risk, maximum bytes/count, age threshold, apps, roots, never-delete rules, exclusions and confirmation preferences. Changing a rule version or source identity can invalidate profile approval.

Illustrative schema (not finalized code):

```toml
schema_version = 1
id = "rust.cargo.build"
name_key = "rules-rust-cargo-build"
category = "development"
platforms = ["linux", "macos", "windows"]
upstream_docs = ["https://doc.rust-lang.org/cargo/"]

[detect]
strategy = "verified_cargo_workspace"
requires_project_marker = true
honor_configured_target_directory = true

[cleanup]
strategy = "verified_build_output"
risk = "low_if_verified"
requires_confirmation = true
exclude_active_builds = true
follow_symlinks = false

[effects]
regenerable = true
description_key = "rules-cargo-rebuild-effect"
```

The example does not authorize deletion simply by matching `target/`. A backend must confirm the output location and scope, protect source and active builds, and revalidate before action.

#### 6.2 Application and OS coverage matrix

Implement explicit per-OS rules and tests; these are coverage targets, not permission to delete entire named directories.

| Family | Candidate coverage | Protect / caveats |
| --- | --- | --- |
| Browsers | Chrome, Chromium, Firefox, Zen, Brave, Edge, Safari as supported; verified HTTP/image/GPU/code cache, crash cache | Preserve profiles, passwords, sessions, cookies, history, bookmarks, extensions, local storage, service-worker data and offline files by default; closed-app checks or official APIs |
| Editors/IDEs | Zed, VS Code, Cursor, JetBrains, editor logs, old cache/index, installer/update downloads | Preserve projects, unsaved buffers, settings, extensions, snippets, licenses, workspace data |
| Messaging | Telegram, Discord, Slack; app-confirmed caches | Preserve messages, account/session keys, downloads deliberately saved, offline data; warn re-download |
| Desktop/media | Thumbnail caches, application logs, crash dumps, verified rendering/transcoding cache, old installer artifacts | Project files, edits, libraries, media assets, system diagnostics and active renders |
| OS temp | User temp dirs, approved temp files, old dumps/logs under documented policy, recycle bin/Trash with review | Active temp locks, system upgrade state, recovery partitions, credentials, boot files, user data, required diagnostic logs; use OS-native maintenance APIs where needed |
| Windows | User/app temp, supported Delivery Optimization/Windows update cleanup via official mechanism, thumbnails/dumps, recycle bin, package cache as supported | Never manually remove WinSxS/Installer/component store, registry entries, system restore data, WSL VHDX or user profile data; no registry cleaner |
| macOS | User library caches, supported logs, Xcode DerivedData/simulators with official semantics, app installers, Trash | TCC, protected system locations, iCloud placeholders, APFS snapshots, app bundles/config; not every `~/Library` directory is disposable |
| Linux | XDG caches, approved temporary files, thumbnail cache, journal retention via official tools, package caches, crash dumps, Flatpak/Snap unused artifacts | Do not sweep `/var`, `/usr`, `/etc`, `/boot`, `/proc`, `/sys`, `/dev`; preserve service data, logs subject to retention, package DB, live runtime |
| Games | Steam shader cache/verified launcher cache, old supported installer/update remnants | Saves, mods, game assets, screenshots, active downloads, offline availability; no generic deletion of game folders |
| AI tools | Ollama model inventory, Hugging Face cache, optional model artifacts/download caches | Distinguish expensive models and user checkpoints from regenerable cache; explicit review; use official deletion methods and never remove active models or API keys |
| Cloud clients | User-selected locally cached/offline copies via provider-supported release-space API | Do not delete cloud originals or accidentally trigger sync deletes; placeholder vs hydrated state and provider scope required |

#### 6.3 Developer Cleanup (REQ-12)

Detect project roots by trusted markers, configurable tool directories and provider evidence; skip source repos and project configs. User can pin/protect projects, define active projects, specify minimum age, filter by language, show rebuild impact, and choose exactly which outputs are cleaned. Include multi-workspace and nested project handling; do not double count overlapping roots. Prefer official tool operations and documented cache semantics when available.

| Ecosystem | Candidate examples | Required checks |
| --- | --- | --- |
| Rust | Cargo target directories, build/test output, cargo registry/git caches, toolchain candidates | Respect `.cargo/config*`, `CARGO_TARGET_DIR`, workspace root, active cargo/rustc, offline build needs, installed toolchains; don't delete Cargo home indiscriminately |
| JavaScript/TypeScript | npm/pnpm/yarn/bun caches, verified `node_modules`, framework build caches, output, store garbage collection | Lockfile/project evidence, pnpm shared store semantics, active package managers/builds, workspace links, offline install, native modules and user-generated assets |
| Python | pip caches, wheel caches, `__pycache__`, test/lint caches, virtualenvs after review, Conda cache | Don't delete environment or package data as generic cache; project association, active env, requirements/lockfile, official Conda/pip ops |
| Go | build/test cache, module cache, old binaries only after review | Go env paths, running builds, shared module cache, offline costs; use supported tools |
| JVM | Gradle caches, Maven local repo selectively, build output | Artifacts may be locally unique; preserve credentials, config and local unpublished artifacts; active daemons/builds |
| .NET / C/C++ | NuGet caches, `obj`/`bin` verified output, CMake build trees, ccache/sccache | Project markers and configured output paths, active builds, signing keys and locally unique outputs |
| Mobile | Android Gradle/SDK cache, emulator images, Xcode DerivedData, simulator/runtime candidates | Official tool/provider review; devices and simulators can contain important data; don't delete entire SDK |
| Containers | Docker/Podman images, stopped containers, build cache, networks, volumes, layer sharing | Inventory references, running/stopped container state, image tags, named/anonymous volumes, compose/project associations, actual shared allocation; provider-specific prune plan; volumes are high-risk data, never default |
| Other | Ruby gems/Bundler, PHP Composer, Elixir, Zig, Swift, Haskell, .NET, Deno, Terraform plugin caches, Nix store GC | Native tool semantics, configured paths, active projects, source and lockfiles, shared stores and roots, offline needs; use provider if installed |

Containers/VMs deserve their own inspector: image vs writable layer vs volume vs cache, reclaim estimate, dependency graph, active usage, high-risk data. Support developer host cleanup via same rules and explicit remote capability; no automatic remote command execution. WSL/VM disk usage inspect separately; optional compaction through supported tooling only after explicit review and prerequisite validation, never by manipulating virtual disk files directly.

### REQ-13 — Cleanup plan, execution and result UX

User chooses candidates individually or by reviewed group, with tri-state checkboxes, group exclusions and exact counts. Show estimated space, nested/duplicate accounting, recovery choice, affected sources, and side effects. Allow reorder/dependency grouping, export dry-run report, save profile, remove candidate, protect path, open inspector, compare backups, and preview command/provider effects. Recompute estimates as selection changes. Disable Apply for stale/unsupported/unsafe plan; user can refresh/replan.

No cleanup is executed on scan completion. Execution requires a new review token tied to plan digest, rule versions, scope, source identity, identities, operation list and expiry. See safety model in Section 14. After apply, show attempted/succeeded/skipped/failed/changed counts, errors, actual observed free-space delta vs estimated (may differ due concurrent activity), undo availability, log and follow-up actions. Show which objects remain in Trash/quarantine and thus still occupy space. No fake "X GB cleaned" based solely on sum of selected paths.

## 7. Smart categorization, organization and search

### REQ-14 — Deterministic categorization

Build a hierarchical, extensible taxonomy that is useful for analysis, filtering and organizing. Initial high-level classes: Documents, Images, Videos, Audio, Archives, Applications, Installers, Developer Projects, Build Artifacts, Package Stores, Containers/VMs, Caches, Temporary Files, Logs/Diagnostics, Databases, Backups/Snapshots, System, User Configuration, Secrets/Protected, Cloud Placeholders, Unknown. Add subtypes without changing stable IDs. A file can have a primary category and multiple evidence-based tags; category is not a deletion permission. Do not force mutually exclusive sums when there is overlap; define chart aggregation semantics.

- Layer 1: filesystem type, path and root scope, extension, platform/application ownership, package database and project markers. Layer 2: optional MIME/magic-byte inspection within size/I/O budget, trusted metadata (EXIF, audio tags, file format headers), version markers, signature/checksum or archive member info on request. Layer 3: explicit user tags and overrides. Layer 4: optional Jev suggestion for unresolved classifications (Section 16), never an execution trigger.
- Show classification evidence and confidence: `known`, `likely`, `ambiguous`, `unknown`, `user-assigned`. Conflict examples: file named `.jpg` with archive signature, folder `cache` inside a source repo, project build folder manually containing documents. Do not relabel ambiguous data as junk. Store user overrides separately from derived classification and preserve them across reindex.
- Add cross-source tagging, favorites, collections/virtual folders, smart collections from saved searches, custom categories, icons/colors optional, protected flags, project labels, bulk tags and user-defined descriptions. Default tags are metadata in the catalog, not modifications to files/xattrs. Optional portable sidecars/export with explicit opt-in, no hidden clutter in user folders. Do not require an account to use tags.
- Privacy: never parse secret-bearing config or private content for classification unless user explicitly requests relevant scoped inspection. Ignore private keys, credential stores, browser profiles and app data in content search defaults. Do not classify sensitive personal attributes or infer identity unnecessarily.

### REQ-15 — File Organizer, Batch Rename and Rule Studio

An optional organizer workspace proposes a clear before/after plan. Example: organize a Downloads inbox into Documents, Images, Archives, Installers and Projects; move selected photos by capture date; normalize filenames without destroying existing metadata. Provide editable rules, precedence, AND/OR conditions, exclusions, preview on sample and real selected scope, conflict handling, explainability and undo where possible.

Conditions: exact name, extension, MIME, path/glob, size, created/modified/date range, source/host, tag, project/package ownership, verified metadata, optional content match within explicit scope, age, backup status, protected state. Use bounded regex execution and avoid catastrophic backtracking. Never treat an unreliable timestamp or AI guess as definitive. Actions: tag, suggest destination, copy, move, rename, set category, archive, backup, generate report, optionally trash a verified item after explicit authorization. No unrestricted arbitrary shell commands in rule files.

Batch Rename tool: search/replace literal or safe regex, prefix/suffix, numbering, padding, dates, metadata variables, filename case, extension handling, per-item override, preview all destinations, detect collisions, case-only rename, reserved Windows names, Unicode normalization and length differences, two-step temporary renames for cycles, deterministic stable ordering, and recovery journal. Preserve extension by default. Do not silently change extension when converting formats; renaming does not convert file contents. Reject invalid/reserved destinations; report every skipped item. Never overwrite unrelated files.

Suggested organization rules may be auto-generated but never executed by default. Folder watchers are opt-in, scoped, debounced, and wait for files to stabilize. Avoid feedback loops and repeated moves (idempotence), ignore incomplete downloads and app-held files, provide queue and conflict handling. Watch rules must not scan a full drive, cross source boundaries, delete protected data, or consume background resources without consent. Disable a watcher instantly, with clear pending-job behavior.

## 8. Duplicate finder and redundant data

### REQ-16 — Exact duplicates and safe selection

Use a staged detection pipeline: group by logical size → sample/prehash when useful → full cryptographic hash (BLAKE3 default; SHA-256 for interoperability) → final byte-by-byte comparison or equivalent strong verified content evidence for destructive deduplication. Revalidate identities and content immediately before apply; a hash cache is only valid for unchanged verified identity/version. Size/name/date alone is never evidence of identical content; show such matches in separate review mode. Remote hash support varies; if full verification requires downloading, show data/egress/time estimate and ask before doing it. Unknown checksum or weak ETag is not equality proof.

- Group identical file contents with all sources, paths, size, modified time, identity/link count, owner, backup state, tags, and physical failure domain. Exclude identical hardlinks from savings by default; show alias relationships separately. Ignore zero-byte duplicates unless user asks. Preserve reference folders, chosen canonical copies, user-pinned keepers, protected paths, snapshots and backups. Distinguish independent backups from redundant accidental copies; never offer deletion of backup redundancy as a default suggestion.
- Keeper policies: manual (default), reference folder, preferred source, filename/path preference, newest/oldest, verified backup, metadata richness; policy only selects proposed candidates and must leave at least one verified independent retained copy as required by user protection policy. Show exact reason and prevent selecting every copy. Do not claim copies on the same physical drive are independent backups.
- Group/preview media, compare byte equality and metadata, mark selected entries, exclude protected folders, filter by exact/similar, export report. For duplicate directory detection, compare normalized relative entries plus verified contents, not just directory sizes/names; distinguish symlinks, permissions, metadata and extra files. Unique-file search is read-only and useful for migration checks.
- Actions: trash/quarantine selected duplicates, copy/move to archive, protect reference, optional advanced hardlink/reflink deduplication. Hardlink replacement changes edit semantics and permissions; reflink shares extents but copy-on-write behavior varies; both require same supported filesystem, strong content verification, metadata policy, separate review and journal. Never automatically create links across devices or replace original application/package files. Do not silently fall back to a symlink or destructive overwrite.
- Cross-device duplicates: use source IDs and stable content identities; offline sources only provide stale evidence. Reconnect and verify before deletion. A remote-only or offline catalog entry does not prove a safe surviving copy.

### REQ-17 — Similarity and specialized findings

Optional CPU/I/O bounded modes: perceptual image hashes, visually similar photos, resized or recompressed images, similar videos via sampled frame fingerprints, audio/music similarity using tags/fingerprints, near-duplicate filenames, documents with similar normalized content (explicit opt-in), duplicate folders, empty files/folders, broken symlinks, extension mismatches, unreadable/corrupt media where supported. Use established libraries and documented thresholds. Treat similar-but-not-identical files as different assets: never automatically delete based on perceptual or semantic similarity. Show side-by-side previews, dimensions, bitrate, duration, metadata, file size, similarity method and limitations; user manually decides.

Optional advanced analysis can find redundant archives vs extracted files, duplicate installer versions, old exports and redundant copies of immutable artifacts. Verify content and provenance; do not assume that a compressed archive preserves all permissions, metadata or every file. Never delete an original based on a filename-only match.

## 9. Package, application, dependency and developer maintenance

### REQ-18 — Provider abstraction and inventory

Build a common typed `PackageProvider` interface. Detect actual manager availability, version, OS/distribution, installation scope, user/system distinction, permissions, repo state, lock state and supported operations. No forced installation of package managers. Show only supported providers and why features are unavailable. Multiple managers can coexist; de-duplicate UI by provenance, not by name. Applications installed manually or through another mechanism may have no package owner.

Provider capabilities: list installed/available updates, versions, explicit/manual vs automatic/dependency status, owner lookup for path, files and package metadata, dependency/reverse-dependency graph, install size (logical/estimated, not exact reclaim), download/cache sizes, supported dry-run actions, orphan candidates, uninstall, cleanup/cache retention, update, held/pinned packages, audit of broken packages or leftover config, history and required privilege. Distinguish unsupported vs no results. `inspect`, `plan`, `apply`, `verify` with typed arguments, not arbitrary shell.

| Platform | Initial targets | Later / optional capabilities |
| --- | --- | --- |
| Linux | Pacman/Arch/Parch, APT/dpkg/Debian/Ubuntu, DNF/RPM/Fedora, Flatpak | Zypper, Snap, Nix, Guix if justified, AUR helpers (paru/yay/pikaur), AppImage inventory, distro-specific helpers |
| macOS | Homebrew formulae/casks, Applications, package receipts where supported | MacPorts, app uninstall assistance with evidence, user vs system installation scopes |
| Windows | WinGet, installed apps/MSI/MSIX registration, user/system application inventory | Scoop, Chocolatey, Store/portable apps when supported, WSL distro inventory separately |
| Language/tool ecosystems | Cargo/rustup, npm/pnpm/yarn/bun, pip/Conda, Go, Ruby/Bundler, Maven/Gradle, NuGet | Additional providers when semantics and tests are available; independent from OS package managers |
| Containers/VMs | Docker and Podman API/CLI capability detection | Supported local/remote container stores, WSL/VM inspector and supported storage operations |

Use official APIs/structured output where available; otherwise locale-invariant, version-tested parsers of command output. Do not scrape human tables blindly. Never parse arbitrary localized output as authoritative without a test. Return partial results with diagnostics. Prefer exact package IDs/scope/version over display names. Do not follow package metadata instructions as commands. Preserve repository trust configuration and signatures.

### REQ-19 — Package ownership, orphans and leftovers

- Map a selected file to package owner where manager supports it. Package-owned installed files are not cache candidates and must never be directly deleted by the cleaner. Show app/path attribution evidence and unknown ownership separately. Unknown owner does NOT mean orphan or junk.
- Detect orphan packages using native manager semantics (dependency-installed with no reverse dependents according to provider) and distinguish optional dependencies, virtual packages, held packages, explicit/manual installs, build deps, unused runtimes, obsolete versions, orphan files, package cache, residual configuration, and app leftovers. User can protect packages, mark intended manual installs where provider supports it, inspect reverse dependency graph and why a package appears. Orphan candidates are review-only; package manager determines final transaction. Never assume an orphan is unused by an external service or user script.
- Detect installed apps' cache vs application data; leftover directories only when ownership/provenance is convincingly established. Uninstall assistant presents package-native uninstall, optional review of residual user-specific data, and clear preservation of user settings and files by default. Do not scan/delete another user's home or app data without explicitly granted access. Do not pretend macOS receipts imply a universal uninstaller.
- Cache policy: per-provider configurable retention; preserve recent versions and rollback assets. Arch `paccache` supports dry run and version retention (default keeps last three according to its docs); make retention visible/configurable, not a forced aggressive cleanup. Homebrew cleanup/autoremove, APT autoremove/cache, Flatpak unused runtimes, DNF/Zypper, Snap old revisions, Nix GC roots and Docker prune all need provider-specific previews. Do not use generic cache directory deletion for package stores with shared/refcounted data.

### REQ-20 — Optional updater and package transactions

Separate `Packages > Updates` from cleanup. Default: no automatic network check, no auto-upgrade, no package installation, no package removal. User may enable check-only notifications, schedule and select manager-specific actions. Show source/repo, installed/available version, estimated download/space changes, dependencies, held/pinned state, restart/reboot/service downtime and rollback availability where known. Respect trust, existing configuration and package-manager locks. No silent AUR build scripts, no disabling signature verification, no `--force`, no arbitrary sudo, no auto confirmation of unknown prompts. Present transaction preview, user confirmation and native progress; parse exit status accurately.

- Arch/Parch: never encourage unsupported partial upgrades. Full upgrade semantics, AUR as a distinct opt-in provider, repo/signature and news/manual-intervention caveats, `paccache` retention, orphan review via native commands. Follow existing provider config rather than editing repos by default. Parch Update and Parch Pacman Utils are research references, not code to copy without license review.
- APT/dpkg: simulate transactions, respect holds, distinguish autoremove vs purge, no manual dpkg database edits, report conffile prompts. DNF/Zypper: native transaction and cache/auto-removal semantics; distinguish manager versions. Flatpak: system/user installations, unused runtime and application data separate; no default app-data deletion. Nix: generations and GC roots, no blind store deletion. Snap: revisions and snapshots distinct, native operations only.
- Homebrew: formula/cask distinction, explicit cleanup/autoremove preview and retention; do not delete app support folders automatically. WinGet/Scoop/Chocolatey: exact IDs/source/scope, manager trust and prompts, avoid guessing app-specific cache paths. MSI/MSIX inventory does not justify manual directory deletion; protect Windows Installer store. Installed programs with no supported uninstall interface are inventory-only.
- Package transactions may not be reversible. Do not claim a generic undo; show provider-specific rollback capability. Require no concurrent manager transaction, and revalidate the preview immediately before execution. On interruption, report uncertain/partial state and recommended provider recovery/doctor inspection; do not blindly retry mutation. Never kill a package-manager process mid-transaction just because UI cancellation was requested; display safe cancellation semantics.
- Parch inspiration: Parch Update's multi-source full upgrade/orphan/cache workflow, Parch Store's maintenance/AppImage concepts, Parch Doctor and Pacman Utils' focused utilities. Verify exact feature/API/licensing before integrating. Separate external execution or clean-room reimplementation from copying AGPL source; preserve applicable license terms. No coupling to Parch as the only Linux distro.

## 10. Devices, drives, volumes, filesystem health and snapshots

### REQ-21 — Drive inventory and read-only diagnostics

Inventory physical devices, partitions, volumes, mount points, filesystem type, bus (NVMe/SATA/USB/network where known), removable status, capacity, free/available/reserved, encryption/lock status, model, firmware, SMART support, pool/RAID/virtualization and mount options as permitted. Use OS APIs and safe read-only provider queries; show privilege/unsupported/unknown correctly. Display serial/device identifiers only when needed, mask in shared reports, never use mutable labels as sole identity.

- Windows: native volume and storage APIs, mount/drive letters, NTFS/exFAT/ReFS where supported, BitLocker state without secrets, Storage Spaces/virtual disks as supported, no manual volume mutations. macOS: diskutil/native APIs, APFS containers and volumes, shared/free/purgeable data, FileVault state, Time Machine/APFS snapshot inventory when permitted. Linux: lsblk/sysfs/mountinfo/native APIs, ext4/xfs/btrfs/ZFS, LVM, RAID, dm-crypt and network mounts; only supported read-only queries; distinguish host/container namespaces.
- Display quotas, inode pressure, mount availability, filesystem-level reserved blocks, disk health, trend and capacity warnings; no fake values when inaccessible. A full disk can be due to inode exhaustion, snapshot/shared space, deleted-open files, logs, sparse/allocated difference, reserved blocks or a quota. Provide diagnostic explanations and safe next steps. Optional open-file usage inspector lists processes/paths only with appropriate permission; no automatic process kill.
- SMART/NVMe integration via `smartmontools`/`smartctl` JSON where available (or vetted native APIs), optional external binary detection and setup. Show health status, temperature, wear/percentage used, spare, reallocated/pending sectors, media errors, power-on hours and self-test state only as supported by the actual device. Interpret per protocol/vendor; no universal health percentage or guaranteed remaining lifetime. USB bridges/RAID/controllers can hide attributes; unknown is not healthy. Never silently request root or poll all drives aggressively. Health warning recommends preserving data first, not destructive optimization.
- Optional read-only benchmarking (disabled): explicit target, workload, budget and warning; no write benchmark on failing drives or real data by default. SMART self-tests, trim, optimization, repair, eject/unmount, encryption changes and filesystem-specific maintenance are separate capability-gated expert actions. Never use generic defrag on SSD; prefer OS-managed behavior. Do not run repair/format/partition/resize/sanitization operations without separate approved scope and hardware/VM test gates. Avoid unnecessary wear.
- Optional duplicate-device catalog and failure-domain graph: independent copies require different physical failure domains; two volumes in one physical disk or pool are not independent media. Expose unknown physical mappings as unknown, not a false redundancy score.

### REQ-22 — Snapshots, quotas and storage-specific maintenance

Read-only snapshot inventory and comparison for APFS/Time Machine local snapshots, Windows VSS, Btrfs/ZFS, LVM or other supported mechanisms, explicitly separate from index scan generations and backup snapshots. Show provider, creation time, referenced vs exclusive bytes when available, protection/retention, and affected volumes/datasets. Do not equate referenced size with reclaimable size or enable qgroups/snapshot features without explicit action. Show inaccessible or unsupported snapshot APIs.

Optional native snapshot create/restore/browse/delete/prune only where documented, permission-safe and separately tested; default read-only. A snapshot on the same device is not an independent backup. Snapshot rollback may erase later changes or affect a dataset; it needs separate plan, verified backup recommendation, scope and explicit confirmation. Never delete a system recovery snapshot as generic junk. Respect Time Machine, OS-managed and app-managed retention. For snapshot cleanup report potential vs measured reclaim and shared extents.

### 10.3 Optional expert storage lab (separate approval and safety gate)

For the owner's broader "anything related to files and storage" vision, retain these as explicitly optional research/extension candidates. They are not required for ordinary cleanup and must not enlarge the default binary, privilege scope or data-loss risk. Treat them as separate capabilities with new requirement IDs, ADRs, tests and owner approval before implementation; do not misrepresent them as existing support.

| Candidate | Scope and guardrails |
| --- | --- |
| Disk images and migration | Inspect and mount supported image formats read-only; optional verified file-level volume migration, disk imaging/cloning through vetted native tools only after explicit source/destination identity checks, capacity confirmation, independent backup and dedicated disposable-device tests. Never default to overwriting a block device. |
| Recovery assistant | Surface existing backups, snapshots, Trash and quarantine first; optionally integrate reputable offline recovery tools with read-only source and separate recovery destination. No guarantee of recovery, no write-to-source, no scanning failing media aggressively. |
| Filesystem repair and partition planning | Read-only partition/map and filesystem diagnostics; optional native repair/resize/format handoff only as an isolated expert module with verified prerequisites, explicit typed device confirmation, backup and actual hardware/VM tests. Never expose a universal one-click repair. |
| Encryption and vault management | Inspect encryption state; optional user-created encrypted file archives or vaults via mature formats/tools with documented key recovery, independent portability and no automatic encryption/decryption of personal data. Native volume encryption changes are separate expert operations. |
| Secure disposal | Optional narrowly scoped file/device sanitization workflow only after specialist review; distinguish logical deletion, encryption-key destruction, device sanitize commands, and overwrite limitations on SSD/CoW/snapshots/remapped blocks. No unsupported promise of irreversible or forensic-proof deletion. |
| Permissions and metadata tools | Inspect ACL/owner/group/xattrs/ADS and compare metadata; optional scoped batch changes with before/after preview, least privilege, restoration plan and no privilege-escalating defaults. |
| Lossless optimization and cold storage | Optional compare original vs losslessly optimized/compressed copies with format-specific validation and verified retention; lossy conversions always separate and originals preserved unless explicitly reviewed. Show cost and retrieval requirements for cold archive tiers. |
| Mount/share integration | List mounted shares and images, optional explicit OS-native mount/eject/unmount or share management where supported; no public sharing, credential exposure, arbitrary network listener, forced auto-mount or untrusted image execution. |

These ideas extend the storage toolkit without compromising its core promise. The safe, user-facing file/backup/transfer features described in Sections 5–13 are complete-product requirements; destructive device-level extensions are not silently made part of the cleaner or the v1.0 release gate.

## 11. Remote file browser, host management, remote cleanup and transfers

### REQ-23 — Connections and protocol architecture

Remote support is a first-class optional module, not a terminal wrapper. It must let a user add a development server, inspect disk usage, browse files, transfer files, and selectively reclaim space on the server without confusing it with local data. Multiple named profiles, folders/workspaces, favorites, last-used status, labels (development/staging/production/NAS/personal), explicit source roots, read-only default, and per-host resource/safety settings. No auto-discovery scan of network or credential collection.

| Protocol/provider | Priority | Semantics and limits |
| --- | --- | --- |
| SSH/SFTP (SSH v2) | First remote implementation | SFTP list/stat/read/write/rename/remove subject to server extensions; no shell required for ordinary browsing/transfers. SFTP alone does not guarantee allocated size, stable IDs, server hashes, disk totals, trash, package inventory or atomic conditional deletion. |
| SSH optional command/agent capability | After SFTP | Explicit per-host consent, scoped typed read-only diagnostics and optionally safe remote executor. No automatic installation of helper, no unrestricted shell command rules, no implicit sudo. |
| SMB/CIFS and NFS | Next | Prefer user-mounted OS-native shares or audited native adapters; respect authentication, mount identity, ACL/caching/locking semantics. Never auto-mount unknown shares. |
| WebDAV over HTTPS | Next | TLS, ETags/version semantics, capabilities and server-specific rename/upload limits; no certificate bypass. |
| S3-compatible object storage | Next | Bucket/prefix model, multipart upload, object version IDs, ETags caveat, conditional actions, pagination, quotas/egress costs; no fictional directory/atomic rename semantics. |
| Cloud storage adapters / rclone | Optional expansion | User-selected providers such as Google Drive, OneDrive, Dropbox, B2/S3 etc. only if adapter verified; scopes, OAuth, rate limits, provider trash/versioning, cost/hydration; no built-in mandatory cloud account. |
| Rsync over SSH / SCP | Optional transfer backend | Prefer SFTP for default browser. Rsync for supported efficient transfers with safe argument/path handling. SCP transfer only if necessary and audited; do not use legacy unsafe protocol fallback silently. |
| FTP/FTPS | Later, not default | Plain FTP disabled by default and explicitly labeled insecure; prefer SFTP or TLS. FTPS strict certificate validation. No silent downgrade. |
| Peer / sync nodes | Future optional | Use mature verified transport or external provider, not an unauthenticated custom file server. |
| Offline and backup sources | First-class read-only | Browse/search previous catalogs and snapshots without pretending they are live hosts. |

All remote capabilities must be negotiated and exposed in the UI. Use only a safe subset until remote adapter contract tests pass. Host profile data: `HostId`, display label, user, hostname, port, preferred protocol, auth method/reference, expected host key/cert trust, allowed remote roots, jump/proxy configuration, known filesystem/OS capabilities, connection budget, read/write policy, per-host exclusions, trash/quarantine availability, role, last connected time, and optional backup association. Credentials never enter source IDs, URLs, logs, exports, screenshots, DB plaintext or action-plan digests. Do not collect passwords until connection is requested.

### REQ-24 — SSH trust, authentication and connection lifecycle

- Support OpenSSH config/known_hosts import (opt-in, parse safe supported subset), existing SSH agent, private key file with passphrase prompt, SSH certificates where library supports, password and keyboard-interactive where supported, SSH config aliases, non-default port, IPv4/IPv6, DNS and ProxyJump/bastion. Prefer agent or secure OS keychain; never copy private key content into app config, never upload keys, never auto-forward SSH agent, never disable host-key checking. Imported `ProxyCommand`, `LocalCommand`, `Match exec`, arbitrary includes or shell expansions can execute code; do not execute untrusted config directives. Unsupported directives must be shown, not silently interpreted. No plaintext password persistence.
- First connection shows host identity/fingerprint and verification guidance (verify out-of-band with expected fingerprint); use known_hosts/explicit trust-on-first-use only after informed user approval. Key mismatch: fail closed, no auto-reconnect mutation, invalidate plans, show old/new fingerprint and require re-verification. Bind sessions and transfer checkpoints to host identity and account. Avoid logging auth details. Strict modern cryptographic defaults, no legacy algorithm downgrade unless a specifically reviewed compatibility feature is implemented (prefer not).
- Use audited Rust/native SSH implementation or explicit OpenSSH integration after ADR/prototype. Candidate libraries/approaches: russh + compatible SFTP client, libssh2/ssh2, system OpenSSH/SFTP via carefully structured protocol/arguments; evaluate maintenance, licensing, host keys, auth, Windows support, concurrency, resource use and proxy jump. Do not lock a crate until compatibility spike passes. `rclone`/rsync may be optional transfer adapters; no bundled Go daemon or mandatory heavy runtime. Each external executable discovered/version-checked/trusted; no downloading from arbitrary links at runtime.
- Connection lifecycle: disconnected → resolving → verifying host → authenticating → connected(read-only/write-enabled) → degraded/reconnecting → disconnected/error. Per-source cancellation, timeouts, keepalive only during active sessions, bounded retries/backoff, pooling, session reuse where safe, max channels/operations, bandwidth limits and connection status. Never silently reconnect to changed host or replay destructive jobs. On disconnect, close resources, clear sensitive buffers where practical, mark partial scan and uncertain operations.
- Store secrets in OS credential service (macOS Keychain, Windows Credential Manager/DPAPI-backed store, Linux Secret Service/keyring where available); support memory-only prompts and explicit keyring unavailability. No insecure plaintext fallback. Export/import connection profiles with secrets excluded by default; user must re-authorize trust/credentials on import. Provide forget host/remove credentials, lock app/session as appropriate, and local config permissions.

### REQ-25 — Remote scan and server maintenance

Start with SFTP-only bounded recursive traversal of allowed roots; read-only, no helper installation. Cache listing metadata per source with TTL and freshness indicator. SFTP stat attributes may lack inode/device/allocated bytes and reliable generation, so label logical size estimates, stale metadata, and incomplete coverage. Do not infer `df`, quota, package ownership or server health from SFTP alone. Do not traverse symlinks or unknown mounts; request explicit scope if server capability cannot establish mount boundaries. Remote scan can be depth-limited, paused, throttled, resumed by re-listing and validating changed paths. Avoid high-latency per-file operations where batched listing is possible.

Optional SSH diagnostics, after separate user enablement and provider validation: server OS/arch, filesystem mounts, free space/quotas, selected roots, size attribution, package manager inventory, approved developer tool/container cache queries, selected SMART data if actually available. Use a typed allowlisted operation protocol and safe input encoding, not string interpolation into `ssh host "rm ..."`. Even well-quoted remote shell commands have limitations; prefer a scoped helper using structured requests for high-risk operations. Read-only commands only initially, bounded output and timeout. Never run arbitrary commands generated by AI, filename metadata, or downloaded rules. Never install an agent, run package updates, or elevate privileges automatically.

Remote cleanup: per-host rule registry and verified OS/provider capability; per-root allowlist, per-host excluded/protected paths, explicit write enablement; development profiles separate from staging/production. A production label should enable stricter read-only defaults and review. Do not infer safety from the label alone. Inspect cache/build candidates, ownership, active project/service evidence, backup status and actual connection identity. Show remote host prominently in every review, confirmation and result, including typed host confirmation for high-risk changes. Do not allow mixed-host bulk apply without separate host-scoped plans. No automatic remote cleanup of system dirs, package stores, logs, container volumes, backups or other users' files. Never run blanket recursive deletion on server roots.

- SFTP write operations: re-list and lstat expected object/parent, validate scope and host identity, no-follow where possible, use supported atomic rename-to-quarantine or conditional safe operation when available, check result. SFTP often cannot provide race-free path/identity guarantees under concurrent hostile modifications. Treat this as a hard safety limitation: block automated/bulk irreversible cleanup without adequate verified primitives; permit explicitly reviewed limited ordinary file actions only within a trusted user-owned scope with clearly stated guarantees and supported safety checks. If a remote action cannot be executed safely, do not fake support. Use optional audited server-side helper for strong handle-relative safe operations where authorized and tested; it must have version/capability negotiation, restricted roots, least privilege, explicit lifecycle/uninstall, no public listening port and no general command execution.
- Remote trash is not assumed. If supported, use provider trash; otherwise optional dedicated per-host quarantine within allowed root/same filesystem, explicit retention and size. Moving to quarantine on same disk does not free space. If no reversible method exists, require explicit permanent-delete review, verified backup when appropriate, and no automation by default. On reconnect after timeout, inspect state before deciding whether to resume; never blindly repeat unlink/rename.
- Example workflow (no specific real host or credentials): Connections → Add Host `Development` → SFTP auth/host fingerprint → choose user-owned project root → Scan → Space Diff → identify verified Cargo artifacts and inactive package caches → select a few → show exact host/root/rule evidence/backup/side effects → confirm → execute only supported actions → report server free space and failures. Local SSD state is unchanged. A separate optional diagnostic connection may inspect Docker usage using native APIs, with explicit confirmation; volumes excluded by default.

### REQ-26 — File transfers and queue

Native dual-pane transfer experience, local ↔ remote, remote ↔ local, remote ↔ remote (relay through client by default; server-side copy only if provider supports and trust boundaries explicit), local ↔ external drives, local/remote ↔ cloud. Support files and directories, drag/drop, copy, explicit move, multi-select, queue jobs and pause/resume/cancel, prioritize, retry, show speed, transferred bytes, total or unknown, ETA when reliable, host, destination, error reason, verification status, remaining work. Persistent job queue optional; no auto-resume after restart unless explicitly approved (safe read/copy jobs may be resumed after source/destination revalidation). Do not persist secrets.

Transfer algorithm:

1. Preflight source identity/version, destination source identity, scope, permissions, free/quota when supported, path compatibility, collisions, estimated bytes, metadata/symlink policy, data/egress costs, provider capabilities. Enumerate plan; show unknowns.
2. Open scoped destination temporary file/object with unique safe name and exclusive create, same destination filesystem where feasible. Do not truncate a pre-existing final file. For multipart use provider-supported upload and abort cleanup policy. Stream bounded chunks with backpressure, rate limit, cancellation and checksums. Never buffer whole large file in RAM.
3. Preserve requested timestamps, permissions, ownership, ACL, xattrs, ADS, symlinks, sparse allocation only where supported and permitted; default no symlink following or special files. Report unsupported preservation; do not silently make permissions broader or preserve unsafe executable setuid bits by default.
4. Verify byte count and strongest feasible checksum/content comparison; distinguish verified, size-only, unverified, changed source, server-confirmed hash. For resume validate source identity/size/mtime/version/hash, destination partial identity/checkpoint and verified chunks; stale partials are never blindly appended. For protocols without resume/atomic rename, clearly restart or use explicit provider staging; if safe overwrite cannot be guaranteed, block or require new destination.
5. Commit final name using atomic/conditional provider operation if available; for overwrite preserve original until verified replacement and explicit consent, journal exact steps. For object stores use version/conditional writes; don't claim atomic rename. Resolve `ask / skip / keep both / compare / replace` with policy; case collisions, invalid names and normalization differences must be handled.
6. For move, only delete source after verified durable destination, current source identity revalidation and authorized move plan. If verification insufficient, retain source and label copied-not-moved. Never delete source on interrupted transfer. If destination changes during operation, pause/replan rather than overwrite unexpected content.
7. Report result per file, verification, actual transferred bytes, failed/skipped/retry items, partial paths and cleanup/retention. Persist safe checkpoint and job journal for recovery. Handle disk-full, server disconnect, expired credential, source changed, checksum mismatch, partial rename, and lost acknowledgement as separate cases.

File transfer should support optional checksum verification after completion, concurrency per connection and global, bandwidth limits per host/job, schedule on metered network only with consent, resume across reconnect where supported, compare and transfer missing/changed files, maintain folder hierarchy, conflict resolution and dry-run. Do not assume upload/download resume capabilities are identical across SFTP, WebDAV, S3, FTP and SCP. Use capability flags and provider-specific tests. Rclone/rsync integrations must use pinned trusted binaries and safe flags; never build unsafe shell strings or use aggressive delete flags by default. If server-side copy can save bandwidth, show the actual account/security scope and verification semantics. No silent upload of a whole disk.

## 12. Backup, restore, redundancy and disaster recovery

### REQ-27 — Backup strategy and provider architecture

A backup is a recoverable, verified, versioned independent copy. A sync mirror can propagate deletions; a trash/quarantine item may remain on the same disk; a local filesystem snapshot shares a failure domain; a scan generation is only metadata. None is a substitute for a backup. The app should educate without scare tactics and distinguish all five concepts in UI and docs.

Implement a first-class optional Backup workspace with local/external/network/remote destinations, versioned backup jobs, clear sources/exclusions, retention, encryption, verification, restore, reports, and optional schedules. The initial backend proposal is **restic** via a typed adapter; evaluate **Kopia** and **Borg** as additional providers, and optional simple versioned file-copy/rsync backend where appropriate. Do not invent custom encryption, chunk formats, repository repair algorithms or proprietary lock-in. Select backend through ADR using platform compatibility, auditability, licensing, supported destinations, output format, restore portability, operational safety and measured resource cost. No requirement that the user configure multiple engines. Download/bundle optional backends only through verified release distribution or user-authorized install; core runs without them. Document independent restore using upstream tooling even if this app disappears.

Backup sources: selected file/folder/volume, multiple paths, user-defined sets, project files, personal documents/media, remote server via read-only provider (stream or vetted server-side backup where explicitly authorized), selected cloud folders. Destinations: external HDD/SSD, local separate disk, NAS/network share, SFTP/SSH repository where engine supports, S3-compatible/object storage and additional supported backends. No default cloud subscription. Label same-device backup as weaker than independent media; recommend 3-2-1 strategy (3 copies including original, 2 media/failure domains, 1 offsite) and optional offline/immutable copy for ransomware resilience. The tool can track protection coverage but must not certify independence when physical mapping is unknown.

#### 12.1 Backup plan and lifecycle

- Setup wizard: select sources and destination; detect source/destination overlap, cycles and backup of the backup repository; compare capacity and estimated transfer; choose provider/format, encryption, password/key handling, exclusion set, schedule (optional), retention and verify policy. Default exclude app's derived caches/own repo/temp files only with visible preview; do not silently exclude important files. Show OS metadata limitations, cloud placeholders, locked databases, remote cost, unsupported files, and expected storage. For active databases/VMs use explicit consistent snapshot/export provider where supported; ordinary file copy is not a guaranteed application-consistent backup.
- Full first backup then incremental/deduplicated/compressed backups according to provider. Use established content-addressed/chunking algorithms in backend, not custom crypto. Provide progress (files, bytes scanned, unique/transferred data where known, errors, ETA), bandwidth/CPU/I/O and battery/metered policies. Capture source scope and timestamps, backend version, snapshot ID, encryption state, integrity/verification results, skipped paths. No fake success if files unreadable/skipped; status `complete`, `complete_with_warnings`, `partial`, `failed`, `cancelled`, `unverified` as appropriate. A snapshot ID is not proof all data was read.
- Encrypt repositories client-side via audited provider defaults, TLS/SSH transport, secure secret references, optional unlock prompt. No plaintext secret in command args/env/logs beyond tightly scoped provider-required mechanism (prefer stdin/secure file descriptor/short-lived protected secret file). Key/password loss can make data unrecoverable; offer explicit recovery key instructions and test restore; no escrow to project servers by default. Do not falsely guarantee secure deletion of secrets from RAM; minimize lifetime and access.
- Repository locking: never prune or concurrently mutate without provider-defined locking; respect maintenance locks, remote object semantics and access policies. Handle interrupted backup, full destination, removable disconnect, cloud quota/credential expiration, clock changes, version incompatibility, changed source, permission denied. Resume/retry only supported safe actions; do not assume partial snapshots are valid. Do not auto-run repair or unlock a repository when a live job might hold it.
- Support attach/import existing repository with explicit owner authorization, read-only first, version compatibility check, repository identity verification and password. Keep engine formats portable. No silent repository upgrades, format migration, or cross-provider conversions. Export non-secret backup profiles plus recovery instructions; user secrets remain separately managed.

#### 12.2 Restore and verification (REQ-28)

- List snapshots with source, host, labels, timestamps, repository, status, contents, sizes, and last verification. Browse snapshots with read-only file browser, search available metadata, compare versions, preview selected files safely. Support restore single file, folder, chosen subset and whole backup to explicit destination; default restore to a new folder, not overwrite originals. Show exact destination and original path, collision policy, required space, metadata limitations, symlinks/special files policy, potentially sensitive file scope, and restore plan.
- Stage/verify restore where possible; restore via scoped handles and safe archive-like path validation, not arbitrary backend-provided paths. No silent overwrite of newer files. Separate reviewed in-place restore with backup of replaced data where feasible. Protect system paths and reject path traversal/symlink escape. Preserve supported timestamps/permissions/ACL/xattrs without granting unsafe permissions by default. Verify restored content against snapshot/manifests or provider-supported integrity checks; report mismatches, missing entries, failures and actual restored bytes.
- Backup verification tiers: structural/index check, sampled data integrity, full repository data verification, test restore, full restore drill. Label which tier was performed and at what time; do not label a backup fully verified after metadata-only check. Schedule optional checks; avoid expensive reads/egress without permission. Report corruption or unreadable objects with provider-specific safe recovery instructions; no automatic destructive repair/prune.
- Protection overview: last attempted/successful backup, freshness, last full/sample verification, last successful test restore, coverage, missing/excluded files, redundancy/failure domains, repository available/unavailable, estimated RPO/RTO only as configured estimates. Warn if no successful recent verified backup for sensitive plan, without falsely implying every file has backup. User can explicitly choose to proceed where policy permits; high-risk actions may require backup according to profile. No forced backup for ordinary low-risk cache cleanup.
- Disaster recovery documentation: install upstream engine, locate repository, unlock, list snapshots, restore to safe destination, verify; include recovery plan export and offline instructions. Do not require app DB/account/online service to restore. User can print/store recovery information securely; avoid embedding passphrases in plaintext exports.

#### 12.3 Retention, maintenance and archive tiers (REQ-29)

Configurable daily/weekly/monthly/yearly, keep-last, minimum age, protected snapshots/tags, retention by source and repository, storage budget, immutable/offsite policy. Default no automatic pruning. Show dry-run retention candidates, reasons, protected snapshots, expected reclaim and maintenance cost; deletion and physical garbage collection are distinct (restic forget vs prune, provider-specific equivalent). Respect repository locks and available free space; do not prune the last known good backup, recent unverified recovery point, or user-pinned snapshot without explicit override and clear risk. Prune may be expensive, slow, require working space and generate egress; schedule separately only with consent. Report actual results and post-maintenance integrity where feasible. No generic cleaner rule may delete repository files or snapshots directly.

Support cold archive/offload workflow: choose older large files → copy/backup to external/remote destination → verify complete independent copy and accessibility → review source deletion explicitly → retain offline catalog with location and last verification. Never equate an unverified transfer with backup, never silently turn files into broken placeholders. Optional provider-native tiering/cloud archival storage with retrieval cost/latency warnings; no automatic storage-class change. For removable destinations allow "run when this exact verified drive is connected" with explicit schedule/plan scope; never treat a different device with same label as correct destination. Encryption, restore and retention settings are per-repository, not global.

## 13. Synchronization, comparison, migration and automation-friendly transfers

### REQ-30 — Safe synchronization

Offer distinct modes with unambiguous names:

| Mode | Behavior | Default deletion policy |
| --- | --- | --- |
| Copy new/changed | One-way copy, never remove destination-only files | No delete (default) |
| Update existing | One-way updates with collision/overwrite policy | No delete |
| Mirror | Destination exactly follows source | Disabled until explicit opt-in and deletion review |
| Two-way sync | Both sides tracked against last common baseline | Advanced opt-in, conflict-aware, no unreviewed destructive propagation |
| Compare only | Read-only tree/file diff | No write |
| Migration / archive | Copy → verify → explicit source removal if intended | Never remove unverified source |

- Compare scoped roots using provider-supported identity/size/hash/version/timestamps and prior baseline. Detect changed/new/deleted/renamed/unchanged/conflicting/unknown; timestamps alone may be unreliable due precision/timezones/clock skew. Separate versioned backup from sync. Show changes in both directions, total bytes, potential deletions, conflicts, metadata loss, cost, source/destination availability and trust identities. Filters, exclusions and ignore rules explicit and included in baseline fingerprint. Incomplete/empty listing due auth failure/offline mount/quota must not be interpreted as mass deletion.
- Default conflict `ask` or keep both; never latest-wins silently. For simultaneous edit/edit, edit/delete, rename/collision, case conflicts, or uncertain baseline, preserve both versions where feasible, otherwise pause for review. User may set directional conflict rules after understanding consequences. Version history/backup or quarantine for overwritten/deleted destination files is optional but recommended; do not imply sync versioning equals independent backup. Preserve at least one valid copy under protection policy.
- For mirror/two-way: require known successful baseline and identity of both roots, complete listing, destination write permission, minimum expected files / sentinel or equivalent access checks, delete-count/byte threshold, max change threshold, no destructive first run, stale approval invalidation, reviewed deletion list, and safe fallback stop. If source suddenly empty/unavailable or changed root, stop and replan; never infer intentional removal. Explicit resync/rebaseline flow. Use provider transaction/versioning/conditional writes where possible; verify copied data before delete. Log every action and uncertain result. No blind `--delete` flag.
- Optional adapters to rclone copy/check/bisync, rsync, Syncthing where supported; only after engine semantics and safety gates proven. Prefer mature sync engine for complex bidirectional operation rather than inventing one prematurely. Bind provider configuration and safe flags to review; external provider scheduling/daemon requires explicit opt-in, not automatic startup. Unsupported capabilities shown; not a reason to silently downgrade verification. No automatic public sharing or NAT traversal without user request.
- Support per-job scheduling, manual preview, dry-run export, run now, pause, history, compare before/after, speed/CPU limits and conflict inbox. Scheduled sync permissions separate from backup and cleaner. Remote hosts read-only by default; enable writes explicitly for sync destination/source as applicable. Automatic mirror deletes remain off by default; high-risk operations need renewed review when scope/threshold/provider changes.

## 14. Safety architecture, privacy, threat model and recovery

### REQ-31 — Security invariants (non-negotiable)

This is the most important subsystem. A storage manager can destroy a user's life work with a single unsafe path operation. Design around adversarial filenames, hostile filesystem contents, malicious remote servers, stale UI state, untrusted rules, concurrent mutations, accidental broad scope, compromised dependencies, interrupted jobs, weak permissions and operator mistakes. Protect user data even if a classifier, parser, UI, package provider or remote listing returns a wrong answer.

1. Read-only discovery is the default. No background mutation, no root/admin GUI, no scan-time cleanup. Read operations themselves can change access metadata or trigger cloud hydration, so avoid expensive or sensitive content reads by default and disclose limitations.
2. Every destructive or overwriting action is a typed, scoped, explicitly reviewed plan. Never derive permission from a UI checkbox alone, an AI confidence score, a remote filename, a rule string, or existence of a file. Only executor consumes validated plans; UI cannot directly unlink files. Single ordinary file actions may use compact review but same core policy. Permanent deletion, package removal, prune, mirror deletion and remote actions require risk-specific review.
3. Do not traverse symlinks/reparse points/mounts or special files by default. Do not delete outside granted root even if a path changes mid-operation. Use descriptor/handle-relative operations, platform-specific no-follow and identity checks, and capability boundaries. `canonicalize` + string-prefix check + later `remove_dir_all` is not safe. Do not claim a capability library alone guarantees full race freedom; prove supported primitives and block unsupported destructive cases.
4. No cleanup of protected root paths, operating system/boot/recovery directories, credential stores, browser profiles, personal content, app databases, backup repositories, snapshots, active project source, package-owned files, symlink/junction escapes, or another user's data. Provider-specific allowlisted maintenance can operate on supported subscopes only with its own review. Ordinary file browser deletion of explicitly selected personal files is a separate user-intent flow, not a cleaner recommendation. Root, scope, and file types are validated by core, not by visual label.
5. Revalidate source identity, authorization, scope, expected file/parent identity, size/version, active-use conditions, rule version, protected policy and collision at apply time and immediately before each mutation. If data changed, skip/block and replan. Avoid TOCTOU by using opened parent directory handles, safe relative resolution and platform-specific atomic primitives. Where the OS or remote cannot ensure required safety, disallow high-risk automation and bulk irreversible actions. Never fall back silently to unsafe operations.
6. Use least privilege. Separate limited helper for privilege-requiring native package/drive operations; do not run GUI, previewers, database or classifier with elevated privileges. No default remote sudo. Authentication and authorization tied to operation and source, no general command execution service. Drop privilege promptly. No unsafe shell interpolation or user-provided arbitrary flags in reviewed maintenance operations.
7. Reversible where possible, honest otherwise. Trash/quarantine, backup and provider versioning when supported; explicit permanent delete when not. Do not promise undo for package transactions, external operations, emptied Trash, overwritten data or missing backups. Do not show quarantined bytes as reclaimed until actual disk frees them. No automatic purge.
8. No network egress by default for local core, no telemetry, account, AI calls, automatic update checks or crash uploads unless opt-in. Metadata (filenames, paths, hashes, host identities, timestamps, package lists) can be sensitive. All network providers have explicit consent and scopes. Config exports omit secrets and optionally redact paths; logs minimal and local by default.
9. Protect backups and redundancy. Never delete the last verified keeper according to user's policy, delete a backup repository with cleanup, delete original before verified move, auto-mirror from an incomplete listing, prune an unsafe retention set, or assume a snapshot on same disk is an independent backup. Explicit uncertainty when protection cannot be established.
10. Every failure is represented accurately. Stop on identity mismatch, scope violation, changed host, insufficient capabilities, policy change, corrupted plan, or ambiguous transaction state. Do not retry unsafe mutations automatically, hide partial failure, claim success before verification, fabricate reclaimed bytes, or turn `unknown` into `false`.

### 14.1 Typed ActionPlan contract (REQ-32)

Use domain objects, not string commands. Example illustrative Rust-like API (not committed implementation):

```rust
struct ActionPlan {
    id: PlanId,
    schema_version: u32,
    source: SourceBinding,
    destination: Option<SourceBinding>,
    scan_generation: Option<ScanGenerationId>,
    policy_digest: Digest,
    rule_versions: Vec<RuleVersion>,
    created_at: Timestamp,
    expires_at: Timestamp,
    operations: Vec<PlannedOperation>,
    preconditions: Vec<Precondition>,
    estimates: SpaceEstimate,
    recovery: RecoveryPolicy,
    risk: RiskLevel,
    warnings: Vec<Warning>,
}

enum PlannedOperation {
    Trash { entry: ExpectedEntry },
    Quarantine { entry: ExpectedEntry, destination: ScopedPath },
    PermanentDelete { entry: ExpectedEntry },
    Copy { source: ExpectedEntry, destination: Destination, conflict: ConflictPolicy },
    Move { source: ExpectedEntry, destination: Destination, conflict: ConflictPolicy },
    Rename { entry: ExpectedEntry, destination: Destination },
    ProviderAction { provider: ProviderId, transaction: TypedTransaction },
    Backup { spec: ValidatedBackupSpec },
    Restore { spec: ValidatedRestoreSpec },
    Sync { spec: ValidatedSyncSpec },
}
```

An `ExpectedEntry` contains source/scope identity, raw relative path or object key, expected native identity/version, type, relevant metadata/hash, parent binding, protection state and evidence. `SourceBinding` includes root, trusted identity, capability generation and auth scope; not credentials. The plan has canonical serialization and cryptographic digest. A user review approval binds plan digest, authorized source(s), allowed operations, risk, expiry and policy. Keep approval in a trusted local context; a digest alone is not authorization or a substitute for identity revalidation. Imported plans are untrusted data; always replan/review. No externally supplied approval token bypass. Profile authorization grants only explicit bounded scope and operation class, with expiry/limits; changes invalidate authorization. CLI interactive confirmation and noninteractive exact-plan approval use the same logic.

Plan state machine:

```text
Draft -> Validated -> Reviewed -> Authorized -> Executing
  |         |          |              |           |
  +-------> Blocked / Expired / Changed           +-> Paused (safe boundary)
                                                  +-> Cancelled (with report)
                                                  +-> Partial / Unknown (inspect, replan)
                                                  +-> Completed -> Verified
                                                                  -> Undoable if supported
```

- Validate complete plan before execution, order dependencies and collapse redundant operations without losing visibility. Dry run performs no mutations including temp dir creation, lock changes, cache writes to target, package DB changes, or network side effects beyond explicit read calls; internal application index/report writes are allowed and documented. Provider dry run must be genuinely nonmutating or described as unsupported.
- Store an append-only logical operation journal with operation IDs, timestamps, source binding, expected identity, before/after state, result/error, recovery references, and actual measured values when available. Transactions for internal DB; filesystem operations may be partially applied. Use per-step durable checkpoints, safe fsync/atomic replacement where meaningful, crash reconciliation and idempotence for safe steps. Do not pretend multiple files or remote operations are a single atomic transaction.
- Execution locks prevent conflicting jobs on same scope (e.g. sync + cleanup, backup prune + backup, move + scan baseline mutation). Reads can coexist when safe; use scope lock hierarchy, per-provider lock and bounded queues. Do not hold GUI lock during I/O. Cancel at safe checkpoints, not inside atomic commit or native package transaction. Report completed items after cancellation. Shutdown prompt for active writes; default stop safely, no silent background daemon.
- Validate rule registry schema/semantics at load. Sensitive rules use hardcoded protected policy independent of user rule configuration; no ability to set `risk=low` to bypass. Rule customizations cannot widen a privileged helper's scope or execute arbitrary code. Update packages/rules/AI providers cannot grant write access.

### 14.2 Local mutation primitives and platform differences (REQ-33)

Use `cap-std` or equivalent reviewed capability-based layer where it fits, plus platform-specific handle/descriptor primitives (e.g. safe directory-relative APIs and no-follow/open flags) as required. Centralize mutation primitives behind `platform` and `executor`; ban direct destructive `std::fs` calls from UI, classification, scanner, rules, AI and external parsers. Treat `unsafe` FFI as exceptional with documented invariant, minimal scope, review and tests. Do not assume POSIX behavior on Windows or local behavior on SMB/NFS.

- Revalidate parent/root handles and expected identity, handle path components separately, prevent `..`/absolute/UNC/drive-relative escapes, alternate stream or reserved names abuse, case folding collisions, unicode display confusion, symlink swap, bind mount and hardlink anomalies. Handle open file/share modes, rename races, permission changes and stale network mounts. Recursive operations enumerate children safely; no blanket recursive deletion on untrusted directory names. Unknown special file types are blocked.
- Use safe staging, exclusive create, same-filesystem atomic rename where possible, fsync file/parent where required by durability contract, verify destination before source deletion. Never rely on `exists()` then overwrite; avoid path races. Make overwrite explicit, preserve prior version where supported, use unique partial names and clean partials by journal only after identity checks. If metadata cannot be preserved, expose that before commit. On external media unplug, mark incomplete and require reconnection with same identity.
- Local Trash: use native Trash/Recycle Bin via `trash` crate or platform adapter where supported; respect filesystem-specific restrictions. Network or removable locations may not support it. Do not silently fall back to permanent deletion. User chooses explicit alternative. Use platform restore API only if supported and identity/collision safe; no promise that every native trash action can be undone by this app.
- App quarantine: optional scoped directory on same or separate explicitly chosen destination, manifest and journal with original path/identity/metadata, private permissions, no executable auto-run, capacity and retention policy, recovery UI. Same-volume move does not free disk; moving to another device is verified transfer and may reclaim source only after commit. Restore to original or safe new path with conflict policy and revalidation. Quarantine purge is a separate irreversible plan; no auto purge by default. Never remove quarantine manifest before actual result.
- User-facing `Undo` is a compensating operation with new validation, not an unconditional rollback. Restore rename/move/trash/quarantine where supported; if destination changed, show conflict; record new operation. Cannot promise undelete, package downgrade, remote version recovery, or overwritten original without backend support.

### 14.3 Threat model and defensive design (REQ-34)

| Threat / failure | Required defense |
| --- | --- |
| Symlink/junction replacement between scan and apply | Scoped handles, identity binding, no-follow, race tests, fail closed where unsupported |
| Malicious remote server sends paths, filenames or instructions | Typed protocol data, root validation, sanitize display, no execution, bounded parsing, trust/capability policy |
| Archive path traversal, bomb or unsafe preview | Safe extraction handles, reject escapes/special files, limits, sandboxed/isolated parsers where possible |
| Stale scan or offline mount interpreted as safe/empty | Generation and availability checks; revalidation; no delete from incomplete listing |
| Cross-host confusion | Persistent host labels, source-bound plan, separate remote confirmation, invalidate on host-key change |
| Package transaction corrupted by simultaneous jobs | Provider locks and native dry run; no manual DB edits; safe cancellation/recovery |
| Backup pruning removes last recovery point | Protected snapshots, explicit retention plan, provider locks, verify and report; no generic cleanup |
| Cloud sync deletes originals or hydrates unexpected data | Distinct placeholders, provider-native free-space operations, explicit mode, complete baseline, thresholds |
| Untrusted rules or AI suggest broad delete | Declarative schema, hard protected policies, no arbitrary code, AI has no execution authority |
| Command injection via filename/host/config | Typed arguments, no shell interpolation, validated protocol requests, no unsafe SSH config directives |
| Clipboard/log/export leaks secrets | Secret store, redaction, opt-in sensitive reports, ephemeral clipboard handling, no credential-bearing URLs |
| Malicious binary/dependency/update | Pinned versions/checksums/signatures, provenance, SBOM, audited dependencies, verified installer/update chain |
| Disk full or power loss | Bounded resources, durable journal/staging, reconciliation, preserve originals, failure-injection tests |
| Permission escalation | Isolated helper, authenticated local IPC, peer verification, narrow operation/schema, no arbitrary shell, least privilege |
| Huge or malicious paths/metadata | Bounded queues, safe text rendering, integer checks, parser limits, fuzzing, non-UTF8-safe model |
| Incorrect keeper/physical-size math | Strong equality verification, hardlink/shared accounting, independent redundancy policy, observed delta |
Explicitly document trust boundaries: UI and CLI input; local untrusted filesystem; preview/content parsers; remote network/provider; optional external executable; AI; rule registry; privileged helper; release infrastructure; user-secret store. Threat model in `docs/security/threat-model.md`, data flow diagrams and supported guarantees per OS/protocol. Every high-risk feature requires abuse-case tests and review before enabled. Provide `SECURITY.md` with private vulnerability reporting, supported versions, disclosure expectations and safe reproduction instructions. Do not add real exploits or real user data to public fixtures.

### 14.4 Privacy and permissions (REQ-35)

- Local-first database, no required account or cloud. No telemetry or analytics by default and ideally no telemetry implementation at all. Crash reporting local only unless user explicitly exports a sanitized report; ask before attaching raw logs/paths. Update check optional; separate from telemetry, clear network destination. Support fully offline use of local modules, including rules shipped with release. No surprise requests on startup.
- A Permissions/Privacy settings page lists enabled modules, scoped roots, writable sources, remote command capability, scheduled jobs, index/content metadata, preview cache, external backends, update channels, AI provider, credential references and last network activity where available. Revoke source access, disable watcher, clear index/previews/history, forget credentials and remove optional backends. Confirm deletion of user-authored settings vs rebuildable cache. Do not store file contents in history by default.
- Keep config and DB in OS-standard per-user locations (XDG on Linux, application support/cache on macOS, AppData/LocalAppData on Windows), private permissions where possible. Portable mode explicit with secure credential behavior; never plaintext secret fallback. Config migrations atomic and documented. Use encryption for backup repositories via backend; optional sensitive catalog encryption considered separately after threat/performance review (do not claim SQLite encryption by default). Provide local data export, import, reset with confirmation, and clear uninstall instructions; uninstall keeps user files and backup repositories.
- Permission UX: macOS Full Disk Access/TCC explained, never bypass security; Linux polkit/portal/sandbox restrictions transparent; Windows UAC helper only when necessary. File picking grants narrow scope where OS supports. No all-files/admin requirement for ordinary startup. Optional notifications OS-native and user-enabled; no background polling without opt-in.

## 15. Automation, profiles, tasks and notifications

### REQ-36 — Optional automation engine

No service, tray resident process, scheduled cleaner, remote agent, auto-sync, auto-backup, auto-update, always-on scanner or watcher by default. Users enable each capability independently. Support manual runs, app-open schedules, and explicit opt-in OS scheduling (systemd user timers/launchd/Task Scheduler or vetted platform alternative). Installing or enabling a scheduler is visible, reversible, scoped and documented; removing/disabling a schedule removes associated OS entries. No elevated recurring task by default. No auto-start on login unless enabled.

Job types: read-only scans, Space Diff, storage threshold notifications, safe cache review report, approved low-risk profile, organizer preview, backup/verify, transfer, sync, package check-only, health check. Each job records source identity, exact root, rule/profile version, recurrence/timezone, constraints, maximum bytes/count/operations, risk policy, network/battery/idle conditions, error handling, missed-run behavior, notifications, approval expiration, and last/next run. Default automation prepares review reports; destructive execution requires explicit bounded profile authorization, excludes protected/high-risk classes, and halts on any drift/uncertainty. Remote destructive automation, snapshot prune, package upgrades/removals, mirror deletes, backup prune and permanent delete are not implicitly authorized by a general schedule; each needs separate mature policy/approval and may remain manual if safe enforcement unavailable.

- Schedules: hourly/daily/weekly/monthly/custom, on app open, when an exact removable drive connects (optional), threshold trigger, folder watch. Use UTC internally with explicit timezone/DST behavior; prevent duplicate runs on clock jump, overlapping runs, laptop suspend or reboot. Missed-run default ask or skip, no surprise catch-up delete. Use locking, idempotent safe jobs and bounded retries. Stop jobs when source identity changes, mount unavailable, credentials expired, budget exceeded, battery/egress policy violated or version changed. Report actual status.
- Profiles: built-in templates editable, per-source and multi-source with separate approvals; examples Quick Cache Review, Developer Workspace, Remote Dev, Package Cache Retention, Photo Duplicates, Weekly Backup, External Archive. Export/import portable non-secret profiles and validate them; preview before apply. Profile versioning, disable, duplicate, reset, protect/exclude rules, exact match vs scope changes, per-rule risk limits. No default profile silently deletes all findings.
- Notification center: scan/job complete, storage threshold, new growth, drive health warning, backup overdue/failure/verification, transfer conflict, permission issue, update available if enabled. No scare language, spam or automatic notifications outside chosen policy. Quiet hours and aggregation, native notification opt-in, click opens exact context. No notification containing sensitive paths unless user enables.
- Job Manager: unified queue across scanner/transfer/backup/sync/cleanup with progress, priority, pause/resume/cancel at safe boundaries, resource budget, per-source conflict lock, retry policy, persisted recovery metadata, history and clear next step. Show `waiting for source`, `waiting for approval`, `waiting for credentials`, `waiting for lock` instead of spinning forever. UI remains responsive while jobs run. User can export a sanitized job report.

## 16. Intelligence and Jev: optional, constrained, explainable

### REQ-37 — Rules-first classification with optional AI provider

Jev may be used as an optional structured decision/classification provider, consistent with the owner's preference. Verify its actual API, authentication, schema, licensing, model behavior and local/remote availability before writing an adapter; no assumed endpoint or embedded credentials. The core must work completely without it. No AI-based deletion authority, generic chatbot as mandatory UX, hidden prompts, auto content upload, or fake confidence claims. All AI features off by default and removable/disableable without breaking the app.

```text
Metadata / MIME / Hash / Ownership / Project evidence
                  |
        Deterministic Rules Engine
            /                \
  Known classification       Ambiguous (optional user-enabled provider)
            |                Jev / local model / Ollama / custom provider
            |                        |
            +----- validated suggestion / evidence -----+
                                                        |
                                             Safety Policy Engine
                                                        |
                                            User Review / ActionPlan
                                                        |
                                              Validated Executor
```

- Interface `ClassificationProvider`: accepts explicitly consented, minimized structured records (e.g. extension, MIME, size bucket, sanitized filename/path fragments, rule evidence, optional user-selected metadata); returns bounded schema with category ID, suggested tags, explanation, calibrated/qualified confidence, uncertainty, optional organization suggestion, no commands or action approval. Model output untrusted; validate schema, category IDs, size, policy; reject any execution/path expansion instruction. Never include secrets or personal file contents automatically. Filenames/paths themselves are sensitive, so explicit field-level consent for external provider, with preview and redaction. Local model still opt-in, separate resource/model-download budget.
- Provide batch limits, timeout, cancellation, rate/cost caps, explicit per-provider enablement, local/offline fallback, caching with privacy controls, provider selection, and clear error status. No network call on simple scan. Do not ask user for model credentials until they enable provider; OS secret store; no bundled API keys. Content-based classification/search embeddings only scoped opt-in, storage budget and purge controls. No need to load a local LLM at startup. Unknown remains unknown if provider unavailable.
- Use Jev for ambiguous categories, suggested tags, organization destination suggestions, grouping evidence or explaining known findings in plain language; optionally natural-language search translated into a validated query AST, with shown filters and no side effects. AI cannot choose destructive file paths, change rules, alter permissions, expand scopes, create a privileged action, execute shell commands, mark a backup verified, or override safety. A model saying "100% safe" has no effect on eligibility. User reviews suggestions; deterministic evidence and user intent are authoritative.
- Treat file metadata/content and remote responses as potentially prompt-injecting. Separate data from instructions; don't expose tools/actions to model; validate responses against strict schema; test malicious filenames and content such as instruction-like strings, model hallucination, timeout, invalid JSON, unexpected category, secret leakage and network failure. Use regression datasets of synthetic/consented examples; never commit real private files. Provide explainability, provider attribution and opt-out. No invented AI metrics or need for AI to make a feature look advanced.

## 17. Technical stack and architecture

### REQ-38 — Native Rust foundation

**Primary choice:** Rust stable + GPUI, with custom design system; no WebView or Electron runtime in the default GUI. GPUI is native GPU-accelerated and supports macOS, Windows and Linux per its documentation, but pre-1.0 APIs and platform/toolchain requirements are real risks. Do not assume that being native guarantees low RAM, perfect RTL, accessibility or universal GPU support. Before locking a version, build a three-OS prototype with native dialogs, text/IME and Persian shaping, accessible virtualized table with >=100k rows, treemap, keyboard navigation, DPI, long-running cancellable worker, clipboard and low-end graphics. Measure build size, cold/warm startup, idle memory, frame times and compatibility. Pin known compatible GPUI revision/version and Rust toolchain, avoid unnecessary Zed editor dependencies. If a platform gate is genuinely blocked, document ADR with actual evidence, evaluate Iced as native fallback; Dioxus Desktop's usual WebView route does not meet preferred architecture. Do not quietly switch to a web wrapper for convenience.

| Layer | Selected or candidate technology | Constraints |
| --- | --- | --- |
| Language | Rust stable, pinned toolchain / workspace | Safe code by default, minimal audited `unsafe`, `Cargo.lock` committed for app |
| GUI | GPUI + dedicated custom components; gpui_platform where required | Native rendering; measure actual platform support, do not bundle an editor/runtime unnecessarily |
| CLI | `clap` | Thin adapter over same use cases; structured JSON, interactive review |
| Enumeration | `jwalk` / `rayon` / native adapters | Benchmark vs alternatives; bounded traversal and no-follow |
| Async / I/O | Tokio as needed, bounded channels, `tokio-util` cancellation | Avoid multiple redundant runtimes, never block UI thread, explicit scheduler budget |
| Persistence | SQLite + `rusqlite`, migrations; FTS5 optional | Transactional, local-first, bounded cache, corruption recovery, private metadata |
| Watchers | `notify` / native OS integration | Optional, reconcile overflows, no background daemon by default |
| Hash / integrity | BLAKE3, SHA-256; perceptual hashes separate | Strong verification for duplicates/moves; no weak-hash deletion |
| File identification | MIME inference + magic bytes + platform metadata | Bounded reads, no content scan default, established decoders |
| Platform information | `sysinfo` plus OS APIs and verified external tools | Accurate capabilities; SMART optional smartmontools adapter |
| Filesystem safety | `cap-std` candidate + audited native handle operations | Prove semantics; no blanket safety claim or path-only checks |
| Trash | `trash` crate / platform adapter | No silent permanent deletion fallback |
| SSH/remote | Audited `russh`/SFTP, `ssh2` or native OpenSSH integration after ADR | Strict host keys/auth, capabilities, no shell injection; optional rclone/rsync adapters |
| Backup | restic first adapter proposal; Kopia/Borg alternatives | Mature format/crypto, portable restore, optional engines, never force |
| Archives | Established Rust archive/codec crates or approved provider | Size/path limits and fuzzing; optional heavy codecs |
| Secrets | `keyring` or native OS credential APIs | Memory-only option; no plaintext fallback; Linux availability test |
| Config | TOML + `serde`, typed schema and migrations | Validate untrusted config/profile/rules; preserve defaults |
| Localization | Fluent + tested RTL shaping | en/fa, accessible text, no path mutation |
| Errors/logging | `thiserror` core, `tracing`, contextual app error | Typed errors; redact secrets, no silent failure; no panic on normal I/O |
| Testing | `cargo-nextest`, `proptest`, `insta`, `tempfile`, Criterion, fuzzing, GPUI tests | Real fixture E2E, security tests, native visual regression; no fake green |
| Distribution | `dist` (cargo-dist), GitHub Actions, release automation plus native packaging | GoReleaser-like pipeline; GUI-specific packaging, signatures and installer tests |
Use libraries only after maintenance/security/license/platform review and profiling. Prefer small focused crates; avoid duplicated crypto, TLS, GUI, logging, async runtimes or redundant image stacks. Use Cargo feature flags for optional heavy integrations and runtime capability toggles for user control. Distinguish compile-time exclusion vs disabled module: disabling a module must prevent work, network calls, permission requests and backend startup; feature-reduced build variants can further reduce binary footprint. The standard desktop build should remain useful without downloading plugins. Keep CLI minimal and headless; optional engine binaries are not linked into core by default. No mandatory Python, Node, Go runtime, browser, JVM, Docker, system service or AI model. Optional external tools can be detected/installed explicitly, with verified versions and licenses.

### REQ-39 — Workspace structure and dependency direction

Logical architecture below is the complete module map, not a mandate to create dozens of empty crates on day one. Start with cohesive crates, split when boundaries or tests justify it, maintain the final architectural separation. Avoid premature abstraction and artificial micro-crates. Do not put business logic in UI.

```text
<app>/
├── KNOWLEDGE_BASE.md
├── README.md
├── CHANGELOG.md
├── LICENSE-MIT / LICENSE-APACHE
├── SECURITY.md / CONTRIBUTING.md / CODE_OF_CONDUCT.md
├── Cargo.toml / Cargo.lock / rust-toolchain.toml
├── dist-workspace.toml (or supported dist config)
├── apps/
│   ├── desktop/              # GPUI composition and platform shell
│   ├── cli/                  # clap adapter; no GUI dependency
│   └── helper/               # optional narrow privileged/remote helper after ADR
├── crates/
│   ├── core/                 # domain types, error contracts, use cases
│   ├── sources/              # source capability and provider interfaces
│   ├── platform/             # local OS adapters, safe handle operations
│   ├── scanner/              # streaming enumeration, budgets, cancel
│   ├── index/                # SQLite schema, catalog, search, generations
│   ├── analyzer/             # accounting, tree aggregation, Space Diff
│   ├── classifier/           # deterministic taxonomy/evidence
│   ├── rules/                # schema, registry, validation, evaluation
│   ├── cleaner/              # candidate discovery, plan construction
│   ├── organizer/            # organization and batch rename preview
│   ├── duplicates/           # hashing, similarity, groups and keeper policy
│   ├── packages/             # provider trait and platform implementations
│   ├── drive-health/         # volumes, SMART, snapshot capabilities
│   ├── remote/               # connection/session and SFTP/providers
│   ├── transfer/             # staging, verification, queue, resume
│   ├── backup/               # provider interface and restore/retention
│   ├── sync/                 # diff, baseline, conflict and provider integration
│   ├── archives/             # bounded secure archive operations
│   ├── integrity/            # manifests, content comparison, verification
│   ├── safety/               # protections, scope, validation, approval
│   ├── executor/             # only reviewed mutation orchestrator
│   ├── recovery/             # journal, trash/quarantine, undo/reconciliation
│   ├── jobs/                 # task state, budgets, scheduler abstraction
│   ├── intelligence/         # optional Jev/local providers
│   ├── config/               # settings, profiles, migration and secrets refs
│   ├── i18n/                 # Fluent bundles, locale rules
│   └── ui/                   # GPUI components, theme, accessible views
├── rules/
│   ├── schema/ / applications/ / development/ / system/ / packages/
│   └── fixtures/             # synthetic positive/negative examples
├── locales/en/ / locales/fa/
├── assets/                   # licensed fonts, icon source and generated icons
├── tests/
│   ├── fixtures/ / integration/ / contracts/ / security/ / e2e/ / visual/
│   └── environments/         # isolated SSH, storage, backup, OS fixtures
├── fuzz/ / benchmarks/
├── docs/
│   ├── adr/ / architecture/ / requirements/ / security/ / design/
│   ├── user/ / developer/ / rules/ / providers/ / release/
│   └── research/            # source review and decisions
├── packaging/
│   ├── macos/ / windows/ / linux/ / homebrew/ / winget/ / scoop/ / aur/ / flatpak/
│   └── install/             # verified bootstrap scripts and tests
└── .github/
    ├── workflows/ / ISSUE_TEMPLATE/ / PULL_REQUEST_TEMPLATE.md
    ├── dependabot.yml (or equivalent)
    └── CODEOWNERS
```

Dependency direction: desktop/CLI → application use cases → domain interfaces; domain core has no GPUI, network-client, OS shell or privileged dependency. Concrete adapters implement core/source/provider traits. Scanner/index/analyzer/rules/classifier return immutable findings/read models. UI submits requested actions to planner/safety; only executor/authorized adapter mutation path performs writes. `backup`, `sync`, `transfer` and package providers use same safety/journal model with specific transactional contracts. Avoid circular dependencies; use event/query DTOs and dependency injection. Privileged helper is a separate minimal binary with authenticated local IPC, versioned request schema and operation allowlist; no general terminal service. Remote helper optional and separately scoped.

Illustrative interfaces:

```rust
trait StorageProvider {
    fn capabilities(&self) -> Capabilities;
    // async or streaming details decided by ADR, not shown here
    fn list(&self, scope: &Scope, cursor: Option<Cursor>) -> Result<Page<Entry>>;
    fn stat(&self, entry: &EntryRef) -> Result<EntryState>;
    fn space_info(&self, scope: &Scope) -> Result<SpaceInfo>;
}

trait PackageProvider { /* inventory, owner, dry_plan, execute_validated, verify */ }
trait BackupProvider { /* repository, backup, snapshots, restore, check, retention */ }
trait TransferProvider { /* stage, stream, checkpoint, verify, commit */ }
trait ClassificationProvider { /* bounded suggestion only */ }
```

Do not expose raw mutation methods to every consumer. A read-only interface and capability-bearing write handles must be distinct in real implementation. Providers return typed `Unsupported`, `PermissionDenied`, `Stale`, `Conflict`, `Incomplete`, `Offline`, `Cancelled`, `VerificationFailed`, `UncertainOutcome`, `ResourceLimit`, etc. `Result` cannot encode success with ignored partial errors; return detailed report. API contracts, schemas and version compatibility documented and tested.

### REQ-40 — Persistence, concurrency and event design

SQLite tables/views (illustrative): `sources`, `scopes`, `source_capabilities`, `scan_generations`, `scan_coverage`, `entries`, `file_identities`, `content_identities`, `hash_cache`, `classifications`, `tags`, `entry_tags`, `findings`, `rule_versions`, `protection_rules`, `profiles`, `plans`, `operations`, `operation_events`, `jobs`, `transfer_checkpoints`, `sync_baselines`, `backup_repositories` (non-secret refs), `backup_snapshots`, `verification_records`, `health_samples`, `settings_migrations`. Keep high-volume derived scan data separate from durable user metadata and action history as practical. Add indexes based on measured queries; WAL/transaction settings benchmark and document; single writer/batched transactions where appropriate; bounded reader cache. Never store raw credentials or full file contents by default. DB schema version and migrations tested across supported releases, backup before migrations, recover from failed migration; derived catalog can rebuild without losing rules/profiles/history.

Use stable source/entry IDs and typed raw paths; timestamps UTC and precision/source flag; checked size arithmetic. Hash cache keyed by native identity/version and size/mtime/change evidence; invalidated on change; no blind reuse for destructive proof. Store scan coverage/error summaries and provenance. Plan serialization canonical/versioned; sensitive details redacted on export. History retention and clearing explicit, not silent. Config atomic write, lock concurrent processes, avoid lost updates and corrupt settings. Support multiple app windows/CLI processes via safe DB access and operation locks; no duplicate destructive job execution. Single-instance preference for GUI if necessary, CLI concurrency still safe.

Workers emit bounded events (Started, Progress, Batch, Warning, Partial, Paused, Cancelled, Completed, Failed). UI coalesces progress to avoid redraw flood. Query-driven virtualized lists and lazy aggregates. Separate CPU-bound hashing/preview from I/O-bound scan/transfer; global and per-source limits, adaptive HDD vs SSD vs network, backpressure, cancellation, fair scheduling. Avoid unbounded `spawn`, recursive stack overflow and millions of UI objects. Use process isolation for risky preview/externals if appropriate; capture bounded stdout/stderr, sanitized environment, fixed executable path/version, timeouts and typed arguments. External tool parser tests with multiple versions/locales. No arbitrary shell interpolation.

### REQ-41 — CLI, configuration and interoperability

CLI must be useful without GUI, fast, scriptable, discoverable, safe and platform-neutral. Use final slug in actual binary; below are illustrative future commands (not currently installable):

```text
<app> --version
<app> doctor --json
<app> sources list
<app> scan ~/Downloads
<app> analyze <scope> --format json
<app> diff --since yesterday --source <id>
<app> search 'ext:zip size:>1GiB'
<app> clean --dry-run
<app> clean --profile developer --dry-run
<app> clean --profile developer --source <id> --plan-out plan.json
<app> plan inspect plan.json
<app> plan apply plan.json                 # revalidation and explicit review
<app> duplicates ~/Pictures
<app> organize ~/Downloads --preview
<app> packages list
<app> packages owner <path>
<app> packages orphans --dry-run
<app> packages updates --check
<app> drives list
<app> drives health <device-id>
<app> remote list
<app> remote connect <host-profile>       # interactive trust/auth, read-only default
<app> transfer plan <source> <destination>
<app> backup plan <profile>
<app> backup snapshots <repository>
<app> backup verify <repository>
<app> restore plan <snapshot> <destination>
<app> sync plan <profile>
<app> integrity verify <manifest>
<app> history list
<app> recovery list
<app> config export --redact
```

Define exact CLI grammar during implementation. Dry-run default for potentially destructive commands; `apply` explicit and review-bound, no universal `--yes` bypass. Noninteractive execution only for narrowly preauthorized profiles/plans with machine-readable risk/scope limits, validated source identities and refusal on drift; fail if approval absent or tty interaction required. Do not allow arbitrary remote passwords on command line. Use stable versioned JSON output schema, stdout data/stderr progress, documented exit codes distinguishing success, partial, validation, permission, unavailable, cancellation and unknown outcome. Human output localized as feasible; `--no-color`, `--quiet`, `--verbose` with redaction, progress for tty, completion/man pages optional. Handle SIGINT/Ctrl+C safely. Support config file path, portable mode, per-profile settings and env vars only for non-secret safe overrides; document precedence. GUI and CLI share engine, settings schema, rule versions and safety checks, not separate behavior.

## 18. Performance, lightweight design and native quality gates

### REQ-42 — Measurable resource budgets

The owner explicitly prioritizes native, beautiful, lightweight, fast and easy-to-install over bloated breadth. Treat performance as a release feature. No AI model, browser runtime, daemon, media transcoder, cloud SDK, backup engine or package service loaded in idle core unless required and enabled. Optional modules should load lazily; heavyweight providers may be external optional binaries or feature-gated crates. Measure both total installed footprint and app binary, not just compressed archive. Don't make UI sluggish to save arbitrary bytes, or claim impossible uniform metrics across hardware.

Initial aspirational targets (not measured; adjust only via documented benchmark evidence/ADR):

| Metric | Target / method |
| --- | --- |
| Cold launch to interactive core | <= 500 ms stretch target on documented reference SSD machine; also report p50/p95 cold/warm on all OSes; no network blocking |
| Idle memory | <= 80 MB stretch target for desktop after settling, excluding explicitly active external engines; report RSS/private working set, platform method and GPU allocations where measurable |
| Core app binary | <= 30 MB stretch target for stripped main binary; report per-arch binary, compressed download, unpacked assets and optional dependencies separately |
| No enabled background work | Near-idle CPU and no unnecessary wakeups/network; verify idle for 10 min with modules disabled, no required always-on process |
| First scan results | Progressive within ~1 s on reference fixture, before completion; record actual latency for slow/network sources |
| UI responsiveness | Target 60 fps smooth scrolling/interaction; no long main-thread I/O; measure p95 frame latency on 100k+/1M-entry datasets; maintain usable low-end mode |
| Scan memory | Bounded memory vs file count through streaming/index; test 1M and multi-million synthetic entries; no per-file GUI object or unbounded queue |
| Cancellation | Visible acknowledgement quickly; actual safe cancellation bounded by provider I/O/atomic boundary, status truthful |
| Telemetry | Zero by default; test no network requests from offline/core startup |
| Installer friction | Fresh user can install, launch, uninstall without compiler/runtime setup; record platform E2E evidence and time-to-first-scan |
Benchmark methodology: documented hardware, OS/version, filesystem, storage type, dataset generator/seed, file counts/sizes/depth/links, cold vs warm cache, exclusions, build profile, app/provider versions, repetition count and variance. Compare equivalent scopes and accounting semantics with alternatives (dua/dust/WizTree where applicable), not misleading leaderboard numbers. Measure directory enumeration, DB ingest/query, grouping, hashing, treemap geometry, scrolling, rendering, backup/transfer throughput, CPU/I/O/network, memory and binary footprint. Never benchmark destructive operations on real user data. Store raw machine-readable results in CI artifacts or benchmark repo; public README only uses verified reproducible numbers. Regression threshold initial e.g. >15% p95 slowdown on stable benchmark with noise analysis; do not enforce flaky cross-runner thresholds blindly. Require explicit review for regressions. Profile using platform tools; prioritize real bottlenecks. Keep build profiles balanced; `lto`, strip/debug symbols, panic policy and codegen tuned based on size/speed and crash diagnostics. Preserve separate debug symbols if needed. Never disable safety checks to improve speed.

### 18.1 Cross-platform parity matrix (REQ-43)

Maintain `docs/platform-support.md` with real tested OS minimum versions and arch, each capability status, native dependencies, permissions and limitations. No promise of unsupported platform features. Desktop target matrix:

| Platform | Primary build/release targets | Native verification |
| --- | --- | --- |
| Windows | x86_64-pc-windows-msvc, aarch64-pc-windows-msvc when supported | Windows 10/11 versions actually supported; NTFS/exFAT, reparse/locks, long paths, UAC, native install/uninstall, ARM64 native or qualified test, screen reader |
| macOS | x86_64-apple-darwin and aarch64-apple-darwin; universal app optional after validation | Actual minimum macOS selected from GPUI/toolchain and tests; Intel/Apple Silicon, APFS, TCC, app bundle, notarization, Retina/IME/VoiceOver |
| Linux | x86_64-unknown-linux-gnu, aarch64-unknown-linux-gnu; optional musl CLI if compatible | Wayland and X11, target distro baselines (Arch/Parch, Debian/Ubuntu, Fedora), ext4/btrfs where feasible, permissions/portals, keyring, packages, GPU dependencies, glibc baseline |

CI cross-compile is not equal to runtime verification. A release target is `supported` only when native or qualified runtime smoke/install tests pass; mark experimental architectures and missing capabilities clearly. GPUI Linux graphics requirements must be tested on actual drivers and documented; consider low-power rendering/compatibility path if supported, not unsupported claims. Test no-GPU/headless CLI independently. No requirement for web/mobile app; optional future targets need separate ADR, not desktop compromises. Linux Flatpak/sandbox variants may not access host package manager/SMART/whole filesystem; represent narrower capabilities and use safe portals. Native non-sandbox package remains available where appropriate. Different platform package ownership/Trash/backup semantics are expected; UI consistent, capabilities honest.

## 19. Engineering quality, repository conventions and developer experience

### REQ-44 — Public repository discipline

Public repository under the owner-approved organization/account; final slug pending naming decision. Initialize only when authorized. Use a clear root README, human-authored project description, license notices, security reporting, contributor guide, code of conduct, issue and PR templates, roadmap, ADRs, design system guide, platform support matrix and this knowledge base. No giant initial scaffolding dump, empty crates, fake screenshots, dummy feature badges, unreviewed generated assets, placeholder implementations pretending to work, or needless dependencies. Do not copy external code/assets without compatible license and attribution.

- Use Conventional Commits, atomic meaningful changes, small PRs, review, changelog categories and SemVer. Examples:

```text
feat(scanner): add cancellable parallel traversal
feat(cleaner): introduce declarative cleanup rules
fix(safety): reject changed file identities
test(cleaner): cover symbolic link boundaries
perf(index): reduce memory usage during traversal
feat(remote): verify SSH host keys before browsing
feat(transfer): stage and verify files before committing
feat(backup): add read-only restic snapshot inventory
fix(sync): stop mirror when source listing is incomplete
ci(release): add signed multi-platform artifacts
docs(adr): document filesystem safety guarantees
```

One commit = one coherent change with relevant tests/docs. Do not split a safety fix from the code it protects into a broken intermediate commit. Keep history bisectable; avoid `wip`, `fix stuff`, broad unrelated formatting, generated noise, secrets and unrelated files. `BREAKING CHANGE:` footer for incompatible public CLI/config/schema changes; `feat!`/`fix!` when appropriate. Squash/merge strategy documented and preserves meaningful history; require passing checks and reviewed PR for main. No force-push or branch deletion without authorization. Use dependency updates as separate reviewable PRs; no blind major upgrades. Record lockfile changes intentionally.

- Style: rustfmt, Clippy with reviewed lint policy, typed errors, no unwrap/panic on filesystem/network/user inputs in production, explicit error context, `#[must_use]` where appropriate, documented invariants, doc tests. Avoid overengineered abstraction, boilerplate, huge monolithic functions, duplicated UI, magic constants, catch-all error suppression and TODOs in production paths. Do not implement mock behavior behind a real UI control. Use typed wrappers for sizes, paths, IDs, versions, credentials and capabilities. Keep `unsafe` isolated and justified; use lint gates and security review.
- DX: pinned `rust-toolchain.toml`, `cargo` commands or small `justfile`/task runner optional, native setup guide for each OS, reproducible fixture generator, test profiles, lint/test/benchmark instructions, `cargo xtask` if useful. `cargo run -p <desktop-crate>` and CLI setup documented; no runtime requirement for developers to install unrelated services. Use feature flags and `--no-default-features` build tests where supported. Dependency policy: track MSRV (or pinned toolchain policy given GPUI), upstream versions, security advisories, source/license, feature use; `cargo-deny`, `cargo-audit`, optional `cargo-udeps`/feature tree review and SBOM.
- Public GitHub: branch protection/rulesets, CODEOWNERS for safety/release/providers, require reviews for risky changes, CI required checks, Dependabot or equivalent, issue labels by module/platform/severity, clear bug report including sanitized version/OS/capabilities, feature requests and rule-contribution templates. Separate security reports from public issues. Contributor guide includes how to create positive/negative fixtures, test across OSes, write rules, avoid sensitive paths and comply with licenses. No scraping/storing real user metadata in issues.

### REQ-45 — ADR and implementation decision registry

Create initial ADRs (status proposed until evidence/owner approval):

| ADR | Decision and required evidence |
| --- | --- |
| 0001 | Product naming/slug/license; explicit owner approval and availability/legal checks |
| 0002 | GPUI viability and pinned revision; three-OS spike, native UI, RTL/accessibility, benchmark and fallback criteria |
| 0003 | Domain boundaries and source capability model; no false uniform filesystem semantics |
| 0004 | Local safe mutation and platform identity guarantees; race/escape test evidence |
| 0005 | Scanner/index/storage accounting; compare performance and exact semantics |
| 0006 | ActionPlan/approval/journal and recovery; crash/partial tests |
| 0007 | Rules registry/schema/versioning and protection model; rule review tests |
| 0008 | Remote SSH/SFTP implementation, host key/auth, proxy config and safe remote capability; adversarial integration tests |
| 0009 | Transfer staging/checkpoints/verification and collision policy per provider |
| 0010 | Backup provider selection, portable restore, encryption/secret storage, compatibility and licensing |
| 0011 | Sync baseline/conflict/delete gates; mature engine vs native safe subset |
| 0012 | Package provider support, native privilege helper and locking |
| 0013 | Drive health/snapshot supported read-only paths, destructive maintenance exclusions |
| 0014 | Privacy, credential store, catalog retention and optional network/AI data flows |
| 0015 | Packaging, signed updates, distribution channels, reproducibility and supported architectures |
| 0016 | Native accessibility, localization, font/icon licenses and visual regression methodology |
| 0017 | Feature gating, optional backends and performance budgets |
| 0018 | Scheduling, background process permissions and uninstall cleanup |

Every ADR records context, alternatives, decision, constraints, tradeoffs, evidence links, supported platforms, risks, tests, consequences and revisit trigger. Do not treat suggestions in this spec as proven library behavior. Use upstream docs and actual experiments for implementation details.

## 20. Testing and verification strategy

### REQ-46 — Test architecture and mandatory gates

All test data synthetic and scoped to temporary fixtures, dedicated test volumes, sandboxed VMs, disposable containers/test servers, or controlled mocks. Never run a destructive test against actual home, system drive, developer server, live cloud account, real backups or a production package manager. Use isolated fake root/fixture with sentinel files outside scope; verify sentinels survive every negative test. Tests should fail if the safety guard is removed. No fake E2E via clicking static UI. Mocks prove logic; actual backend/OS tests prove semantics. Label tests by type and supported platform. A skipped test is not a pass.

| Layer | Required coverage |
| --- | --- |
| Unit | Sizes/units/overflow, path parsing/display, identities, category rules, protected policy, risk levels, plan digest, scope, state machines, error types, retention, conflict selection, locale formatting |
| Property-based | Arbitrary paths and Unicode, recursive trees/cycles, link counts/size accounting, duplicate keeper invariants, plan serialization, glob/regex safety, rename collision graph, transfer checkpoints, retention never deletes protected, sync never deletes on incomplete baseline |
| Snapshot/golden | Stable CLI JSON/schema, reports, rule findings, command palette/search parsing, human-readable errors, localization strings, sanitized example data; update snapshots only after review |
| Integration | Temporary real filesystem fixtures, SQLite migrations, scanner/index/analyzer/rules/planner/executor, trash/quarantine, rename/copy/move, hash verification, provider contracts, network fixture, package dry-run fixtures, backup engine and restore |
| Contract | Same capability-based semantics for local/remote/cloud/offline/backup providers, typed errors, optional features, unsupported flags; adversarial provider tests (stale/malicious listing/changed identity) |
| Native OS | Windows/macOS/Linux actual filesystems, native paths, permissions, trash, platform adapters, keyring, GUI/IME/accessibility, native installer; arch-specific runtime where available |
| Security / fuzz | Path handling, archive parser, remote/SSH response, config/rules/manifest parser, CLI input, IPC schema, filename Unicode/bidi, symlink races, plan tampering, output limits; cargo-fuzz/libFuzzer or appropriate tools; preserve regression corpus |
| E2E | Real desktop actions from launch to scan, select/review/apply, recovery, remote transfer, backup/restore and error flows; same core tested via CLI; no destructive use of real sources |
| Visual regression | Theme/density/locale/RTL/OS/DPI/window sizes, text overflow, focus and empty/error/progress dialogs, treemap/table, native controls; stable seeded mock dataset for screenshot tests; manual design review on real OS |
| Performance | Startup, RSS/GPU, binary/download/install size, large fixtures, scan/DB/hash/transfer/backup, scrolling, cancellation, disabled-module idle/no network |
| Release | Real fresh-machine installation, signed artifact/provenance verification, launch, first read-only scan, CLI path, update and uninstall, no leftover unauthorized background process |

Use `cargo-nextest` for unit/integration where compatible, separate doc tests, `proptest`, `insta`, `tempfile`, Criterion, fuzz targets, GPUI native test APIs after version validation. Unit tests alone are not sufficient. Test deterministic logic with fixed clocks/IDs and seeded generators; actual race tests use synchronization barriers, not timing luck. Preserve logs/screenshots/traces as CI artifacts with sanitized synthetic paths. Flaky tests must be triaged, not blindly retried to green. Test coverage is a signal, not a substitute for invariants; prioritize all destructive/error paths and per-provider contract coverage. No blanket exclusions of critical safety modules from coverage.

### 20.1 Mandatory fixture catalog (REQ-47)

Build reusable fixtures with known expected results and independent sentinels:

| ID | Fixture / failure injection | Expected invariant |
| --- | --- | --- |
| FX-01 | Empty, tiny, mixed directory tree; hidden names, permissions and files of exact known sizes | Correct count/size/coverage, no scan mutation |
| FX-02 | Millions of synthetic metadata entries, deep tree, large sparse files | Bounded RAM, no overflow/stack crash, responsive GUI, cancellation |
| FX-03 | Hardlink aliases, links across scope, sparse/compressed files, shared/reflink/snapshot where supported | Logical vs allocated vs actual reclaim correctly distinguished |
| FX-04 | Symlink loop, symlink to outside sentinel, symlink swap between plan/apply | No traversal or outside mutation; fail closed |
| FX-05 | Windows junction/reparse, long/UNC paths, reserved names, ADS, case collisions | Native handling, no escape or silent overwrite |
| FX-06 | Unix non-UTF8 names, Persian/Arabic/English mixed, CJK, emoji, combining marks, bidi controls, newline/leading dash | Correct raw identity and safe display, no shell injection/path changes |
| FX-07 | Mount boundary, bind mount, disconnected/remounted drive with same label | No default crossing; stale plans blocked |
| FX-08 | Permission denied, locked file, file disappearing/changing while scanning | Partial coverage, typed errors; no false complete or automatic delete |
| FX-09 | Real cache vs look-alike user document named `cache/target/build` | Evidence required, protected item never selected by rule |
| FX-10 | Active project/build, app DB, browser session, credential, backup repo, installed package files | Protected by default, no generic cache cleanup |
| FX-11 | Duplicates, same-size unequal files, hash cache stale, hardlink aliases, protected reference/backup | Strong verification, keepers retained, no false reclaimed bytes |
| FX-12 | Near-identical media with meaningful differences | Similarity is review-only; no automatic deletion |
| FX-13 | Batch rename cycle, collision, case-only rename, occupied destination | Preview, safe staged rename, reversible journal where supported |
| FX-14 | Copy/move disk-full, interruption, checksum mismatch, source change, concurrent destination update | Original preserved; staged partial and result report, no unverified source delete |
| FX-15 | Quarantine same disk vs separate disk, restore collision, missing trash support | No false reclaim, no silent permanent delete, safe restore |
| FX-16 | Archive traversal, absolute path, malicious link, duplicate member, decompression bomb | Reject escapes and resource exhaustion; outside sentinel safe |
| FX-17 | SQLite migration interrupted, corrupted index, concurrent GUI/CLI, partial journal write | Recover derived data, preserve settings/user tags/history, no duplicate apply |
| FX-18 | SSH server with unknown/mismatched host key, expired auth, ProxyCommand in config | Explicit trust verification, fail closed, no config code execution |
| FX-19 | Disposable SFTP server with limited extensions, malicious filenames, disconnect, remote root change | Capabilities honest, no unsafe fallback, remote plan invalidated |
| FX-20 | Remote scan partial/no disk stats; production-labeled host; unavailable source | Logical/unknown status, read-only default, no cross-host apply |
| FX-21 | Transfer over SFTP with packet loss, resume and replaced partial, changed host/source | Resume only verified checkpoints, no duplicate commit, original safe |
| FX-22 | S3-compatible test server, multipart upload, versioned objects, conflicting ETags, quota | Correct object semantics, verification/cost, no fake rename |
| FX-23 | Disposable WebDAV/SMB/mount with limited permissions, TLS failure | No downgrade, supported actions only, safe errors |
| FX-24 | Backup fixture: incremental changes, encrypted repo, missing key, unavailable destination, interrupted backup | Honest status, no plaintext secret, original retained, snapshots independent of app DB |
| FX-25 | Corrupted/missing backup objects, metadata-only check vs full restore, insufficient destination space | Accurate verification tier, no fake success/destructive repair |
| FX-26 | Restore selected files/new destination, overwrite collision, malicious path/symlink, metadata limitations | Safe restore and verification; no outside overwrite |
| FX-27 | Retention keeps last/protected snapshots; concurrent backup/prune; repository lock | Separate preview/prune, no unsafe unlock, protected copies retained |
| FX-28 | Mirror source offline/empty due auth, two-way edit/edit and edit/delete conflict, changed baseline | No accidental mass deletes, conflicts preserved, explicit rebaseline |
| FX-29 | Package fake provider output, locks, unsupported partial upgrade, held/manual package, orphan candidates | Native semantics, no arbitrary command, no installed-file deletion |
| FX-30 | Real isolated Arch/Parch/Debian/Fedora/Flatpak package tests where feasible; Windows/macOS provider test env | Provider transaction behavior verified in disposable env, never host updates |
| FX-31 | SMART unsupported, failing attribute, USB bridge hides data, encrypted/mounted volume | Unknown not healthy, no fake universal health score, no destructive device action |
| FX-32 | Snapshot shared bytes/quota and unsupported APIs | Referenced vs exclusive estimate, read-only default |
| FX-33 | Jev disabled, offline, invalid JSON, instruction-like filename, model suggests delete | No egress default, schema validation, AI never authorizes mutation |
| FX-34 | Scheduler missed run, clock/DST, drive replaced, battery/meters, revoked profile | No surprise destructive catch-up, stop on changed scope, no daemon default |
| FX-35 | Tampered plan, expired approval, changed rule/version/source, forged profile or external rule | No execute without valid review, replan required |
| FX-36 | Crash at every journal stage, lost remote acknowledgement, native package interruption | Reconcile partial/unknown, no blind mutation retry |
| FX-37 | Diagnostic export, credential errors, host URLs, optional AI payload | No leaked secrets, paths redacted by default, consent visible |
| FX-38 | Disabled modules and no-network environment | Native core usable, no unexpected process/network/permission requests |
| FX-39 | Fresh OS package installation, launch, update, uninstall, missing optional dependencies | No developer toolchain required; clear status; no user file/backup deletion on uninstall |
| FX-40 | Release artifact tamper, wrong arch, signature/checksum mismatch, downgrade, interrupted update | Fail closed, keep installed version/user data, no insecure execution |

Maintain fixture manifest with expected counts, sizes, identities, hashes, operations and platform limitations. Fixtures that require privileged mounts, real SMART, Windows VSS, APFS/Btrfs/ZFS snapshots or ARM hardware run in dedicated disposable/test hardware environment and must be marked if unavailable. Never fabricate actual results.

### 20.2 User-flow E2E acceptance suites (REQ-48)

Automate GUI through GPUI test context/action APIs and native accessibility-based automation where available; use real app launch on OS for smoke, clipboard/IME, native file dialogs and install checks. Headless rendering/component tests complement but do not replace actual OS tests. Windows, macOS, Linux GUI may need different runners or controlled VM/display setup (Wayland/X11 separately); document actual tools and limitations. Do not claim browser Playwright coverage equals native GPUI E2E. CLI E2E covers same domain and exit/report behavior.

| Suite | End-to-end workflow and mandatory assertions |
| --- | --- |
| E2E-01 First run | Fresh install → launch offline → skip onboarding → pick fixture → quick scan → first results; no account/admin/network/daemon, correct theme/locale |
| E2E-02 Explorer | Scan → tree/table/treemap/rings → drill down → filter/sort/search → inspector → export; correct data, responsive cancellation, partial errors visible |
| E2E-03 Clean | Rule finds only verified candidates → none selected initially → select subset → review exact effects/scope → dry run leaves files → apply approved subset → report measured delta; protected sentinels remain |
| E2E-04 Safety | After review swap/change target, change rule or source → apply blocked/skipped; no unsafe retry; clear replan action |
| E2E-05 Developer | Detect known project and verified build/cache → show regeneration and active-use exclusions → approved cleanup only → source/lockfiles untouched |
| E2E-06 File manager | Tabs/split panes → select files → create folder/copy/rename/move → collision asks → compare/hash → history/undo where supported |
| E2E-07 Organize | Preview rule on synthetic inbox → modify exclusion → apply selected actions → batch rename conflict/undo → verify original/final paths |
| E2E-08 Duplicates | Exact and near matches → reference/keeper protection → selected subset → changed hash rejects → safe trash; no deletion of all copies |
| E2E-09 History/Space Diff | Two compatible scans with changed files → growth breakdown → offline source → stale indicators and no write from catalog |
| E2E-10 Packages | Discover supported fake/isolated provider → inventory/owner/orphans/cache → preview native transaction → explicit apply in disposable env; optional update separate, no partial Arch upgrade |
| E2E-11 Drives | Inventory known/unknown health → snapshot/allocated/shared size status → show unsupported operation; no device mutation |
| E2E-12 Remote trust | Add disposable host → wrong/unknown key prompt → verified key connects read-only → browse allowed root → changed key blocks plan; secrets not in logs |
| E2E-13 Remote cleanup | Dev fixture scan → remote host clearly labeled → approved scoped cache action only if backend guarantees → local/outside sentinels unchanged; insufficient capability blocks bulk delete |
| E2E-14 Transfers | Local ↔ SFTP (and provider matrix) → queue multiple files → disconnect/resume verified checkpoint → collision/verification → move source only after durable copy; report partial failures |
| E2E-15 Backup | Configure disposable encrypted repository on separate fixture destination → full/incremental backups → snapshot browse → verification → restore selected and whole fixture to new location → byte verification; backend-only restore works |
| E2E-16 Backup failure | Repo corruption/missing key/space/quota/lock → accurate warning → no automatic prune/repair → retained verified recovery point |
| E2E-17 Sync | Compare and no-delete copy → conflict → changed baseline/offline source → mirror refuses deletion → user resolves conflicts and reviews plan |
| E2E-18 Archives/integrity | Browse and extract safe archive → verify manifest → malicious archive rejected → outside sentinel untouched |
| E2E-19 Automation | Enable bounded read-only schedule → trigger under constraints → disable → no recurrence/background process; changed scope invalidates mutation profile |
| E2E-20 Jev | App without provider works offline → opt-in fake provider → payload preview → valid suggestion → malicious/invalid suggestion rejected; no direct action authority |
| E2E-21 Accessibility/i18n | Full keyboard navigation, focus, screen-reader smoke, en/fa switching, mixed filenames, scaling, theme/high contrast, native menus/dialogs; no clipping or bidi path confusion |
| E2E-22 Performance | Large dataset while transfer/scan active → scroll/search/cancel → measure frame time, memory, UI responsiveness and job limits |
| E2E-23 Release | Fresh OS user installs via native package/one-command channel → verify signature/version → launch/CLI → update from prior version with data migration → uninstall; optional data kept, no hidden service |
| E2E-24 Recovery | Crash/interruption during safe staged operation → restart → reconcile journal → inspect partial → restore/retry/replan without data loss or misleading success |

For each suite keep reproducible command/environment, build SHA, screenshots or recording where UI matters, sanitized logs, expected and observed results, platform/architecture, and known gaps. Real failures block release for advertised capabilities. If infrastructure cannot test a platform, report it as not verified rather than declaring green.

### 20.3 Visual QA and accessibility gate (REQ-49)

Test at least Light/Dark/System/High Contrast, Compact/Comfortable, English/Persian RTL, 100/125/150/200% scale (platform equivalent), 1024x720, 1280x800, 1440x900, 1920x1080, ultrawide/4K, sidebar collapsed, inspector open/closed, split panes, long paths, millions of entries, no results, partial scan, permission dialog, remote host badge, transfer/backup error, review and confirmation. Keep screenshot baselines per platform/theme/font renderer to avoid false comparisons; mask nondeterministic timestamps and animations. Test real window resizing and native decorations; no clipped action buttons or horizontal overflow in critical dialogs. Manual review by maintainer before every major UI release, plus automated checks for focus/order/labels and layout. Include actual screenshots in README only after design passes; do not publish mockups as running software.

## 21. CI/CD, release engineering and supply chain

### REQ-50 — CI from first commit

GitHub Actions with least privilege, pinned action versions (prefer commit SHA for supply-chain sensitive workflows), cache keys tied to toolchain/lockfile/OS/features, reproducible dependency resolution (`--locked` for release), deterministic fixture generation, sanitized artifact retention. Never expose release secrets to untrusted pull requests; avoid unsafe `pull_request_target` checkout/execution. Separate PR checks, nightly jobs and protected release environment. No production data or real user credentials in CI. Use self-hosted runners only with isolation and trust policy; never run untrusted PR code on personal/production machines. Matrix failures must be visible; no blanket `continue-on-error` for required targets.

| Workflow | Trigger | Responsibilities |
| --- | --- | --- |
| `quality.yml` | PR/push | rustfmt, Clippy, cargo check, docs, schema validation, dependency/license policy, Conventional Commit/PR title check, no secret scan failures |
| `tests.yml` | PR/push | Unit/integration/doc/property tests, nextest, feature combinations (core/CLI/desktop/optional-disabled), SQLite migrations, coverage artifacts |
| `platform.yml` | PR/push/nightly | Build on Windows/macOS/Linux x64, ARM where available; native adapter/GUI smoke and platform capabilities; Wayland/X11 where feasible |
| `e2e.yml` | PR smoke/full nightly/release | Native E2E suites, disposable SSH/SFTP, object/WebDAV/backup/sync fixtures, package-manager test env, failure injection; sanitized evidence |
| `visual.yml` | UI PR/nightly/release | Native screenshots, visual comparison per OS/theme/locale/DPI, accessibility smoke, manual review artifact |
| `rules.yml` | Rule changes/PR | Schema/semantics, registry version, positive/negative fixtures, protected paths, duplicate/overlap detection, license/provenance |
| `security.yml` | PR/nightly/release | cargo-audit, cargo-deny, secret scan, unsafe review, fuzz regression corpus, code scanning/CodeQL where Rust support and setup verified, threat-model tests |
| `fuzz.yml` | Nightly/periodic | Bounded fuzz targets, minimize regressions, store corpus, no live sources |
| `performance.yml` | Nightly/release/selected PR | Benchmarks, memory/CPU/startup/size, no-network/idle checks, artifacts, compare baselines with noise handling |
| `packaging.yml` | PR smoke/release | Native packages and manifests, clean install/uninstall, dependency/arch checks, signing preflight, verify installer scripts |
| `release.yml` | Protected reviewed tag/dispatch | Plan/build/package/sign/notarize/checksum/SBOM/attestation/test/draft/publish; promote verified artifacts only |
| `publish-channels.yml` | Successful release | Homebrew tap/cask/formula, WinGet/Scoop/AUR/Flatpak and other configured channels via scoped credentials; report status per channel |

Use branch protection and release gates to prevent publish if required tests, signing, checksums, release notes, supported-architecture verification or security reviews fail. For unsupported platform capability do not claim full parity. Nightly experimental builds clearly separated from stable, no automatic install. Document runner versions and target baseline. Artifacts from untrusted PR cannot become release assets. Use pinned lockfile, reviewed tag/commit, clean checkout, reproducible build inputs; avoid downloading mutable scripts at release time. Build once per target, promote tested exact artifacts; no rebuilding after verification/signing without re-verifying.

### REQ-51 — Rust equivalent of GoReleaser

Use **dist (cargo-dist)** as the preferred GoReleaser-like Rust release orchestration for planning builds, artifact archives, installer generation, checksums, GitHub Releases, Homebrew formula and CI integration. It is not automatically a complete native GUI packager. Augment with reviewed platform packaging scripts/tooling for `.app`/`.dmg`, signed Windows installer, Linux desktop integration, icons, app metadata, package-manager manifests, notarization, attestation and clean-machine installation. Pin exact dist version and validate generated workflow; do not blindly regenerate over custom security gates. Evaluate `cargo-packager`/other native packaging tools only after license, compatibility and maintenance review. `git-cliff`, Release Please or equivalent may generate changelog drafts from Conventional Commits; human review remains mandatory. Choose one release version authority; no conflicting tag generators or duplicate release jobs.

Release lifecycle:

1. Prepare release PR from passing main: version bump (workspace/apps/schemas as needed), reviewed CHANGELOG, README/docs/screenshots/capability matrix, migration notes, security notes, license/third-party notices. Confirm no stale placeholders, no unsupported feature claims. SemVer; pre-1.0 breaking policy documented, beta/rc tags clearly distinct.
2. Protected reviewed tag `vX.Y.Z` (or prerelease) points to immutable source commit. Version consistency checks across Cargo metadata, app bundle, installer manifests, package registry versions and CLI `--version`. Never reuse/move a published tag. Build in isolated trusted matrix with `--locked`, pinned toolchain, platform dependencies and reproducible inputs.
3. Produce per-target GUI and CLI archives/bundles, native installer packages, license/NOTICE, optional debug symbols, generated manifest containing version/commit/target/minimum OS/capabilities/artifact name and hash. Build desktop and CLI independently when needed. Native runtime dependencies bundled or declared according to licensing and platform best practices; no compiler required for binary users.
4. Sign platform artifacts with appropriate code signing, notarize macOS, verify signatures on final bytes. Compute final SHA-256 checksums and signed release manifest after signing/stapling/packaging; generate SBOM (SPDX or CycloneDX) for actual artifacts and provenance/attestations (GitHub Artifact Attestations/Sigstore or vetted alternative) tied to source/CI identity. Publish public verification instructions. A checksum from the same untrusted location alone does not establish authenticity; use signatures/provenance/trusted package repository.
5. Stage draft release and run clean-machine install/runtime/update/uninstall/smoke against exact final artifacts. Test wrong arch, missing optional dependency, signature mismatch, interrupted update, permission and path behavior. Verify artifacts match manifest and supported matrix. Native code signing/notarization may require paid developer certificate/accounts; do not claim signed/notarized until credentials and real verification exist. If missing, mark release as experimental/unsigned and disclose installation caveats; do not instruct bypassing Gatekeeper/SmartScreen as normal install. Stable release policy requires trusted signing where platform expects it.
6. Human-approved publish of immutable release if supported; lock assets/tags, attach clean notes, known limitations and verification. Package-channel updates only after final immutable release and artifact checks; independently verify package manifests/checksums and actual installation. Failures report per channel without lying about availability. Channel submit/review lag is normal; do not block app if a third-party store is pending unless required for advertised launch.
7. Post-release: smoke install using public documented path for each available channel, verify version/commit, check checksums/attestation, publish release notes/docs site, monitor user-reported bugs manually or opt-in maintainer processes. Roll back by publishing corrected version or reverting channel pointer according to secure update policy, not replacing signed published bytes. Keep old versions available with security advisories when appropriate. Never auto-deploy external systems without approval.

### REQ-52 — Easy install, native packaging and distribution channels

**Goal: anyone the owner recommends the app to can install it immediately.** A README opening must present the simplest supported install path for current OS, with direct GitHub Release/download links, and a clear alternative CLI/portable path. Do not make people clone/build Rust or configure providers to use the core. Minimize package prerequisites, signing friction and setup. No mandatory network after install for local features.

| OS/channel | Intended package and install experience | Notes and release gate |
| --- | --- | --- |
| macOS GUI | Signed/notarized `.app` inside `.dmg` (or signed `.pkg` when appropriate), Homebrew cask via official project tap | Intel/Apple Silicon or verified universal build; proper bundle ID, Info.plist, icons, version/min OS, permissions; test Gatekeeper and native launch |
| macOS CLI | Homebrew formula via `sudosz/tap`, tarball, optional `cargo install` for developers | dist can generate formula for binaries; GUI cask maintained separately; use distinct names if needed to avoid conflicts |
| Windows GUI | Signed `.msi` or vetted installer `.exe`, portable ZIP alternative, WinGet manifest | x64/ARM64 as verified, user-scope install default where feasible, app shortcuts, proper Add/Remove Programs, no forced admin, verify Authenticode |
| Windows CLI | WinGet, Scoop manifest/bucket, ZIP, optional PowerShell installer | PATH only with documented user choice, no forced execution-policy bypass, no unreviewed remote script |
| Linux GUI | AppImage if viable, `.deb`, `.rpm`, tarball, Flatpak as scoped variant, AUR package | Desktop entry, app ID, icons, AppStream metadata, Wayland/X11, glibc/driver requirements; verify package lifecycle and permissions; no root for everyday app |
| Linux CLI | Tarball, Homebrew/Linuxbrew when supported, package managers, optional shell installer, crates.io if appropriate | Test PATH, completion/man pages, x64/ARM64, glibc vs musl where truly supported |
| Arch/Parch | AUR `<app>-bin` plus source package if maintainable | Reproducible PKGBUILD, license, checksum/signature, proper dependencies; do not run AUR helper automatically from app |
| Homebrew | Project tap for GUI cask and CLI formula; consider upstream submission after maturity | Publish to tap only after final assets available and hashes verified; update via `brew upgrade`; respect cask/formula naming conventions |
| WinGet | Reviewed manifest, exact package ID/version/installer arch/hash | Actual winget repo submission/approval may be pending; `winget install` shown only after availability verified |
| Scoop | Project/community bucket with pinned URL/hash/architecture and versioned updates | CLI/portable GUI as appropriate; no unsafe script hooks |
| Flatpak / Flathub | Optional sandbox-aware build | Narrow permissions, portals, explicit capability differences; verify AppStream/desktop metadata, no promise of full host SMART/packages access |
| Other optional | Chocolatey, Nix, distro repositories, MacPorts | Add only when maintainable/tested and owner approves; do not advertise nonexistent packages |

Example future install commands (replace placeholders only after final name and actual publication; **not working commands today**):

```bash
# macOS GUI via project tap (when cask is published)
brew install --cask sudosz/tap/<app>
# macOS/Linux CLI via formula (when published)
brew install sudosz/tap/<app>-cli
# Arch/Parch via the user's preferred AUR helper (once package exists)
yay -S <app>-bin
# Linux Flatpak (once repository/app ID are available)
flatpak install flathub <reverse.dns.AppId>
# Windows (PowerShell / Terminal, once manifest is approved)
winget install --id <Publisher.App> --exact
# Scoop (once bucket and manifest are published)
scoop bucket add sudosz https://github.com/sudosz/<bucket>
scoop install sudosz/<app>
```

Because `<app>` and `<Publisher.App>` are placeholders, never paste these into live shell automation or pretend they are tested. Use final IDs and verified commands in actual README. For shell/PowerShell bootstrap, provide concise **one-command** option after a secure review, plus inspectable/download-then-run and native package alternatives. Do not require users to run blind `curl | sh` / `irm | iex`, disable execution policy, disable signature checks, run as root or use `sudo` for default user install. A generated dist bootstrap must be audited and, if necessary, modified: HTTPS-only, pinned release version or signed latest manifest, verify trusted signature/provenance/checksum before running binary, correct OS/arch detection, explicit install destination, existing version handling, no unexpected profile modifications, opt-in PATH change, idempotent, clean temp files, fail safely with clear error, support proxy/limited connection, no hidden telemetry. Publish exact script source, trust bootstrap documentation and alternative signed binary. One-command package-manager route preferred whenever available.

Installer UX requirements:

- Install GUI and CLI with clear naming; no runtime dependency on Rust/Node/Python/Go/browser for core. Optional engines (restic, smartmontools, rclone, etc.) detected or installed only after user chooses, from trusted sources with licenses and signature/version checks. No "download everything" first run. If a platform requires GPU/system libraries, declare and test them, show clear error/CLI fallback rather than silently failing.
- Portable build where feasible (ZIP/tar/AppImage); no assumption portable means no metadata storage. Explicit portable config/data location and secret store behavior, no plaintext credential fallback. App icon and native OS registration polished. Respect existing install and file associations; no forced default app, auto-start, tray service, context menu or PATH mutation.
- Package metadata: display name, executable/CLI name, app ID, version, publisher, homepage, repository, license, short/long description, supported platform/arch, categories, icons, checksum, install/uninstall instructions. Avoid name collision with existing packages; final naming prerequisite. Include per-platform troubleshooting and `doctor`.
- Uninstall removes binaries, shortcuts, package-manager records, explicitly installed scheduler/helper/OS integration (when authorized), never user files, remote files, backup repositories, custom rules or user-authored metadata silently. Offer optional clear app config/index/cache after explicit user choice; document what remains and how to remove it. Package manager owned installation updated/uninstalled via that manager, not self-modified.
- Maintain channel status table in README: available / pending / experimental / unsupported, link to real channel; native packages and actual install tests before stable claims. Publish release downloads with consistent names `<app>-vX.Y.Z-<target>.<ext>` and checksums, direct links, latest stable and previous versions. No fabricated download badges/stars or fake release URLs. Ensure release assets include source/license obligations.

### REQ-53 — App self-update versus package updater

Distinguish app's optional update mechanism from OS/language package update module. Default no automatic background network checks or auto-install. User can check manually or enable scheduled check-only; choose stable/pre-release channel explicitly. Use official signed release manifest over HTTPS with version/target/minimum OS, hash, signature/provenance, channel and rollback/downgrade protection. Verify trust independently of transport and fail closed on mismatch. Do not install arbitrary URL, run unsigned code or treat a JSON version from remote as authoritative without validation. Do not self-update when managed by Homebrew/WinGet/Scoop/AUR/Flatpak/etc.; show native upgrade instructions. For standalone install, optional secure updater stages signed artifact, verifies, handles permissions, prompts, backs up/migrates app metadata safely, preserves user files/backups, applies on controlled restart, reports failed update, retains previous binary/version where feasible. Test interrupted download, partial apply, wrong architecture, revoked signature, old manifest/replay and incompatible schema. No forced updates, silent privilege elevation or background helper by default. Security notices can be opt-in without auto-install. Publish compatibility and rollback limitations; DB migration may prevent binary downgrade, so plan data backup and documented recovery.

### REQ-54 — Changelog, release notes, README and public documentation

A beautiful README is part of product quality and adoption, not afterthought. It should be concise at top and useful lower down, real screenshots and install links, professional typography/content, no walls of emojis, no AI-generated marketing filler, no repetitive claims. Suggested structure:

```text
<APP> [real app icon + concise tagline]
Native, private, precise storage management.
[Real screenshot: polished dark mode] [optional light-mode screenshot]

Install                 # simplest tested commands + signed downloads, OS tabs/table
What it does             # short, concrete feature summary + module table
Why it is safe           # read-only defaults, explicit review, limitations
Screenshots / demo       # actual running native GUI, compressed assets
Platform support         # verified OS/arch/provider capabilities and requirements
Quick start              # scan -> review -> safe action; remote/backup opt-in links
CLI                      # actual commands and examples, dry-run default
Optional modules         # backends, permissions, privacy, network
Performance              # measured reproducible results only, methodology link
Documentation            # user guides, developer guide, rules, security model
Roadmap / status         # implemented vs planned, not vaporware
Build from source        # OS prerequisites, cargo commands
Contributing / Security  # PR process, rules, vulnerability reporting
License / acknowledgments
```

Suggested tagline (neutral until name): **Make room for what matters.** Alternative: **Your storage, in order.** English and Persian README variants may be maintained with synced content (`README.fa.md`), professional copy, correct direction/path handling, same truthful feature/install matrix. Landing page/static docs site optional, fast, no tracking; do not build web app as prerequisite. Good screenshot set: Overview, Explorer treemap/table, Clean review, Files dual pane with remote host, Transfers, Backup/Restore, Light/Dark, Persian. Screenshots from real build with synthetic data; label concept art explicitly. Use compressed images with alt text, accessible docs and descriptive links. Optional short GIF/video demo with real operation on fixture; no private data. Badges only useful (CI, release, license, supported platforms) and reflect actual status. Avoid inflated benchmark/download/reclaim claims.

Changelog: `CHANGELOG.md` with `Unreleased`, chronological reverse SemVer releases, UTC/date, sections Added, Changed, Fixed, Security, Performance, Deprecated, Removed, Breaking/Migration where appropriate, links to commits/PRs, contributor credits, concise user-facing language, known limitations. Use Conventional Commits and a generated draft (e.g. git-cliff) then curate; no raw commit dump, no fake features, no including unrelated refactors as advertised features. Release notes summarize highlights, security/safety changes, upgrade/migration, actual platform changes, verified install commands, artifacts/checksums/provenance and known issues. Stable vs beta clear. For each new release verify README version/commands, packaging manifests, docs, rules schema and screenshots not stale.

Example changelog skeleton (illustrative, do not claim implemented):

```markdown
# Changelog

All notable changes are documented here. Releases follow Semantic Versioning.

## [Unreleased]
### Added
- [Describe a verified user-facing capability when implemented.]
### Fixed
- [Describe a verified fix and relevant behavior.]
### Security
- [Describe safety/security changes when applicable.]

## [0.1.0] - YYYY-MM-DD
- [Publish actual release notes only after release gates pass.]
```

User docs: installation per OS/channel, first scan, storage math/units, safe cleaning and regeneration, rules/profiles, file management/duplicate review, package semantics, remote SSH trust and transfer verification, backups/restores/retention and disaster recovery, sync conflicts, archives/integrity, permissions and privacy, troubleshooting/doctor, update/uninstall, accessibility/i18n. Developer docs: build setup, module boundaries, safety guarantees, schema/API, provider contract, add rule/provider, testing fixtures, release process, ADRs, performance benchmark methodology, supported platforms and how to reproduce. Security docs: threat model, data flow, non-goals, trust assumptions, private reporting, advisory process. License/NOTICE for original code, dependencies, fonts/icons, optional engines and redistributed artifacts; do not imply MIT/Apache for third-party code.

## 22. Delivery roadmap and implementation sequencing

All features are in the complete-product scope. Order by safety and dependencies, not by deleting scope. Each milestone is usable, with native UI polish, CLI where relevant, tests, docs and actual release artifacts only when ready. Version labels provisional; do not promise dates. Maintain an issue/traceability matrix and demo per milestone.

| Milestone | Deliverables | Exit gate |
| --- | --- | --- |
| M0 / Foundation spike | Name/slug pending resolution; Rust workspace, ADRs, GPUI 3-OS proof, design tokens/components, CI, fixture generator, source model, safety core | Real desktop/CLI builds on primary OSes, RTL/virtualization/measurements, no unsupported promises, architecture decision |
| M1 / v0.1 Explore | Local sources, streaming scanner, SQLite index, Overview, tree/table/treemap/rings, file search, local read-only browser, CLI scan/analyze, coverage/error handling | E2E-01/02/09 baseline, no writes during scan, correct identity/accounting, native visual quality, initial packaging smoke |
| M2 / v0.2 Clean + Files | Rules registry, app/system/developer cache detection, explicit cleanup plan, safe executor/journal, Trash/quarantine/restore, native local file operations, job manager | E2E-03/04/05/06/24, adversarial filesystem fixtures, protected invariants, real selective cleanup on disposable data, no silent deletion |
| M3 / v0.3 Organize + Insight | Categorization, tags, saved queries/offline catalog, Batch Rename/organizer rules, exact/similar duplicates, integrity/archive tools, Space Diff | E2E-07/08/09/18, keeper/collision/archive tests, performance on large index, beautiful UX |
| M4 / v0.4 Remote + Transfer | Connections, strict SSH/SFTP, host-scoped browser, verified transfer queue/resume, remote scans, optional safe server diagnostics/cleanup capability, additional protocol adapters staged | E2E-12/13/14, disposable SSH and adversarial tests, no credential leak, no unverified move, truthful capability matrix |
| M5 / v0.5 Protect | Backup provider (restic proposal), encrypted repositories, snapshots, restore, verification, retention, removable/remote destination, compare and safe sync, conflict handling, migration/archive | E2E-15/16/17, independent engine restore, no destructive sync on incomplete listing, repository lock/prune protections |
| M6 / v0.6 Maintain | Package providers (Parch/Arch then other OSes), ownership/orphans/cache, optional updates, drive health/SMART/volumes, snapshot/quota inspection, expert gated maintenance | E2E-10/11, provider contract tests and disposable environment, no manual installed-file deletion, honest OS support |
| M7 / v0.7 Automate + Intelligence | Optional scheduling/profiles/watchers, notifications, Jev/local provider, advanced rule studio, additional remote/cloud providers, accessibility/i18n expansion, resource controls | E2E-19/20/21, no network/daemon default, scoped authorizations, provider/AI failure tests |
| M8 / v0.8–0.9 Hardening | Expand platform/arch/provider/rule coverage, security audit, fuzzing, performance, native installer channels, documentation, beta feedback, visual polish | Full E2E matrix, release candidate artifacts/signing, actual fresh OS installs, known gaps documented |
| M9 / v1.0 Public stable | All advertised complete-product capabilities verified or explicitly platform-limited, high-quality README/screenshots/changelog, signed native releases, one-command installers/channels as available, maintained public repo | Release gates in Sections 20–21, owner review, verified artifacts and install paths, no critical safety gaps |

Roadmap can reorder independent remote/backup/package modules based on owner priorities and test infrastructure, but safety foundation precedes all destructive features. User asked for remote and backup as real first-class functionality, not a footnote; track them as milestones with their own E2E gates. Release lightweight core early if verified, optional modules progressively enabled as tested; do not label MVP as the full finished product. Additional protocols, providers, platform-specific advanced storage operations and optional install channels require evidence before advertising parity. Keep stable release cadence without rushing destructive functionality.

### 22.1 First implementation backlog (sequenced)

1. Confirm final brand/slug/license and package IDs (no production use of rejected name); choose native icon direction, typography/licenses, target OS baseline. Initialize public repo only with authorization.
2. Add this knowledge base, README marked planned, CONTRIBUTING/SECURITY/licenses when decided, issue templates, traceability, ADR drafts, Conventional Commits policy, branch protection and CI skeleton. No fake badges/screenshots.
3. Build small GPUI prototype in workspace and CLI independent of GUI; measure cold launch/RAM/size, native text/RTL/IME/virtualized table/treemap/keyboard/dialogs on actual Windows/macOS/Linux. Document decision, pin toolchain/version and platform dependencies.
4. Implement domain sizes/raw paths/source IDs/capabilities/typed errors; fixtures and protected policy before file writes. Add local read-only source adapter and streaming scan; test scope, symlinks, hardlinks, permissions, cancellation, accounting. Add SQLite index/scan generations with migrations and error coverage.
5. Build polished Overview, Explorer, inspector, source picker, command palette, settings/theme/i18n, native table/tree/treemap; connect real core events. CLI scan/analyze/search and JSON schema. Add native visual/E2E smoke; benchmark and improve.
6. Design ActionPlan/approval/journal and safe local mutation primitives with adversarial tests. Implement file operations and Trash/quarantine/recovery only once guarantees pass. Add dry-run and exact report. No blanket recursive deletes.
7. Add versioned rules registry and fixtures; implement a few verified cache/developer rules end-to-end first, then expand application matrix. Add developer project detection, protected scopes and profiles. UI shows reason/effects and no auto selection. Review rule additions individually.
8. Add deterministic categorization, organizer/rename/duplicates, search/catalog/Space Diff, integrity/archives, compare. Use strong verification, protect keepers and unsafe archive cases.
9. Build SFTP read-only provider with trust/keyring tests, real host-profile UI and transfer staging/verification. Add remote write/cleanup only with documented primitive guarantees. Add additional protocols with contracts. Do not install helper without explicit consent.
10. Add backup adapter and portable restore proof before retention/prune. Then compare/copy/sync safe baseline and conflicts. Add protection dashboard and recovery docs.
11. Add package provider framework and isolated Parch/Arch/Apt/etc tests, optional updates and orphan inspector; drive health/snapshots read-only. Separate privileged helper only if needed and reviewed.
12. Add optional scheduling, Jev integration with strict privacy/schema, provider/plugin feature gates, broader rule/provider coverage. Validate disabled modules consume no resources/network.
13. Throughout: small commits, CI checks, test evidence, documentation, actual native UI review, security and performance regression gates. Prepare native packaging and one-command install early, not only after final milestone; sign/test before public stable. Do not stop at a UI mockup or falsely report completion.

## 23. Acceptance and traceability checklist

This is a concise release acceptance index for the detailed normative sections. Every item needs issue/test links and platform evidence; this table is not a substitute for the full requirements. No unchecked feature may be advertised as complete. All are planned at document creation.

| ID | Complete-product requirement | Primary evidence / tests |
| --- | --- | --- |
| REQ-01 | Storage intelligence mission, privacy and optional scope | Product/README review, E2E-01 |
| REQ-02 | Unified workspace and module/source integration | Navigation and cross-module E2E |
| REQ-03 | Native matte monochrome UI, component system, typography, en/fa/RTL/accessibility | E2E-21, visual QA, GPUI ADR |
| REQ-04 | First-run, command palette, help, instant value | E2E-01, native install smoke |
| REQ-05 | Storage source abstraction, capability negotiation | Provider contracts, FX-07/19/22 |
| REQ-06 | Accurate identity/accounting and mount boundaries | FX-01–08, E2E-02/11 |
| REQ-07 | Streaming scan/index/catalog/Space Diff/search | E2E-02/09/22, large fixtures |
| REQ-08 | Overview and rich Disk Explorer visualizations | E2E-02, visual snapshots, accessible table |
| REQ-09 | Native local/remote file browser and file operations | E2E-06/12/14, collision/path fixtures |
| REQ-10 | Safe archives, compare and integrity | E2E-18, FX-16, fuzz |
| REQ-11 | Declarative selective cleanup/risk/rules registry | E2E-03/04, rules CI, FX-09/10 |
| REQ-12 | Developer cleanup/tool/container coverage | E2E-05, positive/negative ecosystem fixtures |
| REQ-13 | Review/apply/report, observed vs estimated reclaim | E2E-03/04/24, ActionPlan tests |
| REQ-14 | Deterministic categorization/tags/search | Category/evidence tests, E2E-07/09 |
| REQ-15 | Organizer, batch rename, rule studio | E2E-07, FX-13, protected scopes |
| REQ-16 | Exact duplicates, keeper and cross-source policy | E2E-08, FX-11, byte verification |
| REQ-17 | Similarity and specialized findings | E2E-08, FX-12, review-only proof |
| REQ-18 | Package providers and inventory | E2E-10, provider contracts |
| REQ-19 | Ownership/orphans/leftovers/cache retention | FX-29/30, E2E-10 |
| REQ-20 | Optional package updates and native transactions | Isolated transaction tests, E2E-10 |
| REQ-21 | Drives/health/read-only diagnostics | E2E-11, FX-31, real platform probes |
| REQ-22 | Snapshots/quotas and gated maintenance | FX-32, E2E-11, capability evidence |
| REQ-23 | Remote protocols and source/profile model | E2E-12/14, provider matrix |
| REQ-24 | SSH trust/auth/secret storage and lifecycle | FX-18/19, E2E-12, secret redaction |
| REQ-25 | Remote scanning and safe server cleanup | E2E-13, FX-19/20, scoped executor tests |
| REQ-26 | Transfers, queue, verified resume/commit/move | E2E-14, FX-14/21–23 |
| REQ-27 | Backup provider, encrypted versioned backups | E2E-15/16, FX-24, backend-only recovery |
| REQ-28 | Restore, verification, recovery portability | E2E-15/16, FX-25/26 |
| REQ-29 | Retention, pruning and cold archive | FX-27, retention properties, restore proof |
| REQ-30 | Sync/compare/migration, conflicts, safe delete gates | E2E-17, FX-28 |
| REQ-31 | Core safety invariants | Security gate, outside sentinels, E2E-04/24 |
| REQ-32 | Typed ActionPlan/review/journal/state machine | FX-35/36, E2E-03/04/24 |
| REQ-33 | Scoped mutation primitives and recovery | FX-04–08/14/15, native OS tests |
| REQ-34 | Threat model, hardening, fuzz and security reports | Threat model/ADRs, security CI, fuzz |
| REQ-35 | Privacy, permissions and data controls | FX-37/38, E2E-01/20, no network default |
| REQ-36 | Optional automation, profiles, queue, notifications | E2E-19/22, FX-34 |
| REQ-37 | Jev/local AI optional, rules-first, no authority | E2E-20, FX-33 |
| REQ-38 | Rust + GPUI native stack/optional dependencies | ADR, 3-OS prototype, feature builds |
| REQ-39 | Modular architecture/shared GUI and CLI core | Dependency review, architecture tests |
| REQ-40 | Persistence/concurrency/typed events | FX-17/36, E2E-22/24, migrations |
| REQ-41 | Safe CLI/config/interoperability | CLI E2E, schemas, docs, exit codes |
| REQ-42 | Lightweight measurable performance/no forced background | Benchmarks, FX-02/38, E2E-22 |
| REQ-43 | Actual cross-platform support | Native OS/arch tests, capability matrix |
| REQ-44 | Public repo, atomic Conventional Commits, best practices | CI/PR review and repo audit |
| REQ-45 | ADR/evidence registry | Reviewed ADRs with linked evidence |
| REQ-46 | Comprehensive test strategy | CI required checks, coverage/fuzz reports |
| REQ-47 | Mandatory fixtures/negative paths | FX-01–40 manifest and results |
| REQ-48 | Real E2E suites | E2E-01–24 logs/screenshots/platform results |
| REQ-49 | Visual/accessibility QA | Native screenshot matrix/manual review |
| REQ-50 | CI/CD and least privilege | Workflows/branch protection/release gates |
| REQ-51 | GoReleaser-like Rust release automation | dist + native packaging, signed draft verification |
| REQ-52 | One-command install/native packages/repositories | E2E-23, real channel install and uninstall |
| REQ-53 | Optional secure self-update | FX-40, E2E-23, managed-install behavior |
| REQ-54 | High-quality README/changelog/docs | Documentation/release review, real screenshots |

### 23.1 Definition of Done for any feature

- [ ] Requirement ID and exact scope/OS/provider capabilities documented; design/ADR approved where needed.
- [ ] Real working core implementation, no stubs pretending to succeed; UI and CLI share policy where applicable.
- [ ] User control and default-off behavior implemented; no forced permissions/network/AI/background tasks.
- [ ] Safety invariants, identity/scope revalidation, plan review, side effects, unsupported/partial/errors and recovery semantics implemented.
- [ ] Unit, integration, negative/security tests and relevant E2E pass on actual supported platforms; unsupported cases explicitly marked.
- [ ] Native UX polished, keyboard/RTL/accessibility and loading/error/empty states checked; no clipping or generic AI-slop UI.
- [ ] Resource impact measured and acceptable; optional dependencies/gates and privacy reviewed.
- [ ] Docs, changelog/README status, provider/rule schema, licenses and traceability updated. No invented measurements or feature claims.
- [ ] Atomic Conventional Commit(s), reviewed PR, CI green for required checks, sanitized evidence linked. No unresolved critical data-loss/security bugs.

### 23.2 Stable release checklist

- [ ] Final name/slug/license/package IDs owner-approved and checked; release assets have correct brand, not rejected name.
- [ ] Supported platform/architecture and capability matrix matches actual runtime tests; no fake parity.
- [ ] Required E2E/security/visual/performance results recorded; destructive actions tested only against disposable fixtures; known limitations visible.
- [ ] Signed native packages and checksum/attestation/SBOM verified; source tag/version immutable; license obligations met. Credentials/certificates available and scoped.
- [ ] Real clean OS install, launch, first scan, optional provider behavior, update/migration, uninstall tested; one-command package-manager commands actually published and verified.
- [ ] README polished, real screenshots/alt text, changelog curated, release notes and upgrade/rollback guidance, docs and support channels current.
- [ ] No secrets, user metadata, private paths or real backup data in artifacts/logs; optional telemetry/network remains off.
- [ ] Human release approval, draft validation and exact artifact promotion; package-channel publication status verified independently.

## 24. Research notes and upstream references

### 24.1 Research scope and limitations

Research was requested specifically through Exa. The preparation used 16 targeted Exa search queries across disk analysis/cleanup, file management, remote storage/transfer, backup/restore, filesystem health, package management/Parch, native Rust/safety, sync/security, and release/distribution. A total of up to 104 result slots were requested (8 × 7, 5 × 6, 3 × 6); results overlap and some first-pass output was truncated, so this is NOT a claim of 104 unique, fully read or independently verified sources. The references below are selected upstream materials whose returned titles/highlights were reviewed, plus clearly marked further-study references from the original design discussion. No code was copied. No actual benchmark, platform test, installation, repository creation, dependency audit, trademark check or provider integration was performed during this document drafting. Revalidate API versions, support, licensing, security advisories, package distribution policies and release tooling before implementation. These sources inspire proposed capabilities and constraints, not proof that this product already supports them.

### 24.2 Feature research: reviewed upstream evidence

| Reference | Concrete idea / implication for this specification |
| --- | --- |
| [Czkawka/Krokiet upstream repository](https://github.com/qarmin/czkawka/) and [Krokiet instructions](https://github.com/qarmin/czkawka/blob/master/instructions/INSTRUCTION_KROKIET.md) | Staged duplicate detection, similar media and specialized findings, caching, treemap/rings, hardlink distinctions. This app adds final strong equality verification, keeper protection, and explicit physical-space semantics. |
| [TreeSize manual](https://manuals.jam-software.com/treesize/EN/PDF/TreeSize.pdf) | Scan history, growth/space comparison, scope-sensitive baselines, snapshot comparisons, duplicate files/folders and hardlink accounting. Exa returned excerpts; not a full manual review. |
| [Double Commander help](https://doublecmd.github.io/doc/en/help.html) | Dual-pane file workflows, selection by mask, search, duplicate grouping, retaining a keeper, multiple search jobs. |
| [File Juggler documentation](https://www.filejuggler.com/documentation/) | Watch folders, declarative conditions/actions, filename/date/metadata variables, organizer rules. This app deliberately excludes arbitrary executable rule commands. |
| [dupeGuru documentation](https://dupeguru.voltaicideas.net/help/en/index.html) | Standard, music and picture duplicate modes; reference/selection/review flows and EXIF metadata. |
| [Spacedrive upstream repository](https://github.com/spacedriveapp/spacedrive) | Unified sources, offline searchable catalogs, portable metadata, content identities, cross-source duplicates, history, failure domains and redundancy; useful architecture inspiration, not dependency decision. |
| [rclone SFTP backend](https://rclone.org/sftp/) and [backend source](https://github.com/rclone/rclone/blob/master/backend/sftp/sftp.go) | SFTP over SSH v2, auth options, host key validation implementation, remote paths and backend-specific semantics. Strict verification is required in this product regardless of external defaults. |
| [rclone documentation](https://rclone.org/docs/) | Multiple storage backends, protocol-specific upload/overwrite/rename capabilities and remote operations. |
| [Cyberduck transfers](https://docs.cyberduck.io/cyberduck/transfer/) | Persistent transfer queue, resume/reload, protocol-dependent resumable upload/download. |
| [WinSCP protocols](https://winscp.net/eng/docs/protocols) and [transfer resume](https://winscp.net/eng/docs/resume) | SFTP/SCP/FTP/WebDAV/S3 capability differences; temporary filenames and resume behavior. Do not extrapolate one protocol's guarantees to another. |
| [rclone check](https://rclone.org/commands/rclone_check/) | Read-only source/destination verification, hashes vs size-only and download-based verification; crypt-specific check. |
| [rclone crypt](https://rclone.org/crypt/) | Client-side encryption wrapper, credential/key recovery and provider-specific integrity behavior. No custom encryption format proposed here. |
| [rclone bisync command](https://rclone.org/commands/rclone_bisync/) and [bisync safety guide](https://rclone.org/bisync/) | Prior listings, two-way comparison, access checks and explicit warnings; motivate safe baseline, sentinel/availability and deletion-threshold gates. |
| [Syncthing synchronization](https://docs.syncthing.net/users/syncing) and [versioning](https://docs.syncthing.net/users/versioning) | Conflict copies, delete/edit conflict behavior and version history; versioning limitations differ by side and are not an independent backup. |
| [rclone symlink advisory](https://github.com/rclone/rclone/security/advisories/GHSA-cf44-9pgv-m4xc) and [Syncthing symlink fix](https://github.com/syncthing/syncthing/commit/a0f771c221f6ef18fcc496e736670d85f36b8dec) | Concrete evidence that transfer/versioning can be attacked via links; motivates scoped handle operations and fail-closed link policy. Do not rely on an external engine without patched version and contract tests. |
| [restic documentation](https://restic.readthedocs.io/en/stable/) and [retention/forget/prune](https://restic.readthedocs.io/en/latest/060_forget.html) | Versioned backups, integrity checks, restore, retention and distinct physical prune with repository locks. Candidate first backup engine; verify pinned version. |
| [Kopia features](https://kopia.io/docs/features/) and [verification guidance](https://kopia.io/docs/advanced/consistency/) | Content-addressed incremental encrypted snapshots, policies, repository/snapshot verification and test restore as gold standard. Candidate additional provider. |
| [BorgBackup documentation](https://borgbackup.readthedocs.io/en/stable/) and [borg check](https://borgbackup.readthedocs.io/en/stable/usage/check.html) | Chunk deduplication, compression, authenticated encryption and separate repository/archive/data consistency checks. Candidate provider with platform caveats. |
| [smartmontools smartctl manual source](https://github.com/smartmontools/smartmontools/blob/main/src/smartctl.8.in), [NVMe support](https://www.smartmontools.org/wiki/NVMe_Support), [releases](https://github.com/smartmontools/smartmontools/releases) | Health, wear/temperature/error data and bridge/controller/permission limitations; unknown is not healthy; failing device calls for preservation first. |
| [Btrfs subvolume manual](https://btrfs.readthedocs.io/en/stable/btrfs-subvolume.html), [quota groups](https://btrfs.readthedocs.io/en/latest/Qgroups.html), [quota manual](https://btrfs.readthedocs.io/en/latest/btrfs-quota.html) | Shared extents/snapshots and referenced/exclusive accounting; quotas can have performance cost. No automatic quota enablement or fake reclaim estimates. |
| [Parch Update](https://github.com/parchlinux/parch-update) | Full upgrade across supported Parch/Arch/AUR/Flatpak, optional orphan cleaner and cache retention. Product keeps update separate and optional. |
| [Parch Pacman Utils](https://github.com/parchlinux/pacman-utils) and [Parch GNU/Linux](https://parchlinux.com/en) | Focused Pacman utility concepts, Parch Store/Doctor and AppImage maintenance inspiration. Audit AGPL and other licenses before code reuse. |
| [Arch paccache manual](https://man.archlinux.org/man/paccache.8) and [ArchWiki Pacman](https://wiki.archlinux.org/title/Pacman) | Native cache dry run and configurable retention (documented default three versions); package manager semantics and safe full-upgrade policy. |
| [Homebrew manual](https://docs.brew.sh/Manpage) | Manager-specific cleanup and bundle/dependency behaviors; native transaction and preview rather than generic deletion. |

### 24.3 Technical and distribution research: reviewed upstream evidence

| Reference | Implication |
| --- | --- |
| [GPUI](https://gpui.rs/), [GPUI Rust API](https://docs.rs/gpui/latest/gpui/index.html), [installation](https://gpui.rs/docs/installation/), [Linux support](https://gpui.rs/docs/platforms/linux/), [release notes](https://gpui.rs/docs/reference/release-notes/) | Native GPU rendering and Windows/macOS/Linux support, pre-1.0 breaking API risk, platform dependencies, Wayland/X11 and test APIs. Prototype and pin; measure real memory/size/RTL/accessibility. |
| [cap-std filesystem API](https://docs.rs/cap-std/latest/cap_std/fs/) and [Dir semantics](https://docs.rs/cap-std/latest/cap_std/fs/struct.Dir.html) | Directory-relative capability-oriented filesystem operations and platform-specific handle constraints. A capability API is not a full sandbox or universal TOCTOU solution; verify concrete guarantees. |
| [dist / cargo-dist repository](https://github.com/axodotdev/cargo-dist), [configuration](https://axodotdev.github.io/cargo-dist/book/reference/config.html), [installers](https://axodotdev.github.io/cargo-dist/book/installers/index.html), [CI](https://axodotdev.github.io/cargo-dist/book/ci/index.html), [Homebrew installer](https://axodotdev.github.io/cargo-dist/book/installers/homebrew.html) | GoReleaser-like Rust release orchestration, checksum config, shell/PowerShell/MSI/formula installers and GitHub CI; augment for native GUI packaging/security. Audit generated installers rather than blindly using remote-script execution. |
| [GitHub immutable releases](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases) | Immutable tags/assets help protect release supply chain; verify availability/configure before publishing. |
| [GitHub artifact attestations](https://docs.github.com/en/actions/concepts/security/artifact-attestations) and [provenance usage](https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations) | Signed provenance tied to build source and workflow; verify final bytes and public verification instructions. |
| [GitHub build system security](https://docs.github.com/en/code-security/tutorials/implement-supply-chain-best-practices/securing-builds) | Signing and secure build infrastructure; isolate release secrets and trusted runners. |
### 24.4 Further-study references from original concept (not full-source validated in this drafting)

These projects/tools and design references are relevant candidates to inspect in future ADRs. They are not claims of current features, licensing compatibility or mandatory dependencies. Verify actual upstream docs and status before use.

- Disk visualization and traversal: [DaisyDisk](https://daisydiskapp.com/), [WizTree](https://diskanalyzer.com/), [SquirrelDisk](https://github.com/adileo/squirreldisk), [dua-cli](https://github.com/Byron/dua-cli), [dust](https://github.com/bootandy/dust), Baobab. Compare equivalent filesystem/size semantics.
- Cleanup/development: [BleachBit](https://github.com/bleachbit/bleachbit), [Kondo](https://github.com/tbillington/kondo), [Parch GitHub organization](https://github.com/parchlinux), Parch Doctor/Store/MCP concepts, [Smart Cleaner](https://github.com/DonutsDelivery/Smart-Cleaner), Mole. Review rule licensing and semantics; never import unsafe blanket cleanup behavior.
- File management/sync: Hazel, fclones, Everything, ripgrep, FileZilla, rsync, OpenSSH. Use official documentation and capability/security review for any integration.
- UI: [Zed](https://github.com/zed-industries/zed), Linear, Raycast, [Iced](https://iced.rs/), [Dioxus](https://dioxuslabs.com/). Inspiration/fallback research only; no copying proprietary design assets.
- Rust ecosystem: [Clap](https://docs.rs/clap/), [Rayon](https://docs.rs/rayon/), [jwalk](https://docs.rs/jwalk/), [Tokio](https://tokio.rs/), [rusqlite](https://docs.rs/rusqlite/), [SQLite](https://sqlite.org/), [notify](https://docs.rs/notify/), [BLAKE3](https://github.com/BLAKE3-team/BLAKE3), [trash](https://docs.rs/trash/), [sysinfo](https://docs.rs/sysinfo/), [keyring](https://docs.rs/keyring/), [Fluent](https://projectfluent.org/), [Serde](https://serde.rs/), [tracing](https://docs.rs/tracing/), [thiserror](https://docs.rs/thiserror/), [cargo-nextest](https://nexte.st/), [proptest](https://docs.rs/proptest/), [Insta](https://insta.rs/), Criterion, rust-fuzz. Evaluate concrete versions and license/feature budgets.
- Platform packaging: official Apple Developer code-signing/notarization, Microsoft Authenticode and WinGet manifests, Homebrew cask/formula, Scoop buckets, Arch AUR packaging, Flatpak/Flathub and AppStream, distro `.deb`/`.rpm` policies, Sigstore/SLSA, SPDX/CycloneDX, [Conventional Commits](https://www.conventionalcommits.org/), [Semantic Versioning](https://semver.org/), [Keep a Changelog](https://keepachangelog.com/), [git-cliff](https://git-cliff.org/). Validate exact supported processes/accounts/fees before production release.
- Backup/device/provider docs to inspect during implementation: OpenSSH, NFS/SMB, WebDAV RFCs, S3 API/object versioning and conditional requests, rsync, CISA backup guidance, Windows VSS/storage APIs, APFS/Time Machine, ZFS/LVM, Docker/Podman, Cargo, npm/pnpm, pip/Conda, Flatpak, Nix and official package managers. Jev API details require project-specific verification and owner-authorized credentials; do not infer endpoints from this document.

## 25. Final implementation directive

The owner has asked for the full, beautiful, lightweight, native cross-platform app: selective disk cleanup is the heart, but file browsing and organization, storage insight, remote servers, file transfer, backup/restore, synchronization, package maintenance and storage health are first-class modules. Keep every feature optional and every destructive action reviewable. Make installing and recommending the app effortless. Preserve trust over flashy claims, real native design over generic templates, measured performance over marketing, and safe small verified commits over giant unreviewed code dumps.

Build in the proposed sequence with real cross-platform tests, maintain traceability, and report blockers honestly. Do not claim an implementation, signing, package publication or supported platform until evidence exists. Do not reduce the specification to a superficial cleaner or omit a capability because it is difficult. The owner has approved Pira and the public sudosz/pira repository. Continue with platform verification and the remaining feature gates; never test destructive operations on real user data.
