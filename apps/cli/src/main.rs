#![forbid(unsafe_code)]
use clap::{Parser, Subcommand, ValueEnum};
use pira_core::{
    backup, cargo_cleanup, catalog,
    classify::Category,
    compare, duplicate, health_status, history, integrity_manifest, name_similarity, organize,
    packages, permanent_delete, plan, providers, python_cache, remote,
    scan::{self, ScanOptions},
    smart,
    snapshot::{self, Snapshot},
    sync, transfer,
    transfer_plan::TransferIntent,
};
use std::{fs, io::Write, path::PathBuf, sync::atomic::AtomicBool};

#[derive(Clone, Copy, ValueEnum)]
enum ChecksumKind {
    #[value(name = "sha256")]
    Sha256,
    #[value(name = "blake3")]
    Blake3,
}

#[derive(Subcommand)]
enum ManifestAction {
    /// Hash 1–64 explicit relative files in the selected local folder, emitting JSON.
    Create {
        root: PathBuf,
        #[arg(long, value_enum, default_value = "sha256")]
        algorithm: ChecksumKind,
        #[arg(required = true, num_args = 1..=64)]
        files: Vec<String>,
    },
    /// Validate the JSON manifest on stdin and show exact scope without reading members.
    Review { root: PathBuf },
    /// Read the same reviewed manifest on stdin; refuses a changed approval.
    Verify {
        root: PathBuf,
        #[arg(long)]
        approve: String,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum HealthStatusFormat {
    Json,
    Waybar,
}

#[derive(Clone, Copy, ValueEnum)]
enum CleanupKind {
    Cargo,
    PythonBytecode,
    NpmContent,
    VitePrebundle,
    RuffCache,
    PytestCache,
    FirefoxHttp,
    CacheDirectory,
}

impl From<CleanupKind> for plan::CandidateKind {
    fn from(value: CleanupKind) -> Self {
        match value {
            CleanupKind::Cargo => Self::Cargo,
            CleanupKind::PythonBytecode => Self::PythonBytecode,
            CleanupKind::NpmContent => Self::NpmContent,
            CleanupKind::VitePrebundle => Self::VitePrebundle,
            CleanupKind::RuffCache => Self::RuffCache,
            CleanupKind::PytestCache => Self::PytestCache,
            CleanupKind::FirefoxHttp => Self::FirefoxHttp,
            CleanupKind::CacheDirectory => Self::CacheDirectory,
        }
    }
}

#[derive(Parser)]
#[command(
    name = "pira",
    version,
    about = "Understand your storage. Keep what matters."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Experimental read-only first page of one fixed NTFS volume root (Windows).
    #[cfg(windows)]
    LiveVolumeRoot { drive: String },
    /// Inspect bounded ZIP32 central-directory metadata, without extracting (Linux).
    ArchiveInspect { file: PathBuf },
    /// Review one ZIP32 member, then verify its CRC32 with exact approval (Linux).
    ArchiveVerify {
        file: PathBuf,
        #[arg(long)]
        member: usize,
        #[arg(long)]
        approve: Option<String>,
    },

    /// Compute or compare a digest for one local regular file without writing.
    Checksum {
        file: PathBuf,
        #[arg(long, value_enum, default_value = "sha256")]
        algorithm: ChecksumKind,
        /// Match a 64-digit hexadecimal digest. A mismatch emits JSON and exits nonzero.
        #[arg(long)]
        expect: Option<String>,
    },

    /// Create or review a bounded checksum manifest; no file writes (Linux).
    ChecksumManifest {
        #[command(subcommand)]
        action: ManifestAction,
    },

    /// Scan a directory without following links.
    Scan {
        root: PathBuf,
        /// Count logical bytes and categories without retaining individual paths or allocating physical-size identities.
        #[arg(long)]
        summary: bool,
        /// Emit versioned logical totals and grouped coverage counts, without paths or raw errors.
        #[arg(long, conflicts_with = "summary")]
        share_summary: bool,
        #[arg(long, default_value_t = 1_000_000)]
        max_entries: usize,
        /// Exclude an exact directory relative to ROOT; repeat for more directories.
        #[arg(long = "exclude-dir")]
        exclude_directories: Vec<PathBuf>,
        /// Allow crossing into other filesystems. Can enter network or removable mounts.
        #[arg(long)]
        cross_filesystems: bool,
    },
    /// Review or hold one explicitly selected regular file in a private directory (Linux).
    QuarantineFile {
        folder: PathBuf,
        source: String,
        /// Apply the exact reviewed hold. Omit to review without writing.
        #[arg(long)]
        approve: Option<String>,
    },
    /// Review or hold 2–4 exact filenames in one private folder, without deleting (Linux).
    QuarantineBatch {
        folder: PathBuf,
        #[arg(required = true, num_args = 2..=4)]
        files: Vec<String>,
        /// Apply the exact batch review; omit for read-only review.
        #[arg(long)]
        approve: Option<String>,
    },
    /// Observe a manual hold batch; never resume or restore files (Linux).
    QuarantineBatchReceipt { folder: PathBuf, receipt: String },
    /// Inspect a manual hold, or restore the exact file without overwriting (Linux).
    QuarantineReceipt {
        folder: PathBuf,
        receipt: String,
        #[arg(long)]
        restore: Option<String>,
    },
    /// Identify common copy-name variants next to an exact plain-name sibling; metadata only.
    SimilarNames {
        root: PathBuf,
        /// Limit the number of scanned files (1–50,000).
        #[arg(long, default_value_t = name_similarity::MAX_FILES)]
        max_entries: usize,
        /// Exclude an exact directory relative to ROOT; repeat for more directories.
        #[arg(long = "exclude-dir")]
        exclude_directories: Vec<PathBuf>,
    },
    /// Identify hash-equal file candidates; never delete.
    Duplicates { root: PathBuf },
    /// Check selected candidate bytes against an explicit keeper without changing files (Linux).
    DuplicateReview {
        root: PathBuf,
        /// Exact relative path below root.
        #[arg(long)]
        keeper: PathBuf,
        /// Original BLAKE3 from the selected candidate group.
        #[arg(long)]
        hash: String,
        /// 1–7 exact relative paths below root.
        #[arg(required = true)]
        candidates: Vec<PathBuf>,
    },

    /// Generate an unselected, review-only cleanup proposal.
    Clean {
        root: PathBuf,
        #[arg(long)]
        dry_run: bool,
        /// Show only this source of cleanup suggestions.
        #[arg(long, value_enum)]
        kind: Option<CleanupKind>,
        /// Narrow existing suggestions by extension-based file category, e.g. temporary.
        #[arg(long, value_parser = parse_category)]
        category: Option<Category>,
        /// Skip an exact directory relative to ROOT; repeat to skip more.
        #[arg(long = "exclude-dir")]
        exclude_directories: Vec<PathBuf>,
        #[arg(long, default_value_t = 1_000_000)]
        max_entries: usize,
    },
    /// Preview or quarantine one Cargo debug .d file without deleting it (Linux).
    QuarantineCargo {
        project: PathBuf,
        name: String,
        /// A token from the exact reviewed preview.
        #[arg(long)]
        approve: Option<String>,
    },
    /// Inspect one Cargo quarantine receipt without moving anything (Linux).
    InspectCargoQuarantine { project: PathBuf, receipt: String },
    /// Inspect one Permanent Delete recovery journal; no writes or erasure (Linux).
    InspectPermanentDelete { journal: PathBuf },
    /// Restore one quarantined Cargo file without replacing a newer file (Linux).
    RestoreCargo { project: PathBuf, receipt: String },
    /// Inspect one timestamp-based CPython cache and its companion source, without changing either (Linux).
    ReviewPythonCache {
        project: PathBuf,
        cache: PathBuf,
        /// Re-run a saved read-only inspection and reject a changed result.
        #[arg(long)]
        expect_fingerprint: Option<String>,
    },
    /// Preview numbered names for selected regular files in one folder. Never renames.
    OrganizePreview {
        folder: PathBuf,
        #[arg(long)]
        prefix: String,
        #[arg(long, default_value_t = 1)]
        start: u32,
        #[arg(long, default_value_t = 3)]
        digits: u8,
        #[arg(long, value_enum, default_value_t = OrganizeOrder::Selection)]
        order: OrganizeOrder,
        #[arg(required = true)]
        files: Vec<String>,
    },
    /// Review or apply one no-clobber same-folder rename in a private directory (Linux).
    OrganizeRename {
        folder: PathBuf,
        source: String,
        #[arg(long)]
        prefix: String,
        #[arg(long, default_value_t = 1)]
        start: u32,
        #[arg(long, default_value_t = 3)]
        digits: u8,
        /// Apply only the exact reviewed plan. Omit to review without writing.
        #[arg(long)]
        approve: Option<String>,
    },
    /// Review or apply 2–4 same-folder renames without overwrite (Linux; not atomic).
    OrganizeBatch {
        folder: PathBuf,
        #[arg(long)]
        prefix: String,
        #[arg(long, default_value_t = 1)]
        start: u32,
        #[arg(long, default_value_t = 3)]
        digits: u8,
        #[arg(long, value_enum, default_value_t = OrganizeOrder::Selection)]
        order: OrganizeOrder,
        /// Apply only the exact reviewed batch. Omit to review without writing.
        #[arg(long)]
        approve: Option<String>,
        #[arg(required = true)]
        files: Vec<String>,
    },
    /// Inspect exact per-file states after a completed or interrupted batch (Linux).
    OrganizeBatchReceipt { folder: PathBuf, receipt: String },
    /// Inspect a rename receipt, or undo it with an exact fresh approval (Linux).
    OrganizeReceipt {
        folder: PathBuf,
        receipt: String,
        #[arg(long)]
        undo: Option<String>,
    },
    /// Save a storage inventory, not file contents.
    Snapshot {
        root: PathBuf,
        /// Destination path; must be valid UTF-8 for the JSON receipt.
        output: PathBuf,
    },
    /// Record or read local space totals, never file details.
    History {
        #[arg(long)]
        store: PathBuf,
        #[command(subcommand)]
        action: HistoryAction,
    },
    /// Build or search an explicitly selected private local file catalog.
    Catalog {
        #[arg(long)]
        store: PathBuf,
        #[command(subcommand)]
        action: CatalogAction,
    },
    /// Compare complete inventories of the same root.
    Diff { before: PathBuf, after: PathBuf },
    /// Inspect a private Linux transfer report without opening its listed paths.
    TransferReport {
        report: PathBuf,
        /// Optional zero-based index of a successfully copied file.
        #[arg(long, requires = "destination")]
        verify_index: Option<usize>,
        /// Read only this explicitly chosen exact destination and compare bytes.
        #[arg(long, requires = "verify_index")]
        destination: Option<PathBuf>,
    },
    /// Copy a file, verify its bytes, never overwrite.
    Copy {
        source: PathBuf,
        destination: PathBuf,
        /// Linux only: allow a verified logical copy that may share physical extents.
        #[cfg(target_os = "linux")]
        #[arg(long)]
        allow_shared_extents: bool,
    },
    /// Review a batch of local regular files; only an exact approved review copies them.
    CopyFiles {
        destination_directory: PathBuf,
        #[arg(required = true, value_name = "SOURCE")]
        sources: Vec<PathBuf>,
        /// Token printed by the read-only review for these same arguments.
        #[arg(long)]
        approve: Option<String>,
    },
    /// Review a one-file move within a local Linux filesystem; no overwrite.
    MoveFile {
        source: PathBuf,
        destination_directory: PathBuf,
        /// Explicitly move using the token from a fresh review.
        #[arg(long)]
        approve: Option<String>,
        /// Record a durable receipt; limited to private folders and one file up to 16 MiB without extra hard links.
        #[arg(long)]
        with_receipt: bool,
    },
    /// Inspect a Linux move receipt; explicit undo requires a fresh approval token.
    MoveReceipt {
        source_directory: PathBuf,
        destination_directory: PathBuf,
        receipt: String,
        /// Restore the original name without overwriting anything.
        #[arg(long)]
        undo: Option<String>,
    },
    /// Export exact absolute paths to stdout; no copying or filesystem review.
    TransferPlan {
        destination_directory: PathBuf,
        #[arg(required = true, value_name = "SOURCE")]
        sources: Vec<PathBuf>,
    },
    /// Read a Transfer plan from stdin and make a fresh review without copying.
    TransferReview {
        /// Approve this exact, current review to copy without overwriting.
        #[arg(long)]
        approve: Option<String>,
    },
    /// Compare two existing regular files by content without copying or writing.
    VerifyFiles { left: PathBuf, right: PathBuf },
    /// Compare directory inventories without writing either side.
    Compare {
        left: PathBuf,
        right: PathBuf,
        /// Return logical-byte totals and counts by comparison status, without paths.
        #[arg(long)]
        summary: bool,
        /// Exclude this exact root-relative file or directory on both sides (repeatable).
        #[arg(long = "exclude")]
        exclusions: Vec<PathBuf>,
        /// Return a path-free summary with scope and excluded-item counts.
        #[arg(long, conflicts_with = "summary")]
        scope_report: bool,
    },
    /// Preview or copy missing top-level local files (Linux only).
    Sync {
        source: PathBuf,
        destination: PathBuf,
        /// Copy only the files in a freshly reviewed preview. No overwrite or deletion.
        #[arg(long)]
        approve: Option<String>,
    },
    /// Observe exact Pira systemd user timer/service names without configuring them (Linux).
    BackupScheduleStatus,

    /// Preview seven future backup times. Does not configure or start a backup.
    BackupSchedulePreview {
        /// Local time of day in 24-hour HH:MM format.
        #[arg(long)]
        at: String,
        /// Fixed UTC offset, for example +03:30 or -05:00. Does not follow DST.
        #[arg(long, allow_hyphen_values = true)]
        utc_offset: String,
        /// Optional comma-separated local weekdays (mon,tue,wed,thu,fri,sat,sun).
        #[arg(long)]
        weekdays: Option<String>,
    },
    /// Check only whether the systemd backup start window is open (no file access).
    BackupScheduleDue {
        #[arg(long)]
        at: String,
        #[arg(long, allow_hyphen_values = true)]
        utc_offset: String,
        #[arg(long)]
        weekdays: Option<String>,
    },
    /// Print a Linux systemd user timer and service draft without installing or running them.
    BackupScheduleSystemd {
        #[arg(long)]
        pira: PathBuf,
        #[arg(long)]
        source: PathBuf,
        #[arg(long)]
        repository: PathBuf,
        #[arg(long)]
        password_file: PathBuf,
        #[arg(long)]
        at: String,
        #[arg(long, allow_hyphen_values = true)]
        utc_offset: String,
        #[arg(long)]
        weekdays: Option<String>,
        /// Require an independently reviewed repository fingerprint when the draft runs.
        #[arg(long)]
        expect_repository_fingerprint: Option<String>,
    },
    /// Read an existing Linux restic repository's identity without making a snapshot.
    BackupFingerprint {
        #[arg(long)]
        repository: PathBuf,
    },
    /// Manage an explicitly selected encrypted local restic repository.
    Backup {
        #[arg(long)]
        repository: PathBuf,
        #[arg(long)]
        password_file: PathBuf,
        #[command(subcommand)]
        action: BackupAction,
    },
    /// List configured remotes or inspect a direct SFTP folder without writing.
    Remote {
        #[arg(long)]
        config: PathBuf,
        #[command(subcommand)]
        action: RemoteAction,
    },
    /// Query native installed packages without making changes.
    Packages {
        #[arg(long, value_enum)]
        provider: Option<PackageProvider>,
        /// Show pacman orphan candidates; never remove packages.
        #[arg(long)]
        orphans: bool,
    },
    /// Read SMART facts from one explicit Linux device without starting a self-test.
    Smart {
        device: PathBuf,
        /// Permit an explicit NVMe controller query that can wake the device.
        #[arg(long)]
        allow_wake: bool,
    },
    /// Read explicitly published local live status. Never probes devices.
    HealthStatus {
        /// Select neutral JSON or the optional Waybar adapter.
        #[arg(long, value_enum, default_value_t = HealthStatusFormat::Json)]
        format: HealthStatusFormat,
    },
    /// List Linux SATA/NVMe SMART candidates without opening or waking devices.
    SmartDevices,
    /// Detect available optional tools without executing them.
    Doctor {
        /// Include the absolute PATH scope, limit and cancellation state.
        #[arg(long)]
        details: bool,
    },
}
#[derive(Clone, Copy, ValueEnum)]
enum OrganizeOrder {
    Selection,
    Name,
}

#[derive(Clone, Copy, ValueEnum)]
enum PackageProvider {
    Dpkg,
    Pacman,
}

#[derive(Subcommand)]
enum HistoryAction {
    /// Scan a root and explicitly save its aggregate totals.
    Record { root: PathBuf },
    /// Read previous samples without a recursive scan.
    List { root: PathBuf },
}

fn parse_category(name: &str) -> Result<Category, String> {
    serde_json::from_value(serde_json::Value::String(name.to_ascii_lowercase())).map_err(|_| {
        format!(
            "choose one of: {}",
            Category::ALL.map(Category::as_str).join(", ")
        )
    })
}

#[derive(Clone, Copy, ValueEnum)]
enum CatalogOrder {
    Largest,
    Smallest,
    Path,
}
impl From<CatalogOrder> for catalog::SearchOrder {
    fn from(value: CatalogOrder) -> Self {
        match value {
            CatalogOrder::Largest => Self::Largest,
            CatalogOrder::Smallest => Self::Smallest,
            CatalogOrder::Path => Self::Path,
        }
    }
}

#[derive(Subcommand)]
enum CatalogAction {
    /// Rescan a directory and atomically refresh its catalog.
    Refresh {
        root: PathBuf,
        #[arg(long, default_value_t = 1_000_000)]
        max_entries: usize,
        #[arg(long)]
        allow_partial: bool,
        /// Apply an explicit versioned category-rule JSON document from stdin to this new index only.
        #[arg(long)]
        category_rules_stdin: bool,
    },
    /// Find relative paths by literal substring without a new scan.
    Search {
        root: PathBuf,
        query: String,
        #[arg(long, value_parser = parse_category)]
        category: Option<Category>,
        #[arg(long, default_value_t = 50)]
        limit: u16,
        /// Match Persian and Arabic spellings of yeh and kaf without changing file paths.
        #[arg(long)]
        persian: bool,
        /// Inclusive minimum indexed logical file size, in bytes.
        #[arg(long)]
        min_bytes: Option<u64>,
        /// Inclusive maximum indexed logical file size, in bytes.
        #[arg(long)]
        max_bytes: Option<u64>,
        /// Order the matching rows before applying the limit.
        #[arg(long, value_enum, default_value = "largest")]
        sort: CatalogOrder,
    },
}

#[derive(Subcommand)]
enum BackupAction {
    Init,
    /// Review source and repository locations without reading file contents or starting restic.
    PreviewCreate {
        source: PathBuf,
    },
    Create {
        source: PathBuf,
        /// Require a previously reviewed Linux repository fingerprint; refuse a replacement.
        #[arg(long)]
        expect_repository_fingerprint: Option<String>,
    },
    List,
    /// Browse one directory's metadata in an exact backup snapshot, without restoring.
    Browse {
        snapshot: String,
        folder: String,
    },
    /// Preview which snapshots a policy would keep; never forget or prune anything.
    RetentionPreview {
        /// Keep the newest N snapshots in each host and source-path group.
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
        keep_last: u16,
        /// Also keep the newest snapshot in each of N days with snapshots.
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
        keep_daily: Option<u16>,
        /// Also keep the newest snapshot in each of N weeks with snapshots.
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
        keep_weekly: Option<u16>,
        /// Also keep the newest snapshot in each of N months with snapshots.
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
        keep_monthly: Option<u16>,
    },
    Check,
    /// Review a restore destination without starting restic or creating the folder.
    PreviewRestore {
        snapshot: String,
        destination: PathBuf,
    },
    Restore {
        snapshot: String,
        destination: PathBuf,
    },
}
#[derive(Subcommand)]
enum RemoteAction {
    List,
    Browse {
        name: String,
        path: String,
        #[arg(long)]
        known_hosts: Option<PathBuf>,
    },
    /// Review or inspect one exact file from a pinned, nonrecursive parent listing.
    InspectFile {
        name: String,
        path: String,
        #[arg(long)]
        known_hosts: PathBuf,
        /// Approval from the same offline review; never authorizes file transfer.
        #[arg(long)]
        approve: Option<String>,
        /// Check a prospective absolute local file path without creating it.
        #[arg(long)]
        destination: Option<String>,
    },
    /// Review or run a one-folder SFTP size/category summary; never recursive.
    Summarize {
        name: String,
        /// One absolute path, within the server account's view.
        folder: String,
        #[arg(long)]
        known_hosts: PathBuf,
        /// Maximum rows included in the report (the listing itself is byte/time bounded).
        #[arg(long, default_value_t = 4096)]
        max_entries: usize,
        /// Approval from the offline review for these exact arguments and host pins.
        #[arg(long)]
        approve: Option<String>,
    },
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let command = Cli::parse().command;
    match command {
        Command::Scan {
            root,
            summary,
            share_summary,
            max_entries,
            exclude_directories,
            cross_filesystems,
        } => run_scan(
            root,
            summary,
            share_summary,
            ScanOptions {
                max_entries,
                exclude_directories,
                cross_filesystems,
            },
        ),
        Command::Copy { .. }
        | Command::CopyFiles { .. }
        | Command::MoveFile { .. }
        | Command::MoveReceipt { .. }
        | Command::TransferPlan { .. }
        | Command::TransferReview { .. }
        | Command::VerifyFiles { .. } => run_transfer(command),
        Command::BackupScheduleDue {
            at,
            utc_offset,
            weekdays,
        } => match backup::systemd_schedule_due(&at, &utc_offset, weekdays.as_deref()) {
            Ok(true) => Ok(()),
            Ok(false) => std::process::exit(1), // systemd skips ExecStart
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(255); // systemd marks the condition as failed
            }
        },
        _ => run_other(command),
    }
}

