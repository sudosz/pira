# Measuring scan performance

Pira's scan benchmark runs the real release CLI over disposable sparse files, without touching user data. Run as a normal user on Linux with GNU time and enough free inodes and disk space. The script reserves 1024 MiB by default; use `--reserve-mib` to increase that floor:

```sh
cargo build --release --locked -p pira-cli
python3 scripts/benchmark-scan.py target/release/pira --files 100000 --runs 9
```

For a lower-memory logical-only result (file count, logical bytes, per-category totals and traversal coverage), use `pira scan /path/to/folder --summary`. This does not retain per-file rows or calculate physical allocation; `allocated_bytes` is explicitly null. The benchmark defaults to the full inventory; pass `--summary-lane` to also measure the smaller logical-only workload. It verifies matching logical totals and coverage before timing; the summary measurement is not a like-for-like full-inventory speedup.

If GNU time is unavailable, compile the small Linux child-accounting helper into a private temporary directory and pass the resulting executable using `--usage-wrapper`:

```sh
work=$(mktemp -d)
cc -O2 -Wall -Wextra -Werror scripts/benchmark-child-usage.c -o "$work/child-usage"
python3 scripts/benchmark-scan.py target/release/pira --usage-wrapper "$work/child-usage" --summary-lane
```

The standalone helper uses `wait4` on the exact command after fork/exec, rather than inheriting Python's larger resident-memory high-water mark. The report includes the resource-accounting backend and exact binary digests.

The script checks mixed-case categorization, static symlink skipping, hardlink accounting, denied-directory reporting, entry limits, and refusal to compare an incomplete inventory. It reports per-run wall time, process CPU times and peak RSS as JSON. For an A/B on one host, pass another release CLI with `--against`. Do not run the permission case as root.

## Initial baseline

On a Linux x86-64 host (Xeon Platinum 8488C, two available CPUs, ext-family filesystem), the pre-warmed mixed fixture had 100,000 sparse files in 789 directories. The baseline release CLI at `4c76e87` took a **535.8 ms median** (516.2–788.8 ms across nine samples); median peak RSS was **116.93 MiB**. This includes process launch, enumeration, metadata and category work, sorting, and JSON serialization to `/dev/null`.

This is not a cold-drive, pure traversal, remote-storage or desktop interaction benchmark. Permission-denied handling and no-link behavior are tested against static fixtures; they are not evidence of behavior under concurrent filesystem changes. Do not use this number as a cross-runner CI threshold.


## Buffered inventory and logical summary

An independent same-host A/B used the exact verified Linux release CLIs from
CircleCI Debian consumer jobs 187 (`c9d33cb`) and 194 (`65d35c4`). Each
fixture had 200,000 sparse files in RAM-backed scratch on Linux 6.18.64,
AMD EPYC 9V45, nine available CPUs. Six runs per lane per fixture
were counterbalanced, after warm-up. Before timing, both full reports were
sorted by exact path and compared as JSON; all rows, values, and coverage
matched. The optional summary was separately checked against the common
logical totals and coverage, including permission and hardlink fixtures.

| Fixture and metric | Previous full report | Buffered full report | Logical summary only¹ |
| --- | ---: | ---: | ---: |
| Mixed extensions, median | 938.3 ms | 505.8 ms | 206.6 ms |
| Mixed extensions, median peak RSS | 237.34 MiB | 53.64 MiB | 3.38 MiB |
| Unknown extension, median | 885.4 ms | 495.2 ms | 194.8 ms |
| Unknown extension, median peak RSS | 240.06 MiB | 53.68 MiB | 3.35 MiB |

The buffered full-inventory implementation reduced median wall time by
46.1% and 44.1%, and median peak RSS by 77.4% and 77.6%, on these two fixtures.
The summary lane (¹) deliberately omits per-file rows and allocation
estimates; its different output must not be treated as an equivalent full
scan. This is metadata enumeration and JSON output, not a physical-disk,
cold-cache, or file-copy throughput claim. Peak RSS comes from a standalone
Linux `wait4` helper; no other user directories were scanned. [Raw paired
samples and exact binary digests](benchmarks/scan-buffered-200k.json).

