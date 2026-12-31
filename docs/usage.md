# Pira user guide

[Back to Pira](../README.md) · [Platform support](platform-support.md)

Use the desktop or CLI on a small sample folder before working with real files.

## Try the alpha

The [README](../README.md#install-or-update) lists the current one-command Alpha.4 installers for Linux x86-64, macOS Intel/Apple Silicon, and Windows x64. They install per user without sudo or a package manager, verify the pinned release metadata and archive, and can update or roll back. To build the desktop from source instead, follow the [desktop build prerequisites](build-from-source.md), then run the commands below. If reviewing an unmerged change, use that reviewed checkout instead:

```sh
git clone https://github.com/sudosz/pira.git
cd pira
cargo run --locked -p pira-desktop
```

Choose **Try sample** to explore without scanning your files, or **Scan a folder** and start with a small folder. If you already know which folder to scan, append `-- /path/to/folder` to the command. You can also use **Files**, **Health**, **Catalog**, and **Backups** without first scanning a folder. **Skip intro** hides the welcome card, not the sample. Open the offline guide any time with **Help** or **F1**.

In indexed **Files**:

- Browse folders or turn on **Include subfolders** to search across indexed descendants without rescanning. **Back** and **Forward** return to visited scopes; **Up** opens the parent.
- Search by name or path, filter by category, click a column heading to cycle ascending, descending and original order, or use **ⓘ** to open **Properties** for sizes, modification time and the copyable path. Folder Properties shows indexed contents and, when readable, permissions and volume usage.
- Click a file name to toggle its selection, or Shift-click for a range. The checkbox beside Name selects all files in the current results, including rows outside the viewport; click again to clear. A dash indicates a partial selection. Individual selection boxes appear only while a selection is active. Folders remain navigation targets, not recursive selections. Changing the filter, folder or order clears selection. The address bar, search and column headings stay visible as the list scrolls.
- Right-click or open **⋮** for available actions. On Linux, the single-file Trash action first opens a review; selection alone never changes anything.

**Storage composition** groups indexed logical bytes by file type using
filename hints, without opening content. It includes AI model formats
(GGUF, safetensors, ONNX), compiled files (libraries such as DLL, SO and dylib,
Rust artifacts and WebAssembly), fonts, databases and data records
(SQLite, DB, JSONL, Parquet and related formats), and disk images
(such as ISO, VHDX, VMDK and QCOW2), alongside the existing categories.
A bounded numeric version suffix such as `libfoo.so.1.2` is also recognized.
Ambiguous names such as `.pt`, `.pth`, `.ckpt`, `.obj`, `.bin`,
`.img` and extensionless files stay **Other** unless an explicit user rule
is applied to a catalog. These are format hints, not evidence of valid
contents, app ownership, or safe deletion. **Space by purpose** is a separate
location-based view; **Cleanup** independently checks its usual review rules.
Each file contributes to exactly one file-type category. Scan coverage,
allocation, permissions and cleanup authorization are unchanged.

**Compare** checks paths and sizes across two folders without changing either. In the sidebar, choose **Light**, **Dark**, or **System**, and set **Reduce motion** separately. System follows the desktop preference where the platform reports one without changing that preference.

While scanning, the main view shows live files found, folders visited, logical bytes and read issues instead of an empty results area. The activity indicates the actual worker stage: metadata reading, inventory preparation, purpose/cleanup analysis, or indexed folder-map preparation. It uses sampled progress, not a second walk, guessed completion percentage or ETA; the amount of unvisited work is unknown. **Stop scan** requests cancellation during metadata reading, and the final result reports actual coverage. If you navigate to an independent section while scanning, the same activity moves to a compact footer. Turn on **Reduce motion** to keep the state and counts without the moving indicator.

When a scan reports read issues, select the partial scan status or **View details** to open the **Scan details** dialog without changing your current section or scroll position. Close it or press Esc to return to the status control. Issues are grouped by the reported cause, such as missing read permission or a path that changed during the scan. Each group shows its total and up to 32 example paths; use **Copy path** for an available exact path. **Copy summary** copies only aggregate counts, indexed logical bytes, and the scan stop/limit status, without source paths or raw error text. Unvisited descendants cannot be counted individually. A rescan replaces these results; Pira does not change file permissions. Ranked folders show their percentage of the entire scan's indexed logical bytes (not drive capacity or necessarily reclaimable space), including when you drill into a folder. A partial scan's percentages describe only the indexed data.

In Overview, **Space by purpose** shows where the indexed files appear to belong, separately from categories such as images or documents. Known local system, app, app-data, cache, personal and Trash locations and positively matched developer-artifact hints can contribute to the breakdown. The documented default Cargo home and (on Linux) Rustup and nvm toolchain locations are listed as **Developer tool data**, not disposable build artifacts. The precise roles available depend on the platform and selected scan. Unsupported locations stay unmeasured. Existing cleanup protection rules distinguish **Browser-named locations**, **Version control locations**, and **Other protected locations** (such as SSH, recovery, and unanchored Trash paths); these are name-based hints, not validated ownership. Files without a matching role remain **Other / unclassified**. When **Developer artifacts** or **Cache locations** contain existing cleanup suggestions, **Review** opens only those exact suggestions in Cleanup. The category size is not a cleanup estimate, and other files in the category are not selected. Show all suggestions clears the purpose filter. Choose **Other / unclassified** to open the exact captured file membership in Files; clear the purpose filter to return to all indexed files. The drilldown respects search, category, folder and sort controls without rescanning. Folder sizes still describe all indexed files in those folders, not just unclassified files. Each indexed file path contributes its logical size once; shared extents or hard links may still occupy less physical space. This is a read-only estimate of the indexed inventory, not app ownership, disk capacity, or permission to clean. Stopped scans do not calculate the breakdown, and other incomplete scans show limited coverage.

Use **Go to** (Ctrl+K, or ⌘K on macOS) to search workspace sections by name or keywords. For example, both `SMART` and `سلامت دیسک` find **Health**. Move with ↑/↓, press Enter to open a section, or Esc to return to what you were doing.

### What works today

| Desktop | Command line |
| --- | --- |
| Folder scan, storage totals and a ranked folder-size map | Scan, duplicate candidates, byte review on Linux and cleanup preview |
| Searchable and sortable file results with read-only details | Metadata snapshots and diffs, verified copy to a new destination |
| Duplicate candidate groups, Linux byte review and folder comparison | Optional restic backup/restore and pinned, read-only SFTP listing |
| Light, dark and system appearance with reduced motion; Linux desktop app descriptors and package inventory | Linux package inventory, limited copy-new sync and Cargo quarantine |

**Health** reports filesystem capacity separately from disk condition. **Read space** reads the filesystem containing your scanned folder. **Choose folder for space** reads a different folder's filesystem without replacing the current scan or recursively reading any files. Capacity is available for selected folders on Linux and macOS and local drive paths on Windows; account quotas can affect Windows totals. On Linux and macOS, the same volume query can also report available filesystem file entries (inodes). If the filesystem reports no available entries, creating new files may fail even with free bytes; unknown or inconsistent counts are shown as unavailable, never as exhaustion. On Linux the drive list reads metadata, not SMART. Select the disk’s health-check button for a one-time read. Other disks keep their last readings until you leave Health or rescan the disk list. This can wake an NVMe drive; Linux may ask for permission. SATA keeps its standby guard. You can separately start live NVMe updates while Health is open: Pira can ask Linux for access when you start, then pauses rather than showing repeated prompts if access stops. Pira does not elevate the desktop app. Without a fresh report, it can show a recent UDisks report with its age, a temperature-only reading, or an unavailable state. Estimated rated endurance is not a failure prediction. For optional local sharing, see [status integrations](status-integrations.md).

On Linux, choose **Tools → List desktop apps** to explicitly read direct `.desktop` application descriptors from the [XDG data directories](https://specifications.freedesktop.org/basedir/latest/). The list is a snapshot of metadata, not a complete inventory of installed programs. Search app names or IDs. The main list hides entries marked Hidden or NoDisplay; Show all descriptors restores those records, including duplicate IDs and their source identities. Show metadata sources reveals exact directories and read status. This does not evaluate your desktop’s menu precedence. The query is limited to 16 distinct application folders, 2,048 direct entries, 512 descriptor reads and 64 KiB per descriptor; links, nested folders, non-local or unavailable sources, malformed entries and over-limit data are omitted rather than followed. It uses the [desktop entry metadata format](https://specifications.freedesktop.org/desktop-entry/latest/recognized-keys.html), never resolves or executes launcher commands, measures app files or cache sizes, or changes packages. Named PNG icons are optionally read from fixed direct XDG hicolor application and pixmaps directories (no absolute icon paths, links, SVGs or URLs; bounded lookups, bytes and pixel dimensions). Unavailable artwork uses a neutral placeholder. App size remains unknown. Linux package results are independently searchable by name, version or architecture; the aligned reported-size column appears only when the provider supplies that metadata. Stop or leave Tools to discard the results; refresh explicitly. No inventory is saved.

On Windows, **Tools → List installed programs** reads named installed-program records from the [uninstall registry metadata](https://learn.microsoft.com/en-us/windows/win32/msi/uninstall-registry-key) using the current user's default registry view and non-elevated machine [32-bit and 64-bit views](https://learn.microsoft.com/en-us/windows/win32/winprog64/accessing-an-alternate-registry-view). It attempts at most 1,024 immediate records per source, with a fixed 4 KiB value buffer. Only DisplayName, DisplayVersion, Publisher, EstimatedSize and SystemComponent values are read; every opened registry key also requires an absent [symbolic-link marker](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rrp/d5ce9dcc-1f90-4f5a-b076-cc1d2c9b4195) checked by presence only, never its target data; no installer/uninstall commands, [WMI product enumeration that can trigger integrity checks and repairs](https://learn.microsoft.com/en-us/powershell/scripting/samples/working-with-software-installations), application paths, shell expansion, app-file reads or registry writes. Identity is the exact source view plus key name; views may overlap and records may repeat. Installer-reported sizes use the [Windows Installer size convention](https://learn.microsoft.com/en-us/windows/win32/msi/arpsize) in KiB, converted to bytes for display, not measured storage. Missing or malformed sizes remain unknown. Store packages and portable apps may be absent. Stop or leave Tools to discard the results; refresh explicitly. A disposable Windows runner has verified these registry reads and the explicit desktop Apps flow.

On macOS, **Tools → List desktop apps** is an experimental, explicit shallow listing of visible .app directories in /Applications, /System/Applications, and the current user’s Applications folder. It refuses symlinked ancestors, does not open app bundles (including Info.plist) or nested directories, and reports unavailable, changed, or bounded sources separately. These are observed folder names, not verified installed applications; versions, identifiers, localized names, and size remain unknown. No launch or uninstall is offered. Stop or leave Tools to discard the list. Synthetic provider tests and a Linux GPUI type-check passed; the macOS native build and UI remain unverified.

On Linux, open **Tools → List installed packages** to read the dpkg or pacman inventory. After a pacman list loads, **Review orphan candidates** shows which packages pacman flags; it never removes them. Missing package sizes are labeled rather than counted as zero.

Pira is an early alpha. The desktop is tested on Linux; check [platform support](platform-support.md) for exact build and packaging evidence. Overview offers **Rings** for up to three indexed levels and **Treemap** for a compact view of the current folder. A rectangle’s area represents indexed logical bytes, not physical allocation. Click a folder segment or tile, or use the keyboard to select and open it, to drill in without rescanning. Use the breadcrumb or Chart Up to go back. Expand **All indexed subfolders** to open a child too small for its own chart segment. Choose **View files here** for the current folder, or select a ranked row to jump straight to Files. **File size distribution** summarizes the whole captured scan in five disjoint logical-size bands, including empty files. Select a populated range to open the exact indexed files in Files; this starts with the whole index and clears the previous path, name and category filters. Narrow the result further with search/category or folder navigation, or clear the visible Size filter to restore all sizes. Sorting keeps the selected range. The bars use indexed logical bytes, not allocation or reclaimable size; partial scans include only captured results. The chart is prepared alongside the folder index and never rescans the disk. Files normally shows scan results. Its **Modified** column shows the indexed UTC date with full time in the tooltip; sort newest or oldest without reopening files. Unknown timestamps sort last in either direction. The Type column sorts actual filename extensions (case-insensitively, rather than by Category), with folders grouped above files. A dash means no extension. The name column flexes at compact widths so the five indexed sort controls stay available. On Linux, **Browse live** (or **Browse without scanning** before any scan) opens one explicitly chosen directory tree in a separate read-only view. It lists up to 256 direct entries per page, including empty folders, and does not follow links or cross into nested mounts. **Next page** explicitly reads the next page from the same directory stream. **Refresh from start** restarts pagination. Names are sorted within each loaded page, not globally; a detected change invalidates the continuation. Open a subfolder or copy an exact path directly from its row without reading file contents. Use **Ctrl+F** to filter the names already loaded, **Name A–Z / Z–A** to reverse their order while keeping folders first, and **Hide dotfiles / Show dotfiles** to change visibility. Filtering only searches the currently loaded page; a limited page explicitly says more entries exist. Opening a different folder clears the text filter, while Refresh keeps it. The live view does not load file sizes or categories. **Back** and **Forward** revisit successfully opened folders within the chosen root; **Up** opens the parent, stopping at that root. Use Alt+Left, Alt+Right, or Alt+Up on Linux. **Refresh** reloads the visible directory without adding a history entry; return to indexed Files to rescan. Indexed folder navigation shows branches with indexed files; it does not show empty folders or prove that an unindexed location is empty. Wider cleanup execution and signed installers are separate milestones.

Cleanup suggestions explain the match for each file, not for the folder containing
it. They do not authorize deletion. If you stop a scan, the partial file results
remain available, but Pira does not prepare Cleanup suggestions from that scan.

On Linux, open **Show path → Inspect space used** on a Cleanup suggestion
to compare its current logical size with filesystem-reported allocation. It
reads metadata only and may be unavailable on some filesystems. It does not
estimate free space gained: other names, shared blocks and snapshots can retain
data, and same-volume Trash does not free it.

### Inspect, reveal, or remove a large file

Open **⋮** on an Overview **Largest files** row to open the same **Properties**
dialog used in Files, copy the exact path when representable as text, or show the
file in your system file manager. On Linux, **Preview text** reads a supported
small UTF-8 file only after you request it. Preview does not run markup or open
an external app. Overview keeps the partial-scan warning visible in its status bar. Select it
to open the grouped Scan details dialog, expand a group, or copy the exact
reported path when it is representable as text. The scanner retains at most
32 path samples per cause and reports how many additional issues have no retained
path. Folder sizes show their percentage of the entire indexed logical scan,
even when drilling into a subfolder; unknown or unreadable bytes are not counted.

On Linux, **Review move to Trash…** checks one selected file before offering a
separate confirmation. It requires a supported local file and an existing
private Home Trash on the same filesystem. Moving to Trash does not free disk
space until the trash is emptied. **Delete permanently…**, also reachable with
**Shift** while choosing the Trash action, always opens a separate review:
check the exact path, type the displayed phrase and confirm. It never becomes
a fallback for an unsupported Trash move. Pira checks a private, recoverable
staging location before final removal; this is permanent file removal, not
secure wiping. If Pira reports uncertainty, inspect the provided recovery
location rather than retrying. On Linux, run
`pira inspect-permanent-delete /absolute/path/to/intent.json` with that exact
journal to check whether the staged name is present and whether the original
name is occupied. A matching device, inode and size do not prove the bytes
are unchanged; a missing payload does not prove it was erased. Inspection
does not restore files or resume deletion. Rescan to refresh the Overview
after a move.

### Copy selected files without overwriting

Open **Transfer…** from Overview or start `pira-desktop --transfer` for a
separate window. Use **Add files** and **Add folders** under **Source** to
build one selection, then **Choose destination**. Choose **Review copy** before
**Copy & verify**. Reviewed folders keep their hierarchy, including empty
folders. Pira does not merge existing folders; if you cancel, folders already
created may remain. In a multi-file copy, **Pause after file** waits for
the current file attempt to finish, including verification if it succeeds.
**Resume** continues with the next file; **Cancel** also works while paused.
A pause keeps the current job open, not a byte offset you can reopen later.
Opening the window never starts a copy. Optional Linux
file-manager actions pass selected paths into that
same review flow; they do not replace your file manager’s usual Copy/Paste.

In the CLI, start with a read-only preview for an existing destination directory:

```sh
pira copy-files /destination /source/first.txt /other/second.txt
```

Review the exact source and destination pairs, sizes, and any occupied names.
To copy, repeat the same command with `--approve` and the printed token. Each
file is staged on the destination filesystem, synced, and read back for BLAKE3
verification before publishing without overwriting. An error or occupied
destination does not overwrite any file or stop other eligible files. The
JSON reports each outcome in input order; an incomplete job exits nonzero.

Use trusted local directories. The CLI path above takes explicit files only;
the desktop review can include up to 256 files and 256 folders, up to 32 levels
deep. Pira does not follow symlinks, move source data, or resume a partial file
across restarts. Metadata and hardware durability are not verified by the
content hash.

To keep a selection for later, export only its paths to a private file. These
shell examples require absolute paths and refuse to replace an existing plan:

```sh
(umask 077; set -C; pira transfer-plan /destination /source/first.txt /other/second.txt > transfer.json)
pira transfer-review < transfer.json
pira transfer-review --approve TOKEN_FROM_FRESH_REVIEW < transfer.json
```

In the desktop Transfer window, **Save plan** stores the current file and
folder selection and destination in a new file. **Open plan** replaces the
current selection without reading or copying its contents. Select **Review copy**
before starting a copy. Plans expose local paths; keep them private.

The plan includes exact filenames but no approval, contents or history. Pira
rechecks the original paths every time; existing destinations are skipped, not
counted as completed. This restarts reviewed files from the beginning, not at a
saved byte offset. Plans are not intended for use across platforms or machines.

On Linux, open an indexed `.zip` file’s **Properties → Inspect ZIP metadata** to browse the same bounded metadata in pages without opening any member. A fresh scan metadata guard is required and rechecked on the pinned descriptor before reading; this is not a content identity proof. Close or leave Properties to discard pending or displayed results. On Linux, `pira archive-inspect path/to/archive.zip` explicitly lists bounded ZIP32 central-directory metadata as JSON. It reads only the declared central directory and final end record, using a pinned regular file on a supported local filesystem with links refused and no atime update. The current scope is single-disk ZIP32, no archive comment, ZIP64, masked directory, prepended data (as declared by offsets), or trailing records; at most 4 MiB of central metadata, 4,096 members, and 1,024 bytes per name. Unsupported or inconsistent formats return an error, not an empty success. A real empty archive can return zero members. The [ZIP file format](https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT) defines the metadata fields used. Declared sizes/ratio, numeric method, encryption flag, type hints and name concerns are reported; names with unknown encoding or unsafe display controls are represented as raw hex. Traversal, absolute/unsafe paths, links, special or unknown types, alternative extra metadata, duplicate/portable name collisions and possible range/prefix conflicts are flagged, never rewritten. Local headers and member content are not checked; reported sizes, layout, encryption and membership are unverified. No payload decompression, password prompt, extraction, execution or overwrite is available, even for rows without concerns. Windows/macOS pinned archive inspection is not implemented yet.

On Linux, an indexed regular file’s **Properties → Calculate SHA-256** or **Calculate BLAKE3** explicitly hashes its current bytes with an 8 GiB limit. A fresh scan metadata guard must still match the pinned single-link UTF-8 local file before any content read. The selected member cannot cross a mount boundary or follow links, and access time is not changed. Stop or close Properties to cancel between read chunks; partial or stale results are discarded. **Copy checksum** copies the exact 64-digit digest without writing any sidecar. This is not historic scan content identity, a signature or a durability guarantee. Indexed checksum is not yet available on Windows or macOS.

To check a single local file, run `pira checksum path/to/file` for SHA-256 or
add `--algorithm blake3`. With `--expect DIGEST` (64 hexadecimal digits), Pira
prints a JSON comparison and exits nonzero if the digests differ. This reads
the selected file without creating sidecars; it does not authenticate the
source of a digest.

### Verify one ZIP member without extraction (Linux)

In the Linux desktop, scan the folder, open a ZIP file's **Properties** and
select **Inspect ZIP metadata**. Eligible rows in a clean archive offer
**Review member CRC32**. Review the exact member and expected CRC32 and
length before choosing **Verify selected member**. Cancel the review or stop
an active check without retaining its result. Switching members, pages,
Properties tabs or closing the inspector discards pending results. The
archive must still match the fresh scan metadata on both steps.

For the CLI, first inspect the ZIP metadata to identify a zero-based member index. Review
the selected member and its exact local header and range before reading its
payload:

~~~sh
pira archive-inspect ./archive.zip
pira archive-verify ./archive.zip --member 0
pira archive-verify ./archive.zip --member 0 --approve APPROVAL_FROM_REVIEW
~~~

The review reads bounded central metadata and local headers, not member
payloads. The approval binds the selected index, exact metadata, path and
current file descriptor stamp. A changed selection or replacement archive
requires a new review. The approved check reads just the selected member,
streams stored or raw Deflate data and compares declared CRC32 and
uncompressed length. It caps compressed input at 64 MiB and uncompressed
output at 128 MiB and refuses trailing Deflate input, unexpected sizes or
ambiguous archive structure. The strict verifier refuses extra metadata,
comments, descriptors, encrypted/ZIP64 records, links, unknown or unsafe
names, and noncontiguous or overlapping local extents. CRC32 is not a signature
or a cryptographic integrity proof; this does not verify other members or
authorize extraction. No files are written.

### Check a set of files against a manifest (Linux)

Create a versioned JSON checksum manifest for 1–64 explicitly named files,
relative to one selected folder. It reads at most 8 GiB of logical data, never
recurses, follows links or crosses a mount, and does not write any member.
Keep the manifest private and outside the selected folder; names and digests
are included. With an unsupported filesystem or a file that cannot be safely
read without changing its access time, Pira refuses rather than elevating.
Today's implementation accepts singly linked regular files and strict UTF-8
relative paths; ambiguous portable names are rejected.

```sh
(umask 077; set -C; pira checksum-manifest create /path/to/folder report.txt images/photo.png > checksums.json)
pira checksum-manifest review /path/to/folder < checksums.json
pira checksum-manifest verify /path/to/folder --approve TOKEN_FROM_REVIEW < checksums.json
```

Add `--algorithm blake3` to Create for BLAKE3 instead of SHA-256. Review
validates the bounded input and displays exact paths, sizes and a token tied
to the selected directory identity and manifest, without opening members.
Verify needs the same manifest and root. A changed top-level directory
requires a fresh review. It reports digest or size mismatch, missing or
unavailable members, and exits nonzero if any member fails. A size mismatch
does not read the larger or smaller file. Cancellation or a file identity
change interrupts the verification without publishing a success verdict.
Checksums are not signatures, backups, or a simultaneous filesystem snapshot.
This is an explicit Linux CLI workflow; no GUI, periodic hashing, repair, or
automatic action is enabled.

On Linux, choose **Save private report…** after a copy attempt returns to
record which files were verified, skipped, failed or cancelled. The report
contains exact paths and verified BLAKE3 digests, so keep it private. Inspect it
with `pira transfer-report REPORT`; this opens no paths listed inside. Add
`--verify-index N --destination PATH` to recheck one explicitly chosen exact
destination. The report is not a resume plan, a crash log, or proof of the
destination's current identity.

In the Transfer window, choose **Verify only** to compare two existing files
without copying. Choose each file separately, then select **Verify files**.
This is a content check, not a copy or a move.

The same read-only check is available in the CLI:

```sh
pira verify-files /source/first.txt /destination/first.txt
```

A match exits successfully; a difference prints `"matches": false` and exits
with status 1. Invalid inputs or changes detected during reading return an
error rather than a match. The command checks length and BLAKE3 contents,
not permissions or physical durability. It does not write file contents;
the operating system may update access timestamps on read.

### Move an individual file on Linux

`pira move-file /private/source/file.txt /private/destination` reviews a move
without changing either folder. Review the paths, then repeat with
`--approve TOKEN` to perform one atomic no-overwrite rename. Both folders must
be private to your account and on the same supported local filesystem. Pira
does not fall back to copying and deleting the original. This command is not
a batch move.

On Linux, **Transfer → Cut** offers the receipt-backed version for a single
file. Select a file and destination, review the exact paths, then choose
**Move file**. To put the file back, use **Review undo** and confirm the
reverse paths. This mode is not available on Windows or macOS and does not
move folders or copy across filesystems. The receipt persists on disk;
use the CLI receipt command if you close the transfer window.

For a recoverable move of one owned regular file up to 16 MiB with no extra
links, add `--with-receipt` to both the review and the approved move. Pira
writes a private journal in the source folder only after approval. Inspect or
undo using the exact two folders and the receipt ID:

```sh
pira move-receipt /private/source /private/destination RECEIPT
pira move-receipt /private/source /private/destination RECEIPT --undo UNDO_APPROVAL
```

Inspecting makes no changes. Undo needs fresh approval, an unchanged matching
payload, and a free original name. An interrupted move or undo can leave an
unconfirmed receipt; Pira does not infer completion or automatically roll
back. Use trusted, owner-only folders; do not modify these names concurrently
with a move. The operation locks out other Pira moves, not arbitrary programs
running as your account. Hidden folders and recovery stores are excluded.
Keep the journal and original folders in place.

### Back up and restore locally

Open **Backups**, choose an existing local restic repository and its private password
file, then select **List snapshots**. On Linux, select a snapshot, enter the full
path to a new folder inside an existing owned parent without links or shared-write
permissions, and review the exact snapshot ID and destination before restoring.
Pira pins the reviewed repository and destination parent, creates the target
exclusively, and holds it open while restic restores and verifies. On Windows and
macOS, restore execution is unavailable until equivalent safe pinning is supported;
snapshot browsing remains available. Pira needs a trusted restic executable on your
PATH. It does not save the password-file path in settings or start background backups.

Choose **Browse snapshot** on an existing snapshot row to read the metadata of
its root directory. Open only listed folders, go back or up, or refresh a folder.
Each request lists one folder, with a maximum of 4,096 entries; pages do not
reread the repository. Files and links are not opened. This is not recovery
verification, file preview or restore authorization. Return to the existing
snapshot list without changing its selection or starting a new scan.

To save a snapshot, select **New backup**, choose a source folder and review the
source and repository before confirming. It stays on the source filesystem.
If restic saves a partial snapshot because it could not read some items, Pira
reports it as incomplete. Fix the access issue and make a new backup before
relying on it as a full copy.

Listing a snapshot does not verify its contents. **Restore verified** means restic
checked the restored files against that snapshot; it does not mean the original
backup included unreadable source files. If a restore fails after writing begins,
inspect the unverified folder and use a new destination for a retry. If a folder
changes during preparation, an empty private `.pira-restore-*` staging directory
may remain; Pira does not remove a changed path automatically. Repository
initialization remains a CLI operation. Choose **Check repository** to review
the current selection and explicitly verify the stored repository data. Restic
may create a temporary lock. Larger checks may hit the two-minute desktop
limit; use the CLI for longer checks.

In **Backups**, choose **Retention preview** and compare keeping the latest 1, 3,
or 7 snapshots per host and source-path group. Open **View group details** to
inspect the full source set and see which snapshots would be kept or are older
candidates. Use **Copy source path** or **Copy snapshot ID** for the exact value.
The same preview is available with
`pira backup --repository REPO --password-file FILE retention-preview --keep-last 3`.
It is a read-only preview: Pira does not schedule, forget,
or prune snapshots. The keep list is based on snapshot order, not recoverability:
a newer snapshot can be incomplete. Keep a known-good backup until you verify
that the newer one restores everything you need. Run the preview when the
repository is idle so its view is current.

For a layered policy, add `--keep-daily 7 --keep-weekly 4 --keep-monthly 12`.
The preview keeps the newest snapshots required by any selected rule. It only
counts calendar periods with snapshots, using restic's calendar rules; a snapshot
is not marked for removal just because it falls outside the daily window.

**Schedule preview** helps plan a repeating backup rather than activating it.
It shows the chosen days in plain language and the next planned run.

In **Backups**, select **Schedule preview** and enter a time, fixed UTC offset,
and weekdays to see seven future runs in both local time and UTC. This does not
require a repository and does not start a backup or configure a timer. For the
same daily preview in the CLI, run
`pira backup-schedule-preview --at 02:00 --utc-offset +03:30`. This is a
calendar preview only. It does not need a repository or password, configure
a scheduler, or start a backup. The offset is fixed and does not follow
daylight-saving changes. For selected local weekdays, add
`--weekdays mon,wed,fri`; leaving it out keeps the daily preview.

On Linux, choose **Check existing timer** (or `pira backup-schedule-status`) to explicitly observe the current user's two fixed names, `pira-local-backup.timer` and `pira-local-backup.service`. The query uses [systemd manager introspection](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.systemd1.html) via bounded, non-interactive local [busctl](https://www.freedesktop.org/software/systemd/man/latest/busctl.html) calls. It queries installed-file enablement and already loaded runtime states separately, with automatic service activation disabled. No unit is loaded, started, enabled, disabled, edited, or installed. Neither a repository, password file, source, draft nor timer contents are opened. Not reported or unavailable is not proof of inactive, disabled or absent. An active timer with this name is not evidence that it matches the draft or that backups succeed; refresh explicitly. Leaving Schedule preview discards its displayed observation. The CLI prints JSON and exits nonzero for unavailable or invalid responses.

On Linux, the calendar panel also includes **Linux user-unit draft**. Select the
repository and its private password-file reference in Backups, enter a stable
installed Pira CLI path and a source folder, then preview the dates. **Review
Linux units** explicitly reads only the repository directory identity and its
bounded config to capture a required runtime fingerprint. It does not open the
source or password file, run restic, or configure systemd. The service, timer,
and JSON are shown with exact copy actions; the JSON can be saved manually as a
private plan. The plan includes paths and fingerprint, never password contents.
Editing any schedule field invalidates the unit review. The copied draft is not
an installed, enabled, or successful timer, and does not check active systemd
state. Removable or replaceable mounts are unsupported. Review both unit texts,
stable executable/source/password paths and the limits below before manually
configuring a timer.

Before creating a snapshot, use
`pira backup --repository REPO --password-file FILE preview-create SOURCE`
to check the selected paths without starting restic. The preview shows the
exact resolved source and repository, rejects overlapping locations, and
looks for a regular repository config file without reading it. It does not
open the password file, walk the source, verify the repository, or authorize
a future backup.

On Linux, before restoring from the CLI, review the destination:
`pira backup --repository REPO --password-file FILE preview-restore SNAPSHOT_ID NEW_FOLDER`.
Use the full ID from `backup … list` and a new folder under an existing owned parent without links or shared-write permissions.
The preview resolves the destination and rejects existing folders, files, and
links. It only checks metadata: no folder is created, restic is not started,
and it does not verify that the snapshot exists or that your account can write
to the parent. It does not reserve the destination. Use the separate
`restore SNAPSHOT_ID NEW_FOLDER` command when ready. Use a trusted local parent
directory; restore creates a new folder and refuses if that name is already in use. Restore is unavailable on Windows and macOS; snapshot browsing remains available.

For a manual Linux backup, read the selected repository’s fingerprint first:

```sh
pira backup-fingerprint --repository /home/alex/backups/restic
pira backup --repository /home/alex/backups/restic \
  --password-file /home/alex/keys/restic-pass create /home/alex/documents \
  --expect-repository-fingerprint '<fingerprint from the first command>'
```

The fingerprint ties the encrypted restic config to that directory. The guarded
backup refuses a changed or linked repository and keeps an open handle to the
reviewed directory while restic runs instead of reopening its original path.
Review again after moving the repository or changing mounts. Only use a trusted
local repository: this is not a sandbox for linked or changed entries inside it.
The guard does not pin the source drive, support unattended removable backups,
or verify recoverability.

On Linux, `backup-schedule-systemd` prepares a matching systemd **user**
service and timer as JSON, with the text of each file:

```sh
pira backup-schedule-systemd --pira /usr/local/bin/pira \
  --source /home/alex/documents --repository /home/alex/backups/restic \
  --password-file /home/alex/keys/restic-pass \
  --at 02:00 --utc-offset +03:30 --weekdays mon,wed,fri \
  --expect-repository-fingerprint '<fingerprint from the first command>'
```

Review both files before manually installing or enabling either. The draft
requires that fingerprint when Pira runs the backup, not when rendering the files.
If you omit the option, the generated service does not guard the repository.
**Do not use these drafts with removable or replaceable mounts:** even the
guarded draft does not verify the source or password file identity. This command
opens no source, repository or password file, writes no files, and starts no job.
The draft invokes only a local backup: no initialization, retention,
deletion, retries, wake-from-sleep request, or replay after timer inactivity.
It does not follow daylight-saving changes. The service checks a two-minute
window from the scheduled local time before invoking backup, including after
resume. A later wake is skipped, not a successful backup. A wake within the
window can still start a backup. This check is not a lock or proof that a
snapshot was created or tested. Use trusted installed Pira and restic
binaries and stable source, repository and password paths. The draft rejects
an executable path that overlaps the repository path; it does not resolve
aliases or verify the binary identity. Check the user
service result after the first manually approved run; the draft discards
backup output rather than sending file paths to the service journal.


### Add an SSH server

In **Remote**, choose **+ Add server** and enter the host and SSH username.
Use a DNS name, an IPv4 address, or a plain or bracketed IPv6 address in the host field.
Enter the port separately; it defaults to 22. Select a `known_hosts` file containing a host key
you have independently verified. **Review server** stays offline; only
**Connect and list** contacts the server. Direct connections use your running
SSH agent, are session-only, and list files without writing to the server.
**Back** and **Forward** revisit successful folder listings within the reviewed scope. A failed request leaves the previous folder and list visible. Use **Import rclone profile** for existing SFTP profiles and saved bookmarks.

### CLI quick start

The CLI does not require GPUI or a graphical session. From the source checkout
above, try a scan without installing the command:

```sh
cargo run --locked -p pira-cli -- scan /path/to/folder
```

To make the following examples available as the `pira` command, install the
CLI from that same checkout into your normal user's Cargo bin directory:

```sh
cargo install --locked --path apps/cli
pira scan /path/to/folder
pira duplicates /path/to/folder
pira clean /path/to/folder --dry-run
pira compare /path/to/first /path/to/second
pira compare /path/to/first /path/to/second --summary
pira compare /path/to/first /path/to/second --exclude cache --exclude build --scope-report
```

Compare lists paths from both complete inventories. The desktop summary and optional path-free CLI summary show counts and logical bytes for first-only, second-only, different-size and same-size-unverified paths. Select any status card to filter the table without rescanning. Its totals stay tied to the complete comparison, and selecting it again or choosing Show all paths restores every row and preserves the current sort. Matching sizes are not a content comparison; no deletions or writes are authorized. An incomplete inventory fails instead of implying files are missing. The summary still builds the same two inventories. Compare indexes regular file paths only: symbolic links, special files and empty directories are not comparison rows, and nested filesystems are not traversed. The optional CLI `--exclude` accepts up to 64 exact root-relative paths (no globs), applied symmetrically. A directory is pruned without visiting its descendants; a regular file at the same path on either side is excluded from results. Matching is lexical and case-sensitive. Any other metadata read error or incomplete inventory still refuses comparison. In the desktop Compare view, choose **Exclude paths**, add exact relative paths to the staged list, then **Apply and compare** to rescan both roots. Escape or Cancel keeps the current report unchanged. The list is retained for a rescan of the same pair and cleared when selecting a different root. Counts describe the exact exclusions, not the contents of skipped folders. Use `--scope-report` instead of `--summary` to include the exact scoped counts of skipped links, excluded directories and excluded regular-file paths per side without disclosing path names. The legacy rows and summary formats remain unchanged.

On Linux, duplicate discovery reads regular local files within the selected
filesystem without updating their access times. If it cannot make that read,
Pira reports partial coverage instead of silently opting into a less restricted
read. Multiple names for one inode count as one candidate. Matching
fingerprints do not authorize deletion.

Use `pira scan /path/to/folder --exclude-dir cache --exclude-dir projects/build` to skip exact subtrees relative to the scan root. The JSON reports how many directories were excluded; totals cover the remaining scope. It stays on the root filesystem unless you deliberately pass `--cross-filesystems`.

Use `pira scan /path/to/folder --summary` if only logical totals, categories and coverage are needed. It uses the same bounded walk without retaining the inventory, and reports allocated bytes as unknown (not zero); hard-linked names contribute to logical totals. Use the normal scan for per-file rows and allocation estimates. To share diagnostics, use `pira scan /path/to/folder --share-summary` instead. This versioned JSON emits logical totals, category bytes, grouped error counts, scan limits and traversal settings, but omits the root, filenames, exclusion paths and raw error strings. Counts may still be sensitive; inspect the output before sharing. No upload or file write is performed by Pira. The legacy `--summary` output is unchanged.

Run `pira --help` for all commands. See [optional tools and safety](optional-tools.md) before configuring a backup, connecting a remote, or applying a file operation.

`pira smart-devices` lists Linux SATA and NVMe SMART candidates using only
kernel topology and node metadata. It does not open or wake devices and a listed
candidate may still be unavailable to the current user.

An optional Linux-only `pira smart /dev/sdX` command reads a directly attached SATA disk's reported SMART facts using a system-installed smartctl, without privilege escalation, polling or self-tests. It requests smartctl's standby guard; hardware no-wake behavior has not been verified across controllers. USB bridges, SAS, RAID and virtual disks are not supported by this provider. Querying an NVMe controller (`/dev/nvmeN`) requires the explicit `--allow-wake` flag; an NVMe query can wake the controller. These are device-reported facts, not a guarantee of health or remaining lifetime.

### List a Windows volume root (experimental CLI only)

Request one local fixed NTFS volume root explicitly. In PowerShell, for example:

~~~powershell
pira live-volume-root D:\
~~~

The JSON returns up to 256 directory-record names as exact UTF-16 code units,
with file/directory/inert hints, a truncation flag and explicitly unsupported
traversal. Pira opens one verified volume GUID **directory** handle, not the
raw disk or volume device. It accepts only an ordinary literal drive root
and refuses ambiguous mappings, SUBST, network paths, removable media,
non-NTFS volumes, reparse/provider roots and access failures. No child is
opened, no file content is read, and Pira does not request writes or elevation.
A live directory is not an atomic snapshot; Windows may manage access metadata
independently. This experimental boundary passed an actual fixed NTFS root listing on a
disposable Windows CI runner; it is not the desktop Live Files browser.
Other volumes and real user systems remain unverified.

### Browse a remote folder

In **Remote**, open **+ Add server**. Enter a hostname or IP and your SSH
username, then choose a local `known_hosts` file containing a key you verified
independently. Direct connections use your running SSH agent. Open **Advanced**
for a non-default port or starting folder. Use **Import rclone profile** for
an existing trusted plain config, or start with
`pira-desktop --remote CONFIG KNOWN_HOSTS`. On Unix the imported config must
be owner-only and the host keys file must not be group- or world-writable.
Windows ACLs are not validated. Both files must be regular, not symlinks.

Review is offline. Check the host, account, port and folder, then choose
**Connect and list** when ready. Each open, parent or refresh reads one
directory through rclone on PATH (tested with 1.76.0). The browser will not
navigate above the reviewed folder; the server account, not Pira, enforces
filesystem confinement. Lists over 8 MiB or 4,096 entries are refused rather
than displayed as complete. **Filter this folder** searches the names already
shown in memory without contacting the server. Refresh keeps the filter;
opening another folder clears it.

Before connecting, optionally name the reviewed server and choose **Save
bookmark**. Pira saves the starting folder, a reference to the host keys file,
a trust fingerprint, and either the direct address and username or a reference
to the imported profile. It does not copy credentials or host keys.
**Load bookmarks** and **Review saved host** do not connect. Changed server
identity or key files require independent verification and a fresh bookmark.
Bookmarks use owner-only storage on Unix; Windows ACLs are not validated.
Pira does not transfer files or modify the remote.

For one file's reported size and modification time, run
`pira remote --config CONFIG inspect-file PROFILE /absolute/file --known-hosts KNOWN_HOSTS`.
The first run is offline. Repeat with its `--approve` value to list only the parent
directory and return the exact matching file entry. It does not open or download the
file. This report does not verify file identity or establish that a transfer is safe.

For aggregate sizes rather than filenames, review one folder with the CLI:

```sh
pira remote --config CONFIG summarize PROFILE /absolute/folder --known-hosts KNOWN_HOSTS
```

This prints the account, endpoint, folder and limits without connecting. Rerun
the same command with `--approve REVIEW_APPROVAL` using the review's approval
value. Changing the account, host-key file, endpoint, path or row limit requires
a new review. Verify host keys independently before approving. On Unix the
config must be private and the pins must not be writable by group or others.

The approved listing counts logical bytes by filename extension, omits
server-reported links, and does not read file contents or descend into child
folders. A complete report covers only the entries and known sizes returned by
the provider at that level, not allocated space or a consistent snapshot.
`--max-entries` (1–4,096) limits the rows included in the result, not the
server's directory listing. When capped, totals cover the included rows only
and are not an estimate of the full folder. A capped, invalid-row or unknown-size report exits
nonzero with `status: partial`; a failed listing or one that exceeds 45 seconds
or 8 MiB returns no totals. Neither a report nor the approval proves remote
path confinement or makes a file safe to delete.

### Byte-check a duplicate group before choosing what to keep

```sh
pira duplicates /path/to/folder
pira duplicate-review /path/to/folder --keeper photos/original.jpg --hash GROUP_HASH photos/copy.jpg
```

Candidate groups are based on a content hash, not verified removal plans.
On Linux, select one keeper and 1–7 candidates from the group. Pass the
group's BLAKE3 hash and exact paths relative to the chosen root. Pira compares
the current bytes against the selected keeper and checks the live file
identities and metadata. It refuses links, mount crossings, and empty files
or files over 128 MiB. The check requires a supported local filesystem and
permission to read without updating file access times.

This only describes the selected live files at review time. It does not
select a keeper for you, authorize deletion, or promise that the files won't
change afterward. Stop other apps writing to these files before reviewing.
In the Linux desktop, open **Duplicates**, compare file content, then open a
candidate group, choose a keeper, and add the files you want to check.
**Add from this page** includes only eligible rows on the current page, up to
the seven-candidate limit. **Clear candidates** keeps the keeper selected.
After a successful check, **Copy check result** copies the point-in-time
JSON report, including checked paths, to your clipboard.

To remove an accidental duplicate on Linux, choose a keeper first, then click
**Move to Trash** on the exact other file. The review shows both paths and
checks that the selected file and keeper still match the original BLAKE3 hash.
Confirm the move only if this is not an intentional backup or reference copy.
Immediately before moving that single file, Pira checks both identities and
their bytes again, and refuses stale reviews, protected paths, links, and
unsupported Trash locations. Known backup, snapshot, reference, browser,
version-control and recovery paths are excluded conservatively. This is not
a proof of backup independence. Existing same-filesystem Home Trash must
be usable. There is no permanent-deletion fallback or automatic selection.
Moving a file to Trash does not free disk space. Rescan afterwards to update
the indexed totals. macOS and Windows show candidate groups only.

### Review possible copy-name variants (CLI)

Use a separate, metadata-only review to find common English copy-name
patterns without hashing file contents:

~~~sh
pira similar-names /path/to/folder
pira similar-names /path/to/folder --max-entries 10000 --exclude-dir private
~~~

For example, `report (1).pdf`, `report copy.pdf`, `report - Copy (2).pdf`
and `report copy 3.pdf` are possible matches only if the exact plain-name
sibling `report.pdf` exists in the same folder. Exact case and extension must
match; four-digit numbers, leading zeros and ambiguous repeated suffixes
are not interpreted as copies. These are limited naming hints, not a
general fuzzy filename, image, audio or document similarity detector.

The report includes the relative paths, the observed logical sizes and the
matched naming pattern. A plain name is not necessarily the original.
Equal size, or even a familiar copy suffix, is **not** evidence of equal
contents. This review never authorizes removal, estimates reclaimable
bytes or writes to the filesystem. Use the separate byte verification
workflow before making any decision.

The ordinary scan scope applies: no link traversal or crossing into other
filesystems by default; exact directory exclusions are optional. The
review considers at most 50,000 scanned files and reports at most 1,000
pairs, with exact matched/omitted counts. Dot-prefixed file names are
outside the heuristic; non-UTF-8 paths are omitted with a count. An
incomplete scan or review is reported explicitly with a nonzero exit
status. Keep the report private: it contains local filenames.

### Preview numbered filenames

```sh
pira organize-preview /path/to/folder --prefix Trip --start 9 --order name photo.JPG notes.txt
```

Select files by their exact names in one folder. Names keep their last extension
and its original spelling. By default numbering follows your selection order;
`--order name` sorts by a normalized name and `--digits` sets the minimum
zero-padding. The preview labels unchanged names and occupied destinations,
including compatible Unicode or case variants; it does not assume other selected
files will move out of the way. This is conservative screening, not a guarantee
that a future rename can succeed. Pira never renames, deletes or creates a file
in this workflow.

For the desktop preview, open **Organizer** and choose files from one folder.
Set the prefix and first number, then choose an order and preview the names.
Editing these inputs clears the earlier preview. Nothing is renamed.

### Preview a category rule

In **Organizer**, choose files from one folder, switch to **Category rule**,
and enter one extension (for example, `csv` or `.csv`). Choose a proposed
category and select **Preview category rule**. The preview shows each exact
filename, its default extension-based category and the proposed category.
Rules match the final extension without ASCII case sensitivity. Rule inputs
reject compound suffixes and wildcards; extensionless dotfiles do not match. Changes to the
selection, rule or mode discard the earlier result. This is a filename-only
session preview, not a saved rule, a content check, or permission to move,
rename or delete files. It does not affect scan results or Cleanup.

On Linux, **Saved category rules** keeps up to 32 distinct final-extension
overrides in the private per-user config, separate from the built-in classifier.
Open Category rule without selecting files to manage them. **Load saved rules**
or **Reload saved rules** reads the saved set. Enter a suffix and choose a
category, then select **Review saving this rule** and **Save category rule** to
add or replace it; the review shows the existing and proposed category.
Select **Review removal** beside a saved rule and confirm **Remove saved rule**
to remove it. A corrupt, linked, or concurrently changed config is refused,
not reset or silently overwritten. The standard user config folder must exist
and the rule storage must be private.

With files selected, **Classify selected files** explicitly applies the loaded
rule set to their existing filenames, identifying each user-assigned category
and built-in fallback. Edits, selection changes, reloads and saved rule changes
clear the earlier result. This is scoped classification in Organizer only:
the original content, metadata, indexed scans, saved catalog categories,
Cleanup and default CLI remain untouched. No watcher or automatic file move is
enabled. After an explicit Overview scan, **Compare indexed scan** in the
loaded Organizer rule panel offers a separate read-only category-impact
comparison. Its immutable loaded rule and scan snapshots show before/after
logical bytes and file counts per category, matches versus actual category
reassignments per rule, partial-scan counts, and up to twelve indexed examples
with copyable UTF-8 paths. It never opens these paths or reclassifies the
scan/catalog; logical bytes are not a reclaim estimate and indexed files may
have changed on disk. A changed scan, rule edit/reload, or leaving Organizer
invalidates the comparison; cancellation returns no comparison. The next
explicit scan still uses built-in categories. Saved rule management and
indexed-rule impact are not yet supported on Windows or macOS.

### Rename and undo one reviewed file on Linux

```sh
pira organize-rename /path/to/private-folder photo.JPG --prefix Trip --start 9
pira organize-rename /path/to/private-folder photo.JPG --prefix Trip --start 9 --approve REVIEW_FINGERPRINT
pira organize-receipt /path/to/private-folder RENAME_RECEIPT
pira organize-receipt /path/to/private-folder RENAME_RECEIPT --undo UNDO_FINGERPRINT
```

The **Organizer** preview never renames anything. On Linux, a one-file
proposal can be reviewed separately with **Check one-file rename**, then applied
with **Confirm rename**. Copy the receipt ID during review so you can find it
after an interruption. Reopen **Inspect a rename receipt** with that ID and folder
to inspect the outcome and explicitly review an available undo. Multiple files
and non-Linux desktop platforms remain preview-only. The CLI workflow above
also applies one same-folder rename, keeps the final extension, and refuses
occupied destinations, case-only changes, swaps and cycles. Use an owner-only
private directory on a supported local Linux filesystem (ext-family, XFS,
Btrfs or OverlayFS with no-replace rename support). Only ordinary, singly
linked files up to 16 MiB qualify. Stop other apps editing the folder before
apply or undo: Pira's lock coordinates its own operations, not other writers.

Without approval, Pira only reviews. Applying saves the private intent under
`.pira-organizer` before moving the file. Keep the receipt to inspect the
observed state after interruption and request a fresh undo approval. Undo
will not replace a new file at the original name. If either name or its
identity is inconsistent, inspect the receipt; Pira does not guess, delete,
or automatically roll back. Saved catalogs require a separate explicit refresh.

### Rename a small reviewed batch on Linux
In **Organizer** on Linux, preview two to four files from one folder. When
every row has a proposed name, **Check group rename** checks the same
ordered names against the Linux batch rules. Unlike the filename-only
preview, the check reads the selected files (up to 16 MiB each) to verify
identity. It requires an owner-only folder on ext-family, XFS, Btrfs or
OverlayFS; unsupported filesystems still allow name previews. It does not
rename anything, change permissions, or save a receipt. Review every original
and proposed name; copy the review ID before proceeding, then explicitly choose
**Rename N files**. Larger groups stay preview-only. Changing the selection or
rename options invalidates the review. Inspect the batch receipt after applying,
or enter the exact batch ID and original folder in **Inspect a rename or batch
receipt** after restarting. Results distinguish completed, stopped, and
unconfirmed outcomes. Open individual file receipts to review undo separately.
Do not retry an uncertain operation until you have inspected its receipt.

The equivalent CLI workflow is:


```sh
pira organize-batch /path/to/private-folder --prefix Trip --start 9 front.JPG side.JPG
pira organize-batch /path/to/private-folder --prefix Trip --start 9 front.JPG side.JPG --approve BATCH_FINGERPRINT
pira organize-batch-receipt /path/to/private-folder BATCH_FINGERPRINT
pira organize-receipt /path/to/private-folder FILE_RECEIPT --undo UNDO_FINGERPRINT
```

Choose 2–4 files in one private directory under the same limits as one-file
rename. Review shows exact numbered destinations, keeping each final
extension. Sort by selection order (default) or pass `--order name`. No
destination may match another selected name or an existing entry. Save the
batch fingerprint before applying.

Apply records private intent before the first move, then proceeds one file
at a time. **This is not atomic:** a failure or interruption can leave a
subset renamed. Pira stops at the first problem without resuming or rolling
back automatically. Reopen the batch receipt to inspect each observed state.
To undo a moved file, use its individual receipt and the fresh undo
fingerprint, if available. Undo never replaces an occupied name. Refresh
saved catalogs separately.

### Manually hold one reviewed file on Linux

```sh
pira quarantine-file /path/to/private-folder selected-file.tmp
pira quarantine-file /path/to/private-folder selected-file.tmp --approve REVIEW_FINGERPRINT
pira quarantine-receipt /path/to/private-folder HOLD_RECEIPT
pira quarantine-receipt /path/to/private-folder HOLD_RECEIPT --restore UNDO_FINGERPRINT
```

This is a manual hold, not a recommendation that the file is disposable or safe
to interrupt. Select exactly one regular file you recognize and close apps using
it first. The same private-directory, supported-local-filesystem and 16 MiB
limits as Organizer apply; hidden folders, `target` directories and Python
bytecode are excluded. Known browser/profile folders and filenames, Trash and
recovery locations are also excluded. Pira cannot recognize all relocated
profiles. The file moves into the private journal on the same
filesystem, reclaiming **0 bytes**. Inspect the saved receipt to see its actual
state and the held path. Restoration requires a fresh review and never replaces
another item. The hold workflow never purges or permanently deletes files.

On Linux desktop, **Cleanup → Hold a file** opens the same one-file workflow,
separate from read-only suggestions. Copy the receipt ID during review. Later,
use **Inspect a hold receipt** with that ID and the original private folder and
review a restore explicitly. A hold does not rescan or rewrite a saved catalog.

### Manually hold a small reviewed batch on Linux

```sh
pira quarantine-batch /path/to/private-folder A.tmp B.tmp
pira quarantine-batch /path/to/private-folder A.tmp B.tmp --approve BATCH_FINGERPRINT
pira quarantine-batch-receipt /path/to/private-folder BATCH_FINGERPRINT
pira quarantine-receipt /path/to/private-folder CHILD_RECEIPT
pira quarantine-receipt /path/to/private-folder CHILD_RECEIPT --restore RESTORE_FINGERPRINT
```

Choose 2–4 exact filenames in one private local folder (no directory or glob
expansion). The individual file limit remains 16 MiB. Known browser/profile
directories and familiar browser state filenames are excluded. Pira cannot
recognize every profile layout. This is a manual same-filesystem hold, not
automatic cleanup: close applications using the selected files first. It does not identify safe caches, delete anything,
or free disk space.

Keep the batch fingerprint and the original folder path. Apply records a
private manifest that binds the file receipts before moving anything, then
stops on the first failure. A batch is **not atomic** and never resumes or
rolls itself back. Use the batch receipt to inspect observed outcomes without
writing, including after an interruption. For each file you want back, inspect
its individual receipt for a current restore fingerprint. Restore never
replaces an occupied name. The desktop hold workflow remains single-file.

### Preview a specific cache category

```sh
pira clean /path/to/workspace --dry-run --kind python-bytecode --exclude-dir archived
```

Without a filter, Pira's read-only preview lists recognized CPython bytecode,
npm content entries, Cargo dependency records, and marker-backed Vite, Ruff and pytest cache files. Cargo/Vite/Ruff/pytest use only marker names already present in the selected scan; no additional manifest probes. A generic `.cache` directory
is not evidence of disposable files, and browser data is not listed by default.
Use `--kind` to narrow the preview to one artifact type. The legacy `cache-directory`
filter now returns no candidates. Suggestions are unselected and never
execute; logical bytes are not a
reclaim estimate. Excluded directories are not scanned, and incomplete walks
are reported in the JSON. The preview does not determine whether a cache is
safe to clear or currently in use.

Add `--category temporary` (or another file category) to narrow those
suggestions by filename extension. It combines with `--kind` and does not
make a file a cleanup candidate just because it has a temporary extension.

Firefox entries are only available through the explicit CLI-only `--kind firefox-http` inspection. This checks
the conventional [Mozilla HTTP cache layout](https://searchfox.org/firefox-main/source/netwerk/cache2/CacheFileIOManager.cpp)
by path and reports only hash-named entries under
`mozilla/firefox/<profile>/cache2/entries`. It does not read browser contents
or identify cache files in other layouts. It never clears browser data.

### Review one Python cache on Linux

```sh
pira review-python-cache /path/to/project pkg/__pycache__/example.cpython-311.pyc
```

This only inspects a selected cache and its neighboring `example.py` in a project
with a regular `pyproject.toml`. It supports bounded timestamp-based caches from
stable CPython 3.11–3.14 with a matching header. It does not import Python or load
the bytecode. A matching header is not proof of who produced the bytecode.
Pass `--expect-fingerprint` with the prior result to detect changes to either
file or its inspected scope. Pira moves and deletes nothing and reports zero
reclaimed bytes. Hash-based, unsupported versions and source-less caches are
not reviewed. The command requires Linux with `openat2` and `/proc/self/fd`.

### Record space history

Space history is opt-in and local. Create a private directory, then save or read aggregate
samples for a root:

```sh
mkdir -m 700 ./pira-history
pira history --store ./pira-history record /path/to/folder
pira history --store ./pira-history list /path/to/folder
```

No file names or contents are saved in history. Incomplete samples are visible, but do
not produce a growth delta. The store is skipped if it is inside the scanned root.
Use a directory only your account can access; on Windows set its access permissions
before recording. Space history is separate from the file catalog.

In the desktop **Space history** view, choose the folder to track, then the
existing private storage folder, and select **Read saved history**. History
answers “how much did this folder grow?”; Catalog answers “which indexed files
match this search?”. Neither is an archive or backup of the contents. The 20 latest
samples show logical and allocated bytes separately and label incomplete totals.
Logical change is shown only between neighboring complete, comparable samples.
On Unix, a replaced folder at the same path or an older record without a saved
scope hint breaks the comparison, not the list of totals. The private records
keep an opaque scope hint, not raw filesystem identifiers; it is not a durable
media identifier. Other platforms continue to compare by the selected path.
On Linux, desktop can also save a completed Overview scan already in memory.
Choose its same scope and a private store outside that scope, review the
captured totals and original time, then select **Save sample**. The save does
not run a new scan. Partial scans and duplicate saves are refused. CLI recording
remains available, including when the selected store is inside the scan scope.

### Search a local file catalog

The opt-in CLI catalog persists relative paths, categories and logical sizes in SQLite.
It is not encrypted; use a private directory (mode 700 on Unix, a private ACL on Windows).
It does not save file contents or start background scans.

```sh
mkdir -m 700 ./pira-index
pira catalog --store ./pira-index refresh /path/to/folder
pira catalog --store ./pira-index search /path/to/folder report --category document --limit 50
```

Search is a case-insensitive literal substring match over the last snapshot, largest first by default. Use `--min-bytes` and `--max-bytes` for inclusive indexed logical-size bounds, and `--sort smallest` or `--sort path` for alternate orders. Filters and sort apply before the result limit without changing or rescanning the saved catalog.
Add `--persian` to match Persian and Arabic variants of ی and ک. The original paths and
half-spaces are preserved, and existing catalogs do not need to be rebuilt.
Run `refresh` to see filesystem changes. The refresh streams file metadata into
a local SQLite transaction without retaining and sorting the entire file list in
memory. Cancellation and refused incomplete results roll back the transaction;
`--allow-partial` opts in and search reports the incomplete status. A refresh
can temporarily require private database journal and SQLite temporary sort
space; other catalog operations may wait for its transaction. After discovery,
the index is built in lexical path order and its search indexes are rebuilt
in bulk to avoid large final database pages from random insertion. Cancellation
interrupts the index builder and rolls back the previous state; commit itself
is an atomic boundary. Only UTF-8 file paths are supported in this preview.

In the desktop **Catalog** view, choose the folder to index (or **Use current
scan folder** to reuse the selected scan location without reading it again).
The original folder path must still be accessible; offline media discovery is
not implemented in this preview. Select an existing private store or choose **New private store** and review the full path to an empty
folder under an existing parent. Pira creates only that new folder, without
changing an existing item or starting a scan. On Unix the new folder is created
without group or other access. On Windows choose a parent only your account can
access: the folder inherits its permissions, and Pira does not verify the ACL.

Search, filter by category or size, choose largest/smallest/path order and copy exact original paths from a saved snapshot without rescanning. These are indexed logical sizes, not current filesystem allocation. Type hints remain exactly as stored at the last index refresh, so an older snapshot may still show a now-recognized extension as Other. No automatic reinterpretation or schema migration is performed. An explicit refresh uses the current classifier; older Pira versions may not recognize new category IDs written by that refresh.
To build or rebuild the index, separately choose **Review refresh**, then **Scan
and save index**. While it runs, the progress display shows actual files and
logical bytes found, not an estimated percentage. Cancel stops the refresh when
possible; cancelled or incomplete scans do not replace the previous catalog. A store inside the indexed folder is excluded from
its own index.

On Linux, **Review with saved rules** explicitly loads the Organizer's saved
extension rules and shows the exact mappings before refreshing. Approve to
apply this captured snapshot to the new catalog only. The CLI can use
`pira catalog --store ./pira-index refresh /path/to/folder --category-rules-stdin < rules.json`
with a valid versioned rule document. User-assigned categories and their
canonical rule provenance are committed together; failed or cancelled
refreshes leave the previous catalog and its rules intact. Saved results do
not change if preferences change later. A default refresh returns to built-in
categories. The first explicit rule-aware refresh upgrades only that index's
schema to version 2; earlier versions of Pira will refuse the upgraded index
rather than mislabel its categories. Regular scans and Cleanup keep their
built-in behavior.


## What the results mean

- **Logical size** is how long a file appears to be. If allocation is available, Pira shows it separately. Neither number is a promise about space you can reclaim.
- **Incomplete scans** can miss files, for example when permissions deny access. Do not treat them as a complete inventory. Select the partial-scan status in Overview for grouped cause counts and bounded path samples; copy an exact reported path when available. Files flags incomplete results separately from device health. This is not an ACL audit; scans do not follow symbolic links by default.
- **Compare** checks paths and sizes. An equal size does not prove equal contents. Inventory snapshots are metadata, not backups.
- **[Cleanup suggestions](cleanup-design.md)** are previews. Local verified copy does not overwrite an existing destination; the separate Linux Cargo quarantine (desktop Cleanup and CLI) moves one top-level Cargo debug `.d` artifact after explicit review. It does not reclaim space. Save the receipt to restore the file in the same project after reopening. Restore will not overwrite a replacement.