// Serialize the collected inventory directly instead of duplicating every
// entry in a generic serde_json::Value tree. Buffer writes to avoid a syscall
// for each token, and preserve the legacy complete-or-no-output rule for
// non-UTF-8 paths (JSON cannot represent those paths losslessly).
#[inline(never)]
fn run_scan(
    root: PathBuf,
    summary: bool,
    share_summary: bool,
    options: ScanOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    if share_summary {
        let summary = scan::summarize_for_sharing(&root, &options, &AtomicBool::new(false))?;
        let mut output = std::io::BufWriter::with_capacity(64 * 1024, std::io::stdout().lock());
        serde_json::to_writer_pretty(&mut output, &summary)?;
        output.write_all(b"\n")?;
        output.flush()?;
        return Ok(());
    }
    if summary {
        let summary = scan::summarize(&root, &options, &AtomicBool::new(false))?;
        if summary.root.to_str().is_none() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "scan root cannot be represented as exact UTF-8 JSON",
            )
            .into());
        }
        let mut output = std::io::BufWriter::with_capacity(64 * 1024, std::io::stdout().lock());
        serde_json::to_writer_pretty(&mut output, &summary)?;
        output.write_all(b"\n")?;
        output.flush()?;
        return Ok(());
    }
    let scan = scan::scan(&root, &options, &AtomicBool::new(false))?;
    let mut output = std::io::BufWriter::with_capacity(64 * 1024, std::io::stdout().lock());
    write_inventory_json(&scan, &mut output)
}

