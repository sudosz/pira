# Architecture decisions

This registry documents the current alpha's decisions and the evidence still
needed to widen them. **Adopted** means the decision is reflected in this
source tree, not that every platform or feature is verified. **Proposed**
means the production approach is not established. Follow the linked sources
and tests at the revision being reviewed; consult [platform support](platform-support.md)
for the distinction between build, native runtime and release evidence.

Use these IDs in changes that alter a safety boundary or introduce a provider.
Record the alternatives, affected platforms, failure and recovery behavior,
fixture results, and conditions for reconsidering the decision. Update rather
than silently replace previous constraints.

## 0001 — Name and license · Adopted

Pira is a native storage workspace. The current source uses GPL-3.0-only, rather
than continuing the earlier permissive licensing. This preserves recipients'
source rights for distributed modified versions; it does not invalidate prior
licenses or prohibit commercial distribution. Preserve notices and corresponding
source archives. Revisit only through an explicit licensing decision.
Evidence: [license policy](licensing.md), [license](../LICENSE).

## 0002 — Native desktop · Adopted with platform gaps

Use pinned GPUI rather than a web runtime or separate UI implementations.
Keep the CLI independent of GPU and display dependencies. The shared toolkit
reduces duplicated UI code, but accessibility, font rendering, window behavior
and packaging still differ by OS. Revisit the pin or backend if native
compact-window, localization, accessibility or measured frame latency cannot
meet the acceptance criteria; don't infer parity from compilation.
Evidence: [desktop dependencies](../apps/desktop/Cargo.toml),
[build guide](build-from-source.md), [Linux native smoke](../scripts/ci/smoke-atspi-linux.py).

## 0003 — Shared domain and source capabilities · Adopted with gaps

Keep filesystem and provider contracts in core; desktop and CLI adopt the
same typed planning and review boundaries. Do not unify remote listing,
native filesystem identity or protected device access into interchangeable
write capabilities. This limits features until a provider proves its own
guarantees. Revisit when a new provider can demonstrate scoped read/write
operations and native error handling.
Evidence: [workspace](../Cargo.toml), [provider contracts](../crates/core/src/providers.rs),
[remote boundaries](remote-transfer.md).

## 0004 — Local mutations and identity · Adopted, Linux first

Prefer scoped, identity-bound operations and require current plan evidence
rather than operating on remembered path strings alone. Linux implementations
use scoped primitives and decline unsupported filesystem semantics. Path-only
cross-platform fallback is not equivalent; Windows and macOS mutation parity
needs native replacement, link, locked-file and recovery tests.
Evidence: [rename implementation](../crates/core/src/organize/rename_linux.rs),
[trash implementation](../crates/core/src/home_trash/linux.rs),
[organizer native smoke](../scripts/ci/smoke-organizer-group-linux.py).

## 0005 — Scan, accounting and index · Proposed evolution

The alpha uses a shared scanner and an opt-in embedded SQLite catalog/history
rather than a persistent database service. Catalog refresh streams
metadata into SQLite instead of collecting and sorting all file
entries in Rust. SQLite stages and sorts rows before building compact search indexes; cancellation retains the previous index, and incomplete data requires
explicit opt-in. Keep logical
totals separate from measured allocated and actually reclaimed bytes. The desktop's
full scan still retains file entries; verify migration/crash recovery,
SQLite disk usage and accounting on large fixtures before claiming broad
resource-budget compliance.
Evidence: [scanner](../crates/core/src/scan.rs), [catalog](../crates/core/src/catalog.rs),
[performance methodology](performance.md).

## 0006 — Plans, approval and recovery · Adopted in supported actions

A preview is not execution. Typed plans and stale-input refusal replace
immediate operations on selected rows. A completed receipt records actual
outcomes; a planned item is not a completed action. Durable, uniform recovery
across every workflow remains a separate requirement. Extend only with
failure/partial/boundary tests and explicit irreversible consequences.
Evidence: [plan](../crates/core/src/plan.rs), [history](../crates/core/src/history.rs),
[transfer plan](../crates/core/src/transfer_plan.rs).