## Faster full inventory and storage-purpose analysis

The full scan still uses bounded, serial, no-follow metadata enumeration. Two
CPU-side changes preserve the existing output and policy: compare paths only
when file sizes tie, and match the exact protected browser/Trash namespaces
with a bounded stack lookup and one lexical component pass. Neither change
adds filesystem calls, opens file contents, follows new links, changes
permissions, or increases traffic to a disk.

A same-host A/B compared release source `f06b7b2` with `b950389`, built
locally with Rust 1.100.1 using the same locked release profile. On Linux
7.0.0-1018-aws x86-64, Xeon Platinum 8488C (two available CPUs), nine paired
warm runs used private RAM-backed synthetic trees. The real full CLI includes
process launch and JSON serialization to /dev/null; both fixtures have
100,000 sparse files and 789 directories excluding the root. Full report
equality and the static hardlink, symlink, permission-denied and entry-limit
checks passed before timing.

| Real full CLI | Before | After | Median time reduction |
| --- | ---: | ---: | ---: |
| Mixed extensions | 292.6 ms | 233.7 ms | 20.1% |
| Unrecognized extension | 281.4 ms | 226.4 ms | 19.5% |
| Mixed peak RSS | 29.91 MiB | 30.18 MiB | — |
| Unrecognized peak RSS | 29.94 MiB | 30.23 MiB | — |

A separate core example measures the real walk (finished progress event),
full inventory including sort, and immutable purpose/cleanup analysis
without timing JSON serialization/digests. The mixed tree includes ordinary,
personal, browser, Trash and Git namespaces; the ordinary tree excludes the
last three. Each has 100,000 sparse files in deeply nested directories plus
two bytecode-suggestion fixtures, and nine counterbalanced pairs. Inventory,
purpose summary and cleanup-plan digests matched on every run.

| Core stage | Mixed before → after | Ordinary before → after |
| --- | ---: | ---: |
| Metadata walk | 181.2 → 182.1 ms | 179.4 → 178.2 ms |
| Full inventory | 293.0 → 222.9 ms | 296.3 → 217.3 ms |
| Purpose + cleanup | 359.6 → 204.0 ms | 406.0 → 228.9 ms |
| Combined per-run median | 652.5 → 431.3 ms | 700.0 → 446.8 ms |

The combined path reduced median elapsed time by 33.9% and 36.2%
respectively. Metadata enumeration itself was unchanged: CPU post-processing
is where the gains came from. This is not a cold HDD/SSD, actual desktop
rendering, or Windows/macOS performance claim. The ordinary/core lane also
does not include desktop history capture, folder-tree preparation or
interaction latency. Native device-specific acceleration and a bounded
concurrency policy require separate cross-platform correctness and physical
media measurements; high thread counts can hurt HDD seek latency and power.

Reproduce with two separately built release CLIs and the *same*
`crates/core/examples/scan-stages.rs` example source copied into both source
revisions before building:

```sh
cargo build --release --locked -p pira-core --example scan-stages
python3 scripts/benchmark-scan-stages.py /path/to/baseline/scan-stages \
  /path/to/candidate/scan-stages --files 100000 --runs 9
# Add --ordinary for the ordinary namespace fixture; on a RAM-backed host
# pass --scratch /dev/shm with at least 1024 MiB free reserve.
python3 scripts/benchmark-scan.py /path/to/candidate/pira \
  --against /path/to/baseline/pira --files 100000 --runs 9
```

Raw samples and exact independent binary digests:
[full CLI](benchmarks/scan-lazy-sort-100k.json),
[mixed core stages](benchmarks/scan-analysis-mixed-100k.json),
[ordinary core stages](benchmarks/scan-analysis-ordinary-100k.json).

### Next traversal experiments (not implemented)