// Validate the entire inventory before touching the destination, including
// filesystems that cannot create an invalid UTF-8 name for an integration test.
fn write_inventory_json(
    scan: &scan::Scan,
    mut output: impl Write,
) -> Result<(), Box<dyn std::error::Error>> {
    if scan.root.to_str().is_none() || scan.files.iter().any(|entry| entry.path.to_str().is_none())
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "scan includes a path that cannot be represented as exact UTF-8 JSON",
        )
        .into());
    }
    serde_json::to_writer_pretty(&mut output, scan)?;
    output.write_all(b"\n")?;
    output.flush()?;
    Ok(())
}

#[cfg(all(test, unix))]
mod inventory_json_tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn rejects_non_utf8_inventory_before_writing_any_json() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("normal.txt"), b"one").unwrap();
        let valid = scan::scan(
            root.path(),
            &ScanOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let mut output = Vec::new();
        write_inventory_json(&valid, &mut output).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&output).unwrap()["logical_bytes"],
            3
        );

        let invalid = std::ffi::OsString::from_vec(b"raw-\xff.txt".to_vec());
        let mut invalid_root = valid.clone();
        invalid_root.root.push(&invalid);
        let mut invalid_file = valid;
        invalid_file.files[0].path.set_file_name(invalid);
        for inventory in [invalid_root, invalid_file] {
            let mut output = Vec::new();
            let error = write_inventory_json(&inventory, &mut output).unwrap_err();
            assert!(error.to_string().contains("exact UTF-8 JSON"));
            assert!(output.is_empty());
        }
    }
}