## 0007 — Cleanup and classification rules · Adopted with narrow coverage

Prefer reviewed, evidence-based detectors to arbitrary user commands or
directory-name-only deletion. Candidates remain unselected; known protected
namespaces are excluded, not presented as a comprehensive profile detector.
Separate user category rules from cleanup authority. Linux extension rules
are versioned and scoped; they do not silently recategorize existing catalogs.
An explicit rule-aware catalog refresh commits its exact rule document and
categories together, while default refresh retains built-in behavior. Older
readers refuse a rule-aware schema rather than misrepresent it.
Extend detector coverage with positive and negative fixtures, exact scope,
active-use considerations and recoverability.
Evidence: [cleanup design](cleanup-design.md), [rules store](../crates/core/src/category_rules_store.rs),
[indexed impact](../crates/core/src/category_impact.rs),
[native rule fixture](../scripts/ci/smoke-organizer-rules-linux.py).

## 0008 — Remote trust and transfer · Adopted as browse-only

Use an optional SFTP backend with a pinned host key rather than trusting an
unknown host or inventing a uniform filesystem model. A server's reported
listing cannot prove the identity of a subsequently opened path. Inspection
and prospective destination review do not authorize content transfer. Do
not enable downloads, upload or cleanup until a provider offers enforceable
root/no-link confinement and opened-handle evidence, with adversarial tests.
Evidence: [remote implementation](../crates/core/src/remote.rs),
[loopback fixture](../scripts/ci/smoke-sftp.sh), [remote transfer boundary](remote-transfer.md).

## 0009 — Transfer staging and verification · Adopted with provider gaps

Separate reviewed copy/cut and verification from raw native copy throughput.
Use checked staging and collision refusal; platform offload is a conditional
optimization, not a reason to weaken identity or byte verification. Same
filesystem copy-on-write is not a second physical copy. Broader resumable
queue and cross-platform semantics require independent checkpoint, failure,
and collision tests. Measure raw versus equivalent reviewed operations.
Evidence: [copy backends](copy-backends.md), [Linux offload](linux-copy-offload.md),
[transfer code](../crates/core/src/transfer.rs),
[portable CLI fixture](../scripts/ci/smoke-portable-cli-transfer.py).

## 0010 — Backup provider · Adopted, local restic

Use a separately installed restic executable for encrypted local repositories,
instead of inventing an archive format or bundling an engine. Verify the
executable/repository scope and use explicit snapshots and fresh restore
destinations. Unreadable inputs and partial snapshots must not be reported
as complete recovery. Extend providers after independent restore and
credential-boundary tests; retention preview is not pruning.
Evidence: [optional tools](optional-tools.md), [backup core](../crates/core/src/backup.rs),
[native retention fixture](../scripts/ci/smoke-backup-retention-linux.py).

## 0011 — Synchronization · Proposed evolution

The current Linux copy-new subset requires a reviewed exact plan and refuses
overwrites, recursive mirroring and deletion. A mature sync engine could
broaden this, but must prove its same-root containment, per-item identity,
collision/conflict handling and partial recovery before adoption. Compare
report-only results first; no destructive mirror default.
Evidence: [optional tools](optional-tools.md), [sync core](../crates/core/src/sync.rs).

## 0012 — Applications and packages · Adopted, limited inventory

Prefer explicit read-only platform inventory and native package provider
metadata to launching arbitrary uninstall commands. Linux launcher records give scoped names and sources, not measured app sizes;
package metadata is separate. Windows registry metadata uses a separate
fixed-buffer query-only boundary with source-view identities and refuses
symbolic registry keys. Native Windows registry and explicit Apps UI have since passed on a disposable runner. macOS observes shallow application-folder directory names from conventional locations, refusing symlinked ancestry and opening no app bundle. The provider has synthetic Linux tests but no native macOS confirmation. Provider-reported orphan eligibility is not approval to remove.
Broader platform inventory and transactions need native fixtures, scoped
permissions, transaction locks, recovery and accurate unknown states.
Evidence: [desktop metadata provider](../crates/core/src/desktop_apps.rs),
[packages](../crates/core/src/packages.rs), [native Apps smoke](../scripts/ci/smoke-app-inventory-linux.py), [Windows registry boundary](../crates/windows-apps/src/native.rs).