The metadata walk depends on filesystem and device characteristics. A future
backend must preserve exact scope, no-follow behavior, coverage, allocation
identity, cancellation, and the entry budget before it replaces the existing
walker. Compare first-pass and warmed fixtures separately; keep the full
inventory and analysis outputs equivalent. Never drop global caches or read
file bodies to manufacture a faster metadata benchmark.

- Linux: evaluate descriptor-relative metadata lookups using
  [statx](https://man7.org/linux/man-pages/man2/statx.2.html) and
  [readdir](https://man7.org/linux/man-pages/man3/readdir.3.html).
  Directory entry type can be unknown; cached or approximate metadata must
  not silently replace the current checks. [Gdu's upstream experiment](https://github.com/dundee/gdu/pull/829)
  measured 585 → 483 ms sequentially and 160 → 112 ms in its parallel
  Linux workload. Those are not Pira results.
- Physical media: compare 1, 2, 4 and 8 bounded directory workers on the same
  SSD and HDD fixtures, including first-result latency and cancellation.
  HDD seek overhead can make serial traversal preferable. A
  [Linux rotational-device hint](https://docs.kernel.org/block/queue-sysfs.html)
  is not a performance guarantee; unresolved/network devices remain conservative.
- Windows: evaluate handle-based batched
  [directory metadata](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_extd_dir_info)
  with file identity, raw UTF-16, and reparse-point checks. Do not use raw MFT or
  privileged USN enumeration as a default scanning path.
- macOS: evaluate [getattrlistbulk](https://github.com/apple/darwin-xnu/blob/master/bsd/man/man2/getattrlistbulk.2)
  with validated record bounds, returned-attribute masks and explicit fallback.
- Incremental indexes are a future optimization, not live ground truth:
  [inotify](https://man7.org/linux/man-pages/man7/inotify.7.html) and
  [FSEvents](https://developer.apple.com/library/archive/documentation/Darwin/Conceptual/FSEvents_ProgGuide/UsingtheFSEventsFramework/UsingtheFSEventsFramework.html)
  require invalidation/rescan after overflow or missed events.

## Desktop startup and idle

Measure the checked release binary on a Linux desktop host with Xvfb,
D-Bus and the PyGObject AT-SPI bindings:

```sh
python3 scripts/benchmark-desktop-idle-linux.py target/release/pira-desktop --launches 5 --idle-seconds 600
```

The harness starts an independent software-rendered X11 desktop and session
bus with a fresh temporary Pira profile, reduced motion, no scanned source
and no enabled background modules. Startup is the time to the named
command-palette button and quiet no-scan status in the actual accessibility
tree. It records per-launch times and, after three seconds of settling,
samples the exact process for ten minutes: RSS, PSS, private clean/dirty
memory, CPU time, kernel-accounted read/write bytes and thread count.
Binary size and SHA-256 are also recorded. It does not scan the user's
filesystem, operate the user's desktop, or claim cold-cache startup,
physical-GPU memory, zero network requests, or other-process CPU usage.

### Native Linux measurement

The exact verified `65d35c4` Linux desktop from CircleCI Debian job 194 was
launched five times on an Arch Linux x86-64 desktop host (Linux 6.18.67 LTS,
eight available CPUs). An isolated software-rendered X11 session and private
D-Bus/profile were used; no source was opened and reduced motion was enabled.

| Metric | Observed |
| --- | ---: |
| Median warm launch to named accessible control and idle status | 166.3 ms |
| Warm launch range (five runs) | 165.1–290.7 ms |
| Stripped desktop binary | 35.25 MiB |
| Median RSS over 600 s | 241.60 MiB |
| Median PSS over 600 s | 118.47 MiB |
| Median private clean + dirty memory | 99.13 MiB |
| CPU over 600 s | 1.74 s (0.29% of one logical CPU) |
| Kernel-accounted process storage read/write bytes during idle | 0 / 0 |

[Raw native idle observations](benchmarks/desktop-idle-zeus-62.json).
The launch result is promising, but the private memory and binary size miss
our aspirational 80 MB and 30 MB goals. RSS includes shared mappings and is
not equivalent to private memory. These measurements deliberately use
software rendering, not native GPU accounting; they do not prove zero
network traffic, zero I/O in other processes, or cold launch performance.
Do not claim idle parity across operating systems.

### Follow-up: mapped memory attribution

The exact verified Linux portable desktop from CircleCI Debian consumer job
236 (`7e3a6fb`) was measured on the same Arch Linux host using five launches,
121 process samples over 600.006 seconds, and the optional
`--mapping-breakdown` flag. The executable was extracted to tmpfs for this
isolated test, not installed.

| Metric | Observed |
| --- | ---: |
| Median warm launch | 164.4 ms |
| Warm launch range | 164.3–333.9 ms |
| Stripped executable | 35.42 MiB |
| Median RSS / PSS | 241.45 / 118.97 MiB |
| Median private clean + dirty | 96.92 MiB |
| CPU over 600 s | 1.86 s (0.31% of one logical CPU) |
| Kernel-accounted process storage read/write bytes during idle | 0 / 0 |

[Raw observations and binary digest](benchmarks/desktop-idle-zeus-69.json).
A separate, untimed mapping snapshot shows 51.90 MiB private in anonymous
heap/stack mappings, 22.53 MiB attributed to the executable mapping, and
20.28 MiB private attributed to graphics-library mappings. The executable
was RAM-backed in this test; these are mapping classes, not allocator or
renderer ownership, nor a measure of GPU memory. The private-memory and
executable-size goals remain unmet. The launch and memory values are
descriptive; two separate runs do not establish a statistically controlled
performance improvement or equivalent installed-binary memory accounting.

## Measuring verified copies

Run the release CLI against generated files in disposable scratch. The
benchmark independently compares SHA-256 before and after copying and checks
that a batch review does not create any destination entries.

```sh
cargo build --release --locked -p pira-cli
python3 scripts/benchmark-copy.py target/release/pira --scratch /path/to/scratch --mode single --size-mib 1 --files 24
python3 scripts/benchmark-copy.py target/release/pira --scratch /path/to/scratch --mode job --size-mib 1 --files 24
```

`single` launches the existing verified Copy command once per file. `job`
measures a reviewed batch and also reports preview latency separately. Its
execution measurement includes process launch, fresh review, and per-file
readback verification. Both are warm-cache, same-volume measurements, not
raw disk throughput or comparisons against other applications.

## Measuring a catalog refresh

Use the real release CLIs with a fresh synthetic SQLite store for each run.

```sh
python3 scripts/benchmark-catalog.py /path/to/new/pira --against /path/to/old/pira --scratch /path/to/scratch --files 200000 --runs 3
```

The benchmark checks identical sorted path/category/size records rather than comparing different results. It records process wall time, Linux peak RSS and SQLite database bytes, with a 1 GiB scratch reserve.

In a same-host, Linux 6.18.64 x86-64 tmpfs fixture (200,000 files, 1,280,000 logical bytes, three alternating pairs), independently verified optimized CLI archives at `10fba72` (collected scan) and `8efcaef` (streaming metadata) produced identical row digests.

| Median | Collected scan | Streaming metadata, initial implementation |
| --- | ---: | ---: |
| Refresh wall time | 0.931 s | 0.824 s |
| Peak RSS | 44.24 MiB | 16.04 MiB |
| Final SQLite database | 33.92 MiB | 60.03 MiB |

[Raw paired results](benchmarks/catalog-streaming-200k.json). The initial streaming variant lowered measured peak RSS by 63.7% on this fixture, but produced a 77% larger database from random B-tree insertion. That is a storage regression, not a blanket improvement. A second same-host comparison against the collected baseline, using exact verified optimized CLI `d87902a` from CircleCI #59, measures the compact staged implementation below. It retains the same sorted row digest for all six runs (identical 200,000 path/category/size records).

| Median | Collected baseline (rerun) | Compact streaming |
| --- | ---: | ---: |
| Refresh wall time | 1.056 s | 0.681 s |
| Peak RSS | 44.23 MiB | 16.04 MiB |
| Final SQLite database | 33.92 MiB | 32.44 MiB |

[Raw compact paired results](benchmarks/catalog-compact-200k.json). On this synthetic run the compact candidate reduced median wall time by 35.5%, peak RSS by 63.7% and final SQLite bytes by 4.4% relative to the collected rerun. The compact final database is also 46% smaller than the earlier streaming implementation (separate run, same deterministic fixture). SQLite temporary staging and journaling may need additional scratch space during refresh; the benchmark reports only final database bytes, not peak disk usage. These are metadata operations in RAM-backed scratch, not a claim about physical-disk speed, cold-cache behavior or a desktop memory budget.

## Measuring indexed name matching

An indexed Explorer query uses read-only in-memory scan records. Superseded
queries cooperatively stop before the next 128-entry checkpoint; a cancelled
query publishes no partial row list. The shared core tests exercise initial
and mid-query cancellation, exact candidate ordering, and matching after the
fixture files have been removed (no live file read).

The path-normalization fast path avoids temporary strings for already
normalized ASCII names and preserves the previous Unicode and platform
separator behavior. Reproduce the separate CPU-only measurement:

```sh
python3 scripts/benchmark-indexed-path-match.py --passes 2
```

Each pass checks the exact match vector, warms both implementations, and
alternates seven timing pairs over 200,000 generated path strings per lane.
The harness compiles the checked-in pure helper and test with `rustc -O`;
this is not a full Explorer/search, scan, database, or disk benchmark.
On an x86-64 Linux Xeon Platinum 8488C host (Rust 1.100.1, candidate
`34e4416`), the measured results were:

| Fixture | Pass | Legacy median | Candidate median | Reduced time |
| --- | ---: | ---: | ---: | ---: |
| Lowercase ASCII | 1 | 12.185 ms | 8.090 ms | 33.6% |
| Lowercase ASCII | 2 | 8.372 ms | 6.032 ms | 28.0% |
| Mixed ASCII/Unicode | 1 | 14.763 ms | 12.063 ms | 18.3% |
| Mixed ASCII/Unicode | 2 | 23.039 ms | 20.936 ms | 9.1% |

[All 28 paired observations](benchmarks/indexed-path-match-200k.json).
Separate passes varied substantially; do not treat these observations as a
CI threshold, a desktop latency guarantee, or a Windows/macOS result.


## Responsiveness and platform-specific scan research

Measure scan throughput separately from interaction latency: time to first
activity, time to first usable result, cancellation response, frame intervals,
and peak memory at the same inventory size. Directory reads and CPU-heavy
index preparation must remain off the UI thread. Do not animate typing,
scrolling, hover, or immediate selection; short decorative feedback is useful
when an overlay or verified operation result appears. These choices follow
the interaction principles described in [Arke's design notes](https://github.com/Koimsurai/Arke/blob/main/docs/design.md)
and its [keyboard guide](https://github.com/Koimsurai/Arke/blob/main/docs/keyboard.md).

Windows NTFS offers a different optimization opportunity: [WinRust rs-du](https://github.com/HuhDept/WinRust/blob/main/plugins/rs-du/README.md)
reports direct MFT inventory access and parent aggregation. That is not a
portable directory walk, and its documented raw MFT access requires elevated
permissions. Its benchmark is an upstream report, not a Pira result.
Sparse/compressed streams, reparse points, hard links, alternate data streams,
access boundaries and file changes complicate accounting; see the upstream
[sparse/compressed size issue](https://github.com/HuhDept/WinRust/issues/1570).
A future optional, read-only Windows fast path must prove equal coverage and
size semantics on disposable NTFS fixtures, with a normal unprivileged walk
as fallback. Linux/macOS retain their native, permission-respecting walk;
no service installation, drive setting changes or whole-app elevation are
implied. No such MFT speed claim is made for this alpha.