// Keep the transfer and general dispatch frames separate. Unoptimized
// Windows binaries reserve a small main-thread stack, and otherwise every
// startup reserves scratch space for unrelated command arms.
#[inline(never)]
fn run_transfer(command: Command) -> Result<(), Box<dyn std::error::Error>> {
    let cancel = AtomicBool::new(false);
    let mut complete = true;
    let value = match command {
        Command::Copy {
            source,
            destination,
            #[cfg(target_os = "linux")]
            allow_shared_extents,
        } => {
            #[cfg(target_os = "linux")]
            let copied = if allow_shared_extents {
                transfer::verified_copy_allow_sharing(&source, &destination, &cancel)?
            } else {
                transfer::verified_copy(&source, &destination, &cancel)?
            };
            #[cfg(not(target_os = "linux"))]
            let copied = transfer::verified_copy(&source, &destination, &cancel)?;
            serde_json::json!({"copied_bytes":copied,"verified":true})
        }
        Command::CopyFiles {
            destination_directory,
            sources,
            approve,
        } => {
            let job = transfer::CopyJob::review(&sources, &destination_directory)?;
            if let Some(approval) = approve {
                if approval != job.review_report().approval {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "copy approval does not match this review; review the files again",
                    )
                    .into());
                }
                let report = job.execute(&cancel, |_| {});
                complete = report.is_complete();
                serde_json::to_value(report)?
            } else {
                serde_json::to_value(job.review_report())?
            }
        }
        Command::MoveFile {
            source,
            destination_directory,
            approve,
            with_receipt,
        } => {
            let move_one = if with_receipt {
                transfer::move_file_recorded
            } else {
                transfer::move_file
            };
            let result = move_one(&source, &destination_directory, approve.as_deref())?;
            if approve.is_some() {
                complete = result["same_file_identity_confirmed"].as_bool() == Some(true)
                    && result["both_directories_synced"].as_bool() == Some(true);
            }
            result
        }
        Command::MoveReceipt {
            source_directory,
            destination_directory,
            receipt,
            undo,
        } => transfer::move_receipt(
            &source_directory,
            &destination_directory,
            &receipt,
            undo.as_deref(),
        )?,
        Command::TransferPlan {
            destination_directory,
            sources,
        } => {
            let bytes = TransferIntent::new(destination_directory, sources)?.encode()?;
            let mut out = std::io::stdout().lock();
            out.write_all(&bytes)?;
            return Ok(());
        }
        Command::TransferReview { approve } => {
            let intent = TransferIntent::inspect(std::io::stdin().lock())?;
            let job = transfer::CopyJob::review_native(intent.sources(), intent.destination())?;
            let review = job.review_report();
            let rows = |index: usize, row: &transfer::CopyFile| {
                serde_json::json!({
                    "index": index,
                    "source_display": row.source.to_string_lossy(),
                    "destination_display": row.destination.to_string_lossy(),
                    "bytes": row.bytes,
                    "destination_exists_at_review": row.destination_exists_at_review,
                })
            };
            if let Some(approval) = approve {
                if approval != review.approval {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "copy approval does not match this review; review the files again",
                    )
                    .into());
                }
                let report = job.execute(&cancel, |_| {});
                complete = report.is_complete();
                let files: Vec<_> = report
                    .files
                    .iter()
                    .enumerate()
                    .map(|(index, row)| {
                        serde_json::json!({
                            "file": rows(index, &row.file),
                            "status": row.status,
                            "error": row.error,
                        })
                    })
                    .collect();
                serde_json::json!({"files": files, "copied_bytes": report.copied_bytes})
            } else {
                let files: Vec<_> = review
                    .files
                    .iter()
                    .enumerate()
                    .map(|(index, row)| rows(index, row))
                    .collect();
                serde_json::json!({"files": files, "approval": review.approval})
            }
        }
        Command::VerifyFiles { left, right } => {
            let report = transfer::verify_files(&left, &right, &cancel)?;
            complete = report.matches;
            serde_json::to_value(report)?
        }
        _ => unreachable!("non-transfer command routed to transfer"),
    };
    finish_report(value, complete)
}