## 0013 — Health and privilege · Adopted with physical-device gaps

Keep the GUI unprivileged; use existing OS-scoped read mechanisms on explicit
request rather than blanket elevation. Unknown telemetry is not sleep or a
healthy result. Device access can wake hardware, so distinguish inventory,
cached report and live read. No erasure, repair, counter reset or firmware
operation is authorized. Revisit privileged helpers only with a signed,
typed, least-privilege design and physical-device tests.
Evidence: [permission model](permission-model.md), [health core](../crates/core/src/health.rs),
[platform support](platform-support.md).

## 0014 — Privacy and external providers · Proposed evolution

Read local, user-selected scope by default. Remote and backup providers are
separate opt-in operations, with selected destinations and no passwords in
reports. Do not send paths or content to an AI provider or enable telemetry
as a side effect of running local features. A comprehensive credential store,
catalog retention policy and optional data flows need specific platform
decisions and tests before expansion.
Evidence: [permissions](permission-model.md), [remote](remote-transfer.md),
[optional tools](optional-tools.md).

## 0015 — Packaging and updates · Proposed production delivery

Use independent build and verification jobs, exact revision binding and
corresponding source. Keep unsigned alpha artifacts separate from trusted
distribution. Production signing, macOS notarization, installer upgrades,
rollback/update verification and one-command installation require verified
platform-specific artifacts and explicit publication approval. A portable
build or an offline signature fixture alone is not a signed release.
Evidence: [CI and rehearsals](ci.md), [release verification](release-verification.md),
[platform support](platform-support.md).

## 0016 — Accessibility and localization · Adopted with coverage gaps

Use bundled, noticed fonts and native semantic controls with exact accessible
names rather than relying on visual widgets alone. Respect reduced motion,
keep tooltips supplemental, and preserve focus on error and modal dismissal.
Linux AT-SPI is useful evidence, not proof for Windows UI Automation,
VoiceOver, RTL/IME, narrow-window or visual layout on all platforms.
Extend the native matrix before declaring equivalent support.
Evidence: [font provenance](../apps/desktop/fonts/SOURCES.md),
[typography](../apps/desktop/src/typography.rs), [native smoke](../scripts/ci/smoke-atspi-linux.py).

## 0017 — Optional dependencies and performance · Adopted with measurement gaps

Keep default members headless and optional external tools separate, rather
than starting services or loading heavyweight engines for ordinary browsing.
Tune release builds and copy backends using comparable workloads. Avoid
promising uniform throughput, idle memory or startup targets until measured
on documented hardware and datasets; never omit requested correctness
checks to improve a benchmark. Revisit dependency and index choices using
repeatable latency, memory, size and throughput results.
Evidence: [workspace profiles](../Cargo.toml), [performance](performance.md),
[CI caching and workflows](ci.md).

## 0018 — Scheduling and automation · Proposed production lifecycle

Separate reviewed backup schedule generation from activation. The Linux
draft exports guarded service/timer text and plan details; generating or
copying a draft does not install, enable or execute a timer. No implicit
daemon, privileged scheduler or pruning. A production lifecycle needs explicit
enable/disable, stale-configuration refusal, scope and credentials review,
restart behavior, cleanup without deleting user backups, and corresponding
platform-native tests.
Evidence: [schedule core](../crates/core/src/backup/schedule.rs),
[native draft fixture](../scripts/ci/smoke-backup-schedule-linux.py),
[Linux disposable scheduler rehearsal](../scripts/ci/circle-backup-scheduler.sh).