fn finish_report(
    value: serde_json::Value,
    complete: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    serde_json::to_writer_pretty(std::io::stdout().lock(), &value)?;
    println!();
    if !complete {
        return Err(std::io::Error::other("operation stopped; inspect the JSON report").into());
    }
    Ok(())
}

/// Keep the opt-in filename review separate from exact duplicate verification.
fn run_similar_names(
    root: PathBuf,
    max_entries: usize,
    exclude_directories: Vec<PathBuf>,
    cancel: &AtomicBool,
) -> Result<(), Box<dyn std::error::Error>> {
    if !(1..=name_similarity::MAX_FILES).contains(&max_entries) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "similar-names requires --max-entries between 1 and 50,000",
        )
        .into());
    }
    let inventory = scan::scan(
        &root,
        &ScanOptions {
            max_entries,
            exclude_directories,
            ..ScanOptions::default()
        },
        cancel,
    )?;
    let root = inventory.root.to_str().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "review root cannot be represented as exact UTF-8 JSON",
        )
    })?;
    let entries = inventory
        .files
        .iter()
        .map(|entry| Ok((entry.path.strip_prefix(&inventory.root)?, entry.bytes)))
        .collect::<Result<Vec<_>, std::path::StripPrefixError>>()?;
    let review = name_similarity::review(entries, cancel)?;
    let scan_complete = !inventory.cancelled && !inventory.truncated && inventory.error_count == 0;
    let complete =
        scan_complete && review.skipped_non_utf8_paths == 0 && review.omitted_pairs() == 0;
    let pairs = review
        .pairs
        .iter()
        .map(|pair| {
            serde_json::json!({
                "plain_name": pair.plain_name,
                "copy_name": pair.copy_name,
                "plain_name_bytes": pair.plain_name_bytes,
                "copy_name_bytes": pair.copy_name_bytes,
                "same_logical_size": pair.plain_name_bytes == pair.copy_name_bytes,
                "pattern": pair.pattern,
            })
        })
        .collect::<Vec<_>>();
    finish_report(
        serde_json::json!({
            "schema_version": 1,
            "mode": "similar_names",
            "root": root,
            "paths_relative_to_root": true,
            "content_verified": false,
            "removal_authorized": false,
            "scope": {
                "files_scanned": inventory.files.len(),
                "max_entries": max_entries,
                "skipped_links": inventory.skipped_links,
                "excluded_directories": inventory.excluded_directories,
                "error_count": inventory.error_count,
                "cancelled": inventory.cancelled,
                "truncated": inventory.truncated,
                "skipped_dotfiles": review.skipped_dotfiles,
                "skipped_non_utf8_paths": review.skipped_non_utf8_paths,
            },
            "scan_complete": scan_complete,
            "complete": complete,
            "matched_pairs": review.matched_pairs,
            "omitted_pairs": review.omitted_pairs(),
            "max_reported_pairs": name_similarity::MAX_PAIRS,
            "pairs": pairs,
        }),
        complete,
    )
}

#[inline(never)]
fn run_other(command: Command) -> Result<(), Box<dyn std::error::Error>> {
    let cancel = AtomicBool::new(false);
    let mut complete = true;
    let value = match command {
        Command::Copy { .. }
        | Command::CopyFiles { .. }
        | Command::MoveFile { .. }
        | Command::MoveReceipt { .. }
        | Command::TransferPlan { .. }
        | Command::TransferReview { .. }
        | Command::VerifyFiles { .. } => {
            unreachable!("transfer command routed to general dispatch")
        }
        Command::BackupScheduleDue { .. } => {
            unreachable!("schedule condition routed to general dispatch")
        }
        Command::TransferReport {
            report,
            verify_index,
            destination,
        } => {
            let report = transfer::read_transfer_report(&report)?;
            if let (Some(index), Some(path)) = (verify_index, destination) {
                let checked = report.verify_destination(&path, index, &cancel)?;
                complete = checked.matches == Some(true);
                serde_json::to_value(checked)?
            } else {
                report.review()?
            }
        }
        #[cfg(windows)]
        Command::LiveVolumeRoot { drive } => {
            serde_json::to_value(pira_core::windows_live_browse::first_page(&drive)?)?
        }
        Command::ArchiveVerify {
            file,
            member,
            approve,
        } => {
            #[cfg(target_os = "linux")]
            {
                let result = pira_core::zip_inventory::verify(&file, member, approve.as_deref())?;
                complete = result.member_verified != Some(false);
                serde_json::to_value(result)?
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = (file, member, approve);
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "Pinned ZIP member verification is Linux only",
                )
                .into());
            }
        }
        Command::ArchiveInspect { file } => {
            serde_json::to_value(pira_core::zip_inventory::inspect(&file)?)?
        }
        Command::Checksum {
            file,
            algorithm,
            expect,
        } => {
            let algorithm = match algorithm {
                ChecksumKind::Sha256 => transfer::ChecksumAlgorithm::Sha256,
                ChecksumKind::Blake3 => transfer::ChecksumAlgorithm::Blake3,
            };
            let report = transfer::checksum_file(&file, algorithm, expect.as_deref(), &cancel)?;
            complete = report.matches != Some(false);
            serde_json::to_value(report)?
        }
        Command::ChecksumManifest { action } => match action {
            ManifestAction::Create {
                root,
                algorithm,
                files,
            } => {
                let algorithm = match algorithm {
                    ChecksumKind::Sha256 => integrity_manifest::Algorithm::Sha256,
                    ChecksumKind::Blake3 => integrity_manifest::Algorithm::Blake3,
                };
                serde_json::to_value(integrity_manifest::create(
                    &root, &files, algorithm, &cancel,
                )?)?
            }
            ManifestAction::Review { root } => {
                let manifest = integrity_manifest::Manifest::inspect(std::io::stdin().lock())?;
                serde_json::to_value(integrity_manifest::review(&root, manifest)?)?
            }
            ManifestAction::Verify { root, approve } => {
                let manifest = integrity_manifest::Manifest::inspect(std::io::stdin().lock())?;
                let report = integrity_manifest::verify(&root, manifest, &approve, &cancel)?;
                complete = report.matches;
                serde_json::to_value(report)?
            }
        },
        Command::HealthStatus { format } => {
            let mut out = std::io::stdout().lock();
            match format {
                HealthStatusFormat::Json => {
                    serde_json::to_writer(&mut out, &health_status::status())?
                }
                HealthStatusFormat::Waybar => {
                    serde_json::to_writer(&mut out, &health_status::waybar_status())?
                }
            }
            writeln!(out)?;
            return Ok(());
        }
        Command::SmartDevices => serde_json::to_value(smart::list_devices()?)?,
        Command::Smart { device, allow_wake } => {
            serde_json::to_value(smart::read_device(&device, allow_wake)?)?
        }
        Command::Scan { .. } => unreachable!("scan routed to direct serialization"),
        Command::QuarantineFile {
            folder,
            source,
            approve,
        } => organize::manual_quarantine(&folder, &source, approve.as_deref())?,
        Command::QuarantineBatch {
            folder,
            files,
            approve,
        } => {
            let (report, success) =
                organize::quarantine_batch(&folder, &files, approve.as_deref())?;
            complete = success;
            report
        }
        Command::QuarantineBatchReceipt { folder, receipt } => {
            organize::quarantine_batch_receipt(&folder, &receipt)?
        }
        Command::QuarantineReceipt {
            folder,
            receipt,
            restore,
        } => organize::quarantine_receipt(&folder, &receipt, restore.as_deref())?,
        Command::DuplicateReview {
            root,
            keeper,
            hash,
            candidates,
        } => serde_json::to_value(duplicate::review_keeper(
            &root,
            &keeper,
            &candidates,
            &hash,
            &cancel,
        )?)?,
        Command::SimilarNames {
            root,
            max_entries,
            exclude_directories,
        } => return run_similar_names(root, max_entries, exclude_directories, &cancel),
        Command::Duplicates { root } => serde_json::to_value(duplicate::find_duplicates(
            &scan::scan(&root, &ScanOptions::default(), &cancel)?,
            &cancel,
        ))?,
        Command::Clean {
            root,
            dry_run: _,
            kind,
            category,
            exclude_directories,
            max_entries,
        } => {
            let options = ScanOptions {
                max_entries,
                exclude_directories,
                ..ScanOptions::default()
            };
            let inventory = scan::scan(&root, &options, &cancel)?;
            serde_json::to_value(plan::propose_filtered(
                &inventory,
                plan::ProposalFilter {
                    kind: kind.map(Into::into),
                    file_category: category,
                },
            ))?
        }
        Command::QuarantineCargo {
            project,
            name,
            approve,
        } => cargo_cleanup::quarantine(&project, &name, approve.as_deref())?,
        Command::InspectCargoQuarantine { project, receipt } => {
            cargo_cleanup::inspect(&project, &receipt)?
        }
        Command::InspectPermanentDelete { journal } => {
            serde_json::to_value(permanent_delete::inspect(&journal)?)?
        }
        Command::RestoreCargo { project, receipt } => cargo_cleanup::restore(&project, &receipt)?,
        Command::ReviewPythonCache {
            project,
            cache,
            expect_fingerprint,
        } => {
            let reviewed = match expect_fingerprint {
                Some(expected) => python_cache::revalidate(&project, &cache, &expected)?,
                None => python_cache::preview(&project, &cache)?,
            };
            serde_json::to_value(reviewed)?
        }
        Command::OrganizePreview {
            folder,
            prefix,
            start,
            digits,
            order,
            files,
        } => serde_json::to_value(organize::preview(
            &folder,
            &files,
            &organize::Options {
                prefix: &prefix,
                start,
                digits,
                order: match order {
                    OrganizeOrder::Selection => organize::Order::Selection,
                    OrganizeOrder::Name => organize::Order::Name,
                },
            },
        )?)?,
        Command::OrganizeRename {
            folder,
            source,
            prefix,
            start,
            digits,
            approve,
        } => organize::rename_one(
            &folder,
            &source,
            &organize::Options {
                prefix: &prefix,
                start,
                digits,
                order: organize::Order::Selection,
            },
            approve.as_deref(),
        )?,
        Command::OrganizeBatch {
            folder,
            prefix,
            start,
            digits,
            order,
            approve,
            files,
        } => {
            let (report, success) = organize::rename_batch(
                &folder,
                &files,
                &organize::Options {
                    prefix: &prefix,
                    start,
                    digits,
                    order: match order {
                        OrganizeOrder::Selection => organize::Order::Selection,
                        OrganizeOrder::Name => organize::Order::Name,
                    },
                },
                approve.as_deref(),
            )?;
            complete = success;
            report
        }
        Command::OrganizeBatchReceipt { folder, receipt } => {
            organize::batch_receipt(&folder, &receipt)?
        }
        Command::OrganizeReceipt {
            folder,
            receipt,
            undo,
        } => organize::rename_receipt(&folder, &receipt, undo.as_deref())?,
        Command::Snapshot { root, output } => {
            // Validate the receipt path before scanning or persisting anything.
            let report_path = output.to_str().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "snapshot output path must be valid UTF-8",
                )
            })?;
            let data = Snapshot::from(&scan::scan(&root, &ScanOptions::default(), &cancel)?);
            let parent = output
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."));
            let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
            serde_json::to_writer(&mut tmp, &data)?;
            tmp.flush()?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&output).map_err(|e| e.error)?;
            serde_json::json!({"snapshot": report_path, "complete": data.complete})
        }
        Command::History { store, action } => match action {
            HistoryAction::Record { root } => {
                serde_json::to_value(history::record(&store, &root, &cancel)?)?
            }
            HistoryAction::List { root } => serde_json::to_value(history::list(&store, &root)?)?,
        },
        Command::Catalog { store, action } => match action {
            CatalogAction::Refresh {
                root,
                max_entries,
                allow_partial,
                category_rules_stdin,
            } => {
                let options = ScanOptions {
                    max_entries,
                    ..ScanOptions::default()
                };
                let summary = if category_rules_stdin {
                    use std::io::Read;
                    let mut document = Vec::new();
                    std::io::stdin()
                        .lock()
                        .take(16 * 1024 + 1)
                        .read_to_end(&mut document)?;
                    let rules = pira_core::classify::ExtensionRules::from_json(&document).map_err(
                        |message| std::io::Error::new(std::io::ErrorKind::InvalidData, message),
                    )?;
                    catalog::refresh_with_rules(
                        &store,
                        &root,
                        &options,
                        allow_partial,
                        &cancel,
                        &rules,
                        |_| {},
                    )?
                } else {
                    catalog::refresh(&store, &root, &options, allow_partial, &cancel)?
                };
                serde_json::to_value(summary)?
            }
            CatalogAction::Search {
                root,
                query,
                category,
                limit,
                persian,
                min_bytes,
                max_bytes,
                sort,
            } => serde_json::to_value(catalog::search_with_options(
                &store,
                &root,
                &query,
                catalog::SearchOptions {
                    category,
                    limit,
                    min_bytes,
                    max_bytes,
                    order: sort.into(),
                    mode: if persian {
                        catalog::SearchMode::Persian
                    } else {
                        catalog::SearchMode::Literal
                    },
                },
            )?)?,
        },
        Command::Diff { before, after } => {
            let a: Snapshot = serde_json::from_reader(fs::File::open(before)?)?;
            let b: Snapshot = serde_json::from_reader(fs::File::open(after)?)?;
            serde_json::to_value(snapshot::diff(&a, &b)?)?
        }
        Command::Compare {
            left,
            right,
            summary,
            exclusions,
            scope_report,
        } => {
            if !summary && !scope_report && exclusions.is_empty() {
                serde_json::to_value(compare::compare(&left, &right, &cancel)?)?
            } else {
                let report = compare::report_with_exclusions(&left, &right, &exclusions, &cancel)?;
                if scope_report {
                    serde_json::json!({
                        "summary": report.summary,
                        "scope": report.scope,
                        "regular_files_only": true,
                        "cross_filesystems": false,
                        "content_verified": false
                    })
                } else if summary {
                    serde_json::to_value(report.summary)?
                } else {
                    serde_json::to_value(report.entries)?
                }
            }
        }
        Command::Sync {
            source,
            destination,
            approve,
        } => {
            let (report, success) = sync::run(&source, &destination, approve.as_deref())?;
            complete = success;
            report
        }
        Command::BackupScheduleStatus => {
            let report = backup::timer_status::report();
            complete = report.complete();
            serde_json::to_value(report)?
        }
        Command::BackupSchedulePreview {
            at,
            utc_offset,
            weekdays,
        } => backup::preview_schedule(&at, &utc_offset, weekdays.as_deref())?,
        Command::BackupScheduleSystemd {
            pira,
            source,
            repository,
            password_file,
            at,
            utc_offset,
            weekdays,
            expect_repository_fingerprint,
        } => backup::systemd_schedule_with_options(
            &pira,
            &source,
            &repository,
            &password_file,
            backup::SystemdScheduleOptions {
                at: &at,
                offset: &utc_offset,
                weekdays: weekdays.as_deref(),
                expect_repository_fingerprint: expect_repository_fingerprint.as_deref(),
            },
        )?,
        Command::BackupFingerprint { repository } => backup::repository_fingerprint(&repository)?,
        Command::Backup {
            repository,
            password_file,
            action,
        } => {
            let operation = match &action {
                BackupAction::Init => backup::Operation::Init,
                BackupAction::PreviewCreate { source } => backup::Operation::PreviewCreate(source),
                BackupAction::Create {
                    source,
                    expect_repository_fingerprint: Some(fingerprint),
                } => backup::Operation::CreatePinned {
                    source,
                    fingerprint,
                },
                BackupAction::Create {
                    source,
                    expect_repository_fingerprint: None,
                } => backup::Operation::Create(source),
                BackupAction::List => backup::Operation::List,
                BackupAction::Browse { snapshot, folder } => {
                    backup::Operation::BrowseSnapshot { snapshot, folder }
                }
                BackupAction::RetentionPreview {
                    keep_last,
                    keep_daily,
                    keep_weekly,
                    keep_monthly,
                } => backup::Operation::RetentionPolicyPreview(backup::RetentionPolicy {
                    keep_last: *keep_last,
                    keep_daily: *keep_daily,
                    keep_weekly: *keep_weekly,
                    keep_monthly: *keep_monthly,
                }),
                BackupAction::Check => backup::Operation::Check,
                BackupAction::PreviewRestore {
                    snapshot,
                    destination,
                } => backup::Operation::PreviewRestore {
                    snapshot,
                    destination,
                },
                BackupAction::Restore {
                    snapshot,
                    destination,
                } => backup::Operation::Restore {
                    snapshot,
                    destination,
                },
            };
            backup::run(&repository, &password_file, operation).map_err(|error| {
                // Rust's Result-returning main uses Debug rather than Display.
                // Keep the adapter's typed errors internally and show actionable text here.
                if error
                    .get_ref()
                    .is_some_and(|cause| cause.is::<backup::BackupFailure>())
                {
                    std::io::Error::other(error.to_string())
                } else {
                    error
                }
            })?
        }
        Command::Remote { config, action } => match action {
            RemoteAction::List => remote::list(&config)?,
            RemoteAction::Browse {
                name,
                path,
                known_hosts,
            } => remote::browse(&config, &name, &path, known_hosts.as_deref())?,
            RemoteAction::InspectFile {
                name,
                path,
                known_hosts,
                approve,
                destination,
            } => {
                let plan = remote::ReviewedFile::prepare(&config, &name, &path, &known_hosts)?;
                let plan = match destination {
                    Some(destination) => plan.with_local_destination(&destination)?,
                    None => plan,
                };
                if let Some(approval) = approve {
                    serde_json::to_value(plan.inspect(&approval)?)?
                } else {
                    plan.review()
                }
            }
            RemoteAction::Summarize {
                name,
                folder,
                known_hosts,
                max_entries,
                approve,
            } => {
                let plan = remote::ReviewedFolder::prepare(
                    &config,
                    &name,
                    &folder,
                    &known_hosts,
                    max_entries,
                )?;
                if let Some(approval) = approve {
                    let summary = plan.summarize(&approval)?;
                    complete = summary.is_complete();
                    serde_json::to_value(summary)?
                } else {
                    plan.review()
                }
            }
        },
        Command::Packages { provider, orphans } => {
            let selected = provider.map(|manager| match manager {
                PackageProvider::Dpkg => packages::Manager::Dpkg,
                PackageProvider::Pacman => packages::Manager::Pacman,
            });
            serde_json::to_value(packages::inventory(selected, orphans)?)?
        }
        Command::Doctor { details } => {
            let report = providers::review(&cancel);
            if report.limited {
                eprintln!(
                    "PATH review was limited to {} distinct absolute folders.",
                    report.directories
                );
            }
            if details {
                serde_json::to_value(report)?
            } else {
                serde_json::to_value(report.candidates)?
            }
        }
    };
    finish_report(value, complete)
}
