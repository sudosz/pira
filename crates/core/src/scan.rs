use crate::classify::{Category, classify};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub bytes: u64,
    pub allocated: Option<u64>,
    pub modified_secs: Option<u64>,
    pub category: Category,
    /// Read-only preview provenance, present only in a live eligible Linux scan.
    #[cfg(target_os = "linux")]
    #[serde(skip)]
    pub preview_stamp: Option<std::num::NonZeroU64>,
    /// Exact, transient identity used only by the Linux indexed file actions.
    /// Saved inventories cannot grant authority to move or erase any file.
    #[cfg(target_os = "linux")]
    #[serde(skip)]
    pub indexed_identity: Option<IndexedIdentity>,
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexedIdentity {
    pub(crate) dev: u64,
    pub(crate) ino: u64,
    pub(crate) size: u64,
    pub(crate) mode: u32,
    pub(crate) mtime: (i64, i64),
    pub(crate) ctime: (i64, i64),
}

#[cfg(target_os = "linux")]
impl IndexedIdentity {
    fn from_metadata(info: &fs::Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        (info.is_file() && info.ino() != 0).then(|| Self {
            dev: info.dev(),
            ino: info.ino(),
            size: info.len(),
            mode: info.mode(),
            mtime: (info.mtime(), info.mtime_nsec()),
            ctime: (info.ctime(), info.ctime_nsec()),
        })
    }
}

#[cfg(target_os = "linux")]
impl Entry {
    pub(crate) fn require_indexed_identity(&self, current: IndexedIdentity) -> io::Result<()> {
        if self.path.is_absolute()
            && self.bytes == current.size
            && self.indexed_identity == Some(current)
        {
            return Ok(());
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The indexed file changed or its identity is unavailable. Rescan before reviewing this action.",
        ))
    }
}

/// Exercise the same live scan-to-review boundary used by all three Linux
/// actions, including a deserialized inventory that has no live provenance.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn assert_indexed_review_guard<T: std::fmt::Debug>(
    path: &Path,
    review: impl Fn(&Entry) -> io::Result<T>,
) {
    use std::{fs::FileTimes, time::Duration};

    let read_entry = || {
        let path = path.canonicalize().unwrap();
        scan(
            path.parent().unwrap(),
            &ScanOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap()
        .files
        .into_iter()
        .find(|entry| entry.path == path)
        .unwrap()
    };
    fs::write(path, b"old").unwrap();
    let indexed = read_entry();
    assert!(review(&indexed).is_ok());
    let saved: Entry = serde_json::from_slice(&serde_json::to_vec(&indexed).unwrap()).unwrap();
    assert!(saved.indexed_identity.is_none());
    assert_eq!(
        review(&saved).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );

    // Keep length and mtime identical, but change bytes of the same inode.
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(20));
    fs::write(path, b"new").unwrap();
    fs::File::open(path)
        .unwrap()
        .set_times(FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(
        review(&indexed).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(fs::read(path).unwrap(), b"new");

    // Same-size replacement with a different inode, even with mtime restored.
    let indexed = read_entry();
    assert!(review(&indexed).is_ok());
    let replacement = path.with_file_name("same-size-replacement");
    fs::write(&replacement, b"alt").unwrap();
    fs::File::open(&replacement)
        .unwrap()
        .set_times(FileTimes::new().set_modified(modified))
        .unwrap();
    fs::rename(&replacement, path).unwrap();
    assert_eq!(
        review(&indexed).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(fs::read(path).unwrap(), b"alt");
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scan {
    pub root: PathBuf,
    pub files: Vec<Entry>,
    pub logical_bytes: u64,
    /// Unique inode allocated bytes on Unix; not a guaranteed reclaim estimate.
    pub allocated_bytes: Option<u64>,
    pub category_bytes: BTreeMap<Category, u64>,
    pub directories: u64,
    pub skipped_links: u64,
    #[serde(default)]
    pub excluded_directories: u64,
    pub errors: Vec<String>,
    pub error_count: u64,
    /// Transient details for the live desktop. Existing scan JSON is unchanged.
    #[serde(skip)]
    pub coverage: ScanCoverage,
    pub cancelled: bool,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueKind {
    PermissionDenied,
    ChangedDuringScan,
    Other,
}

#[derive(Debug, Clone)]
pub struct ScanIssue {
    pub kind: IssueKind,
    /// Relative to the reviewed scan root, or absent if not safely attributable.
    pub relative_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct ScanCoverage {
    pub permission_denied: u64,
    pub changed_during_scan: u64,
    pub samples: Vec<ScanIssue>,
}

impl IssueKind {
    fn from_io(kind: Option<io::ErrorKind>) -> Self {
        if kind == Some(io::ErrorKind::PermissionDenied) {
            Self::PermissionDenied
        } else {
            Self::Other
        }
    }
}

pub struct ScanOptions {
    pub max_entries: usize,
    pub cross_filesystems: bool,
    /// Exact directory paths relative to the scan root. Descendants are not visited.
    pub exclude_directories: Vec<PathBuf>,
}
impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            max_entries: 1_000_000,
            cross_filesystems: false,
            exclude_directories: Vec::new(),
        }
    }
}

// Bound work even for directory-only trees or walks returning repeated errors.
const MAX_WALK_ITEMS: usize = 2_000_000;

/// Read-only totals seen so far, never an estimate of the folder's full size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanProgress {
    pub files: usize,
    pub directories: u64,
    pub logical_bytes: u64,
    pub errors: u64,
    /// The walk is over; the existing sort and result preparation may still be running.
    pub walk_finished: bool,
}

impl ScanProgress {
    fn observed(scan: &Scan, files: usize, walk_finished: bool) -> Self {
        Self {
            files,
            directories: scan.directories,
            logical_bytes: scan.logical_bytes,
            errors: scan.error_count,
            walk_finished,
        }
    }
}

pub fn scan(root: &Path, options: &ScanOptions, cancel: &AtomicBool) -> io::Result<Scan> {
    scan_with_progress(root, options, cancel, |_| {})
}

/// Observe counts on the calling worker, without a second walk or per-path events.
/// Deliver sparse snapshots during traversal and one last snapshot before sorting.
pub fn scan_with_progress(
    root: &Path,
    options: &ScanOptions,
    cancel: &AtomicBool,
    observe: impl FnMut(ScanProgress),
) -> io::Result<Scan> {
    scan_bounded(root, options, cancel, MAX_WALK_ITEMS, observe)
}

fn scan_bounded(
    root: &Path,
    options: &ScanOptions,
    cancel: &AtomicBool,
    walk_budget: usize,
    observe: impl FnMut(ScanProgress),
) -> io::Result<Scan> {
    walk_bounded(root, options, cancel, walk_budget, observe, None).map(|(scan, _)| scan)
}

/// The catalog needs relative paths, logical sizes and categories only. Stream
/// those metadata records through the same bounded, non-following walk, without
/// retaining entries, allocation identities or sorting the result in memory.
pub(crate) struct CatalogWalk {
    pub files: usize,
    pub error_count: u64,
    pub cancelled: bool,
    pub truncated: bool,
}

type CatalogSink<'a> = dyn FnMut(&Path, u64, Category) -> io::Result<()> + 'a;

pub(crate) fn stream_catalog(
    root: &Path,
    options: &ScanOptions,
    cancel: &AtomicBool,
    mut sink: impl FnMut(&Path, u64, Category) -> io::Result<()>,
) -> io::Result<CatalogWalk> {
    let (result, files) = walk_bounded(
        root,
        options,
        cancel,
        MAX_WALK_ITEMS,
        |_| {},
        Some(&mut sink),
    )?;
    Ok(CatalogWalk {
        files,
        error_count: result.error_count,
        cancelled: result.cancelled,
        truncated: result.truncated,
    })
}

/// Logical-only metadata summary. Does not retain file paths or allocation
/// identities; hard-link aliases therefore contribute to logical size exactly
/// as in a full scan, but no physical allocation estimate is returned.
#[derive(Debug, Serialize)]
pub struct ScanSummary {
    pub mode: &'static str,
    pub root: PathBuf,
    pub files: usize,
    pub directories: u64,
    pub logical_bytes: u64,
    pub allocated_bytes: Option<u64>,
    pub category_bytes: BTreeMap<Category, u64>,
    pub skipped_links: u64,
    pub excluded_directories: u64,
    pub errors: Vec<String>,
    pub error_count: u64,
    pub cancelled: bool,
    pub truncated: bool,
}

/// Explicit sharing schema: contains neither source paths nor raw error strings.
/// Counts describe the bounded walk, not an estimate of unvisited contents.
#[derive(Debug, Serialize)]
pub struct ShareScanSummary {
    pub schema_version: u32,
    pub mode: &'static str,
    pub paths_omitted: bool,
    pub files: usize,
    pub directories: u64,
    pub logical_bytes: u64,
    pub allocated_bytes: Option<u64>,
    pub category_bytes: BTreeMap<Category, u64>,
    pub skipped_links: u64,
    pub excluded_directories: u64,
    pub error_count: u64,
    pub permission_denied: u64,
    pub changed_during_scan: u64,
    pub other_errors: u64,
    pub cancelled: bool,
    pub truncated: bool,
    pub max_entries: usize,
    pub cross_filesystems: bool,
}

pub fn summarize(
    root: &Path,
    options: &ScanOptions,
    cancel: &AtomicBool,
) -> io::Result<ScanSummary> {
    summarize_with_coverage(root, options, cancel).map(|(summary, _)| summary)
}

pub fn summarize_for_sharing(
    root: &Path,
    options: &ScanOptions,
    cancel: &AtomicBool,
) -> io::Result<ShareScanSummary> {
    let (summary, coverage) = summarize_with_coverage(root, options, cancel)?;
    Ok(ShareScanSummary {
        schema_version: 1,
        mode: "logical_share_summary",
        paths_omitted: true,
        files: summary.files,
        directories: summary.directories,
        logical_bytes: summary.logical_bytes,
        allocated_bytes: None,
        category_bytes: summary.category_bytes,
        skipped_links: summary.skipped_links,
        excluded_directories: summary.excluded_directories,
        error_count: summary.error_count,
        permission_denied: coverage.permission_denied,
        changed_during_scan: coverage.changed_during_scan,
        other_errors: summary
            .error_count
            .saturating_sub(coverage.permission_denied)
            .saturating_sub(coverage.changed_during_scan),
        cancelled: summary.cancelled,
        truncated: summary.truncated,
        max_entries: options.max_entries,
        cross_filesystems: options.cross_filesystems,
    })
}

fn summarize_with_coverage(
    root: &Path,
    options: &ScanOptions,
    cancel: &AtomicBool,
) -> io::Result<(ScanSummary, ScanCoverage)> {
    let mut logical_bytes = 0u64;
    let mut categories = BTreeMap::<Category, u64>::new();
    let mut aggregate = |_: &Path, bytes: u64, category: Category| {
        logical_bytes = logical_bytes.saturating_add(bytes);
        let total = categories.entry(category).or_default();
        *total = total.saturating_add(bytes);
        Ok(())
    };
    let (result, files) = walk_bounded(
        root,
        options,
        cancel,
        MAX_WALK_ITEMS,
        |_| {},
        Some(&mut aggregate),
    )?;
    Ok((
        ScanSummary {
            mode: "logical_summary",
            root: result.root,
            files,
            directories: result.directories,
            logical_bytes,
            allocated_bytes: None,
            category_bytes: categories,
            skipped_links: result.skipped_links,
            excluded_directories: result.excluded_directories,
            errors: result.errors,
            error_count: result.error_count,
            cancelled: result.cancelled,
            truncated: result.truncated,
        },
        result.coverage,
    ))
}

fn walk_bounded(
    root: &Path,
    options: &ScanOptions,
    cancel: &AtomicBool,
    walk_budget: usize,
    mut observe: impl FnMut(ScanProgress),
    mut catalog_sink: Option<&mut CatalogSink<'_>>,
) -> io::Result<(Scan, usize)> {
    let excludes: HashSet<PathBuf> = options
        .exclude_directories
        .iter()
        .map(|path| {
            let mut relative = PathBuf::new();
            for part in path.components() {
                if let Component::Normal(name) = part {
                    relative.push(name);
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "exclusions must be relative directory paths inside the scan root",
                    ));
                }
            }
            if relative.as_os_str().is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the scan root cannot be excluded",
                ));
            }
            Ok(relative)
        })
        .collect::<io::Result<_>>()?;
    let root_metadata = fs::symlink_metadata(root)?;
    if !root_metadata.is_dir() || root_metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "select a real directory",
        ));
    }
    let root = fs::canonicalize(root)?;
    let mut result = Scan {
        root: root.clone(),
        files: Vec::new(),
        logical_bytes: 0,
        allocated_bytes: if cfg!(unix) { Some(0) } else { None },
        category_bytes: BTreeMap::new(),
        directories: 0,
        skipped_links: 0,
        excluded_directories: 0,
        errors: Vec::new(),
        error_count: 0,
        coverage: ScanCoverage::default(),
        cancelled: false,
        truncated: false,
    };
    #[cfg(unix)]
    let mut seen = HashSet::new();
    #[cfg(not(unix))]
    let _seen: HashSet<(u64, u64)> = HashSet::new();
    let mut walk = WalkDir::new(&root)
        .follow_links(false)
        .follow_root_links(false)
        .same_file_system(!options.cross_filesystems)
        .into_iter();
    let mut remaining = walk_budget;
    let mut files = 0;
    observe(ScanProgress::default());
    loop {
        // Check cancellation before asking the walker for more filesystem I/O.
        if cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            break;
        }
        if remaining == 0 {
            result.truncated = true;
            break;
        }
        let visited = walk_budget - remaining;
        if visited == 1 || (visited != 0 && visited.is_multiple_of(64)) {
            observe(ScanProgress::observed(&result, files, false));
            // The observer may request cancellation; do not start another read.
            if cancel.load(Ordering::Relaxed) {
                result.cancelled = true;
                break;
            }
        }
        let Some(item) = walk.next() else {
            break;
        };
        remaining -= 1;
        let entry = match item {
            Ok(e) => e,
            Err(e) => {
                record_error(
                    &mut result,
                    e.path(),
                    IssueKind::from_io(e.io_error().map(io::Error::kind)),
                    || e.to_string(),
                );
                continue;
            }
        };
        if entry.file_type().is_symlink() {
            result.skipped_links += 1;
            continue;
        }
        if entry.file_type().is_dir() {
            if !excludes.is_empty()
                && entry.depth() > 0
                && entry
                    .path()
                    .strip_prefix(&root)
                    .is_ok_and(|relative| excludes.contains(relative))
            {
                walk.skip_current_dir();
                result.excluded_directories += 1;
                continue;
            }
            result.directories += 1;
            continue;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        if files >= options.max_entries {
            result.truncated = true;
            break;
        }
        let meta = match fs::symlink_metadata(entry.path()) {
            Ok(m) if m.is_file() && !m.file_type().is_symlink() => m,
            Ok(_) => {
                record_error(
                    &mut result,
                    Some(entry.path()),
                    IssueKind::ChangedDuringScan,
                    || "file changed during scan".into(),
                );
                continue;
            }
            Err(e) => {
                record_error(
                    &mut result,
                    Some(entry.path()),
                    IssueKind::from_io(Some(e.kind())),
                    || format!("{}: {e}", entry.path().display()),
                );
                continue;
            }
        };
        let bytes = meta.len();
        let category = classify(entry.path());
        if let Some(sink) = catalog_sink.as_deref_mut() {
            // A sink error ends the walk immediately; its caller owns rollback.
            let relative = entry.path().strip_prefix(&root).map_err(io::Error::other)?;
            sink(relative, bytes, category)?;
            files += 1;
            continue;
        }
        #[cfg(unix)]
        let allocated = {
            use std::os::unix::fs::MetadataExt;
            let n = meta.blocks().saturating_mul(512);
            if seen.insert((meta.dev(), meta.ino())) {
                result.allocated_bytes =
                    result.allocated_bytes.map(|total| total.saturating_add(n));
            }
            Some(n)
        };
        #[cfg(not(unix))]
        let allocated = None;
        let modified_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|t| t.as_secs());
        result.logical_bytes = result.logical_bytes.saturating_add(bytes);
        let total = result.category_bytes.entry(category).or_insert(0);
        *total = total.saturating_add(bytes);
        result.files.push(Entry {
            #[cfg(target_os = "linux")]
            preview_stamp: crate::file_preview::scan_stamp(entry.path(), &meta),
            #[cfg(target_os = "linux")]
            indexed_identity: IndexedIdentity::from_metadata(&meta),
            path: entry.into_path(),
            bytes,
            allocated,
            modified_secs,
            category,
        });
        files += 1;
    }
    observe(ScanProgress::observed(&result, files, true));
    result
        .files
        .sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    Ok((result, files))
}
fn record_error(
    result: &mut Scan,
    path: Option<&Path>,
    kind: IssueKind,
    message: impl FnOnce() -> String,
) {
    result.error_count += 1;
    let group_count = match kind {
        IssueKind::PermissionDenied => {
            result.coverage.permission_denied += 1;
            result.coverage.permission_denied
        }
        IssueKind::ChangedDuringScan => {
            result.coverage.changed_during_scan += 1;
            result.coverage.changed_during_scan
        }
        IssueKind::Other => result
            .error_count
            .saturating_sub(result.coverage.permission_denied)
            .saturating_sub(result.coverage.changed_during_scan),
    };
    // Bound samples per cause without a per-error search. Legacy JSON is unchanged.
    if group_count <= 32 {
        let relative_path = path
            .and_then(|path| path.strip_prefix(&result.root).ok())
            .map(Path::to_path_buf);
        result.coverage.samples.push(ScanIssue {
            kind,
            relative_path,
        });
    }
    if result.errors.len() < 100 {
        result.errors.push(message());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_scan_sorts_by_size_descending_then_exact_path() {
        let root = tempfile::tempdir().unwrap();
        for (name, contents) in [
            ("z-large", "12345"),
            ("z-small", "abc"),
            ("a-small", "xyz"),
            ("a-empty", ""),
        ] {
            std::fs::write(root.path().join(name), contents).unwrap();
        }
        let inventory = scan(
            root.path(),
            &ScanOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let names: Vec<_> = inventory
            .files
            .iter()
            .map(|entry| entry.path.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names, ["z-large", "a-small", "z-small", "a-empty"]);
        assert_eq!(inventory.logical_bytes, 11);
    }

    #[test]
    fn logical_only_summary_has_identical_totals_and_coverage_without_file_rows() {
        let area = tempfile::tempdir().unwrap();
        let root = area.path();
        fs::create_dir(root.join("excluded")).unwrap();
        fs::write(root.join("a.PNG"), b"abc").unwrap();
        fs::write(root.join("ب.txt"), b"de").unwrap();
        fs::write(root.join("excluded/skip.txt"), b"do not count").unwrap();
        #[cfg(unix)]
        {
            fs::hard_link(root.join("a.PNG"), root.join("alias.PNG")).unwrap();
            std::os::unix::fs::symlink(root.join("a.PNG"), root.join("link.PNG")).unwrap();
        }
        for max_entries in [1, 100] {
            let opts = ScanOptions {
                max_entries,
                exclude_directories: vec!["excluded".into()],
                ..Default::default()
            };
            let cancel = AtomicBool::new(false);
            let full = scan(root, &opts, &cancel).unwrap();
            let summary = summarize(root, &opts, &cancel).unwrap();
            assert_eq!(summary.files, full.files.len());
            assert_eq!(summary.logical_bytes, full.logical_bytes);
            assert_eq!(summary.category_bytes, full.category_bytes);
            assert_eq!(summary.directories, full.directories);
            assert_eq!(summary.skipped_links, full.skipped_links);
            assert_eq!(summary.excluded_directories, full.excluded_directories);
            assert_eq!(summary.error_count, full.error_count);
            assert_eq!(summary.cancelled, full.cancelled);
            assert_eq!(summary.truncated, full.truncated);
            assert_eq!(summary.allocated_bytes, None);
        }
        let cancelled = summarize(root, &ScanOptions::default(), &AtomicBool::new(true)).unwrap();
        assert!(cancelled.cancelled && cancelled.files == 0);
    }

    #[test]
    fn catalog_stream_matches_scan_metadata_and_stops_on_cancel_or_sink_failure() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("nested")).unwrap();
        fs::create_dir(root.path().join("excluded")).unwrap();
        fs::write(root.path().join("nested/گزارش.txt"), b"abc").unwrap();
        fs::write(root.path().join("photo.png"), b"image").unwrap();
        fs::write(root.path().join("excluded/ignore.txt"), b"secret").unwrap();
        fs::hard_link(root.path().join("photo.png"), root.path().join("alias.png")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.path().join("excluded"), root.path().join("link")).unwrap();
        let options = ScanOptions {
            exclude_directories: vec![PathBuf::from("excluded")],
            ..ScanOptions::default()
        };
        let cancel = AtomicBool::new(false);
        let full = scan(root.path(), &options, &cancel).unwrap();
        let expected: BTreeMap<_, _> = full
            .files
            .iter()
            .map(|entry| {
                (
                    entry.path.strip_prefix(&full.root).unwrap().to_owned(),
                    (entry.bytes, entry.category),
                )
            })
            .collect();
        let mut actual = BTreeMap::new();
        let walk = stream_catalog(root.path(), &options, &cancel, |path, size, category| {
            assert!(actual.insert(path.to_owned(), (size, category)).is_none());
            Ok(())
        })
        .unwrap();
        assert_eq!(expected, actual);
        assert_eq!(walk.files, 3);
        assert_eq!(walk.error_count, full.error_count);
        assert!(!walk.cancelled && !walk.truncated);

        let mut count = 0;
        let walk = stream_catalog(root.path(), &options, &cancel, |_, _, _| {
            count += 1;
            cancel.store(true, Ordering::Relaxed);
            Ok(())
        })
        .unwrap();
        assert_eq!(count, 1);
        assert_eq!(walk.files, 1);
        assert!(walk.cancelled);
        cancel.store(false, Ordering::Relaxed);
        let mut count = 0;
        let error = stream_catalog(root.path(), &options, &cancel, |_, _, _| {
            count += 1;
            Err(io::Error::other("sink failed"))
        })
        .err()
        .unwrap();
        assert_eq!(count, 1);
        assert_eq!(error.to_string(), "sink failed");

        let limited = ScanOptions {
            max_entries: 1,
            ..options
        };
        let mut count = 0;
        let walk = stream_catalog(root.path(), &limited, &cancel, |_, _, _| {
            count += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!((count, walk.files), (1, 1));
        assert!(walk.truncated);
    }

    #[test]
    fn details_are_bounded_relative_and_never_added_to_scan_json() {
        let root = tempfile::tempdir().unwrap();
        let mut result = scan(
            root.path(),
            &ScanOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(result.error_count, 0);
        assert_eq!(result.coverage.permission_denied, 0);
        assert!(result.coverage.samples.is_empty());

        let inside = result.root.join("گزارش");
        let mut formatted = 0;
        record_error(
            &mut result,
            Some(&inside),
            IssueKind::ChangedDuringScan,
            || {
                formatted += 1;
                "file changed during scan".into()
            },
        );
        let outside = result.root.with_extension("outside");
        for _ in 0..105 {
            record_error(
                &mut result,
                Some(&outside),
                IssueKind::PermissionDenied,
                || {
                    formatted += 1;
                    "legacy error".into()
                },
            );
        }
        assert_eq!(result.error_count, 106);
        assert_eq!(result.coverage.permission_denied, 105);
        assert_eq!(result.coverage.changed_during_scan, 1);
        assert_eq!(result.coverage.samples.len(), 33);
        assert_eq!(
            result.coverage.samples[0].kind,
            IssueKind::ChangedDuringScan
        );
        assert_eq!(
            result.coverage.samples[0].relative_path.as_deref(),
            Some(Path::new("گزارش"))
        );
        assert!(result.coverage.samples[1].relative_path.is_none());
        assert_eq!(result.errors.len(), 100);
        assert_eq!(formatted, 100);
        let json = serde_json::to_value(&result).unwrap();
        assert!(json.get("coverage").is_none());
        assert_eq!(json["error_count"], 106);
        assert_eq!(json["errors"].as_array().unwrap().len(), 100);
        let legacy: Scan = serde_json::from_value(json).unwrap();
        assert!(legacy.coverage.samples.is_empty());
        assert_eq!(legacy.error_count, 106);
    }

    #[test]
    fn scan_budget_bounds_directory_only_walks_and_honors_precancellation() {
        let root = tempfile::tempdir().unwrap();
        for index in 0..12 {
            fs::create_dir(root.path().join(format!("empty-{index}"))).unwrap();
        }
        let limited = scan_bounded(
            root.path(),
            &ScanOptions::default(),
            &AtomicBool::new(false),
            4,
            |_| {},
        )
        .unwrap();
        assert!(limited.truncated);
        assert!(!limited.cancelled);
        assert!(limited.files.is_empty());
        assert_eq!(limited.directories, 4);
        let cancelled = scan_bounded(
            root.path(),
            &ScanOptions::default(),
            &AtomicBool::new(true),
            4,
            |_| {},
        )
        .unwrap();
        assert!(cancelled.cancelled);
        assert!(!cancelled.truncated);
        assert_eq!(cancelled.directories, 0);
    }

    #[test]
    fn observer_reports_measured_partial_and_final_counts_without_changing_the_walk() {
        let root = tempfile::tempdir().unwrap();
        let child = root.path().join("child");
        fs::create_dir(&child).unwrap();
        for index in 0..130 {
            fs::write(child.join(format!("{index}.txt")), b"data").unwrap();
        }
        let cancel = AtomicBool::new(false);
        let mut observed = Vec::new();
        let result = scan_with_progress(root.path(), &ScanOptions::default(), &cancel, |event| {
            observed.push(event);
        })
        .unwrap();
        assert_eq!(observed.first(), Some(&ScanProgress::default()));
        assert_eq!(
            observed.last(),
            Some(&ScanProgress::observed(&result, result.files.len(), true))
        );
        assert_eq!(observed.len(), 5); // initial, first entry, 64, 128 and final
        assert!(observed[..4].iter().all(|event| !event.walk_finished));
        assert!(observed[2].files > 0 && observed[2].files < result.files.len());
        assert!(observed.windows(2).all(|pair| {
            pair[0].files <= pair[1].files
                && pair[0].directories <= pair[1].directories
                && pair[0].logical_bytes <= pair[1].logical_bytes
        }));
        assert_eq!(result.files.len(), 130);
        assert_eq!(result.directories, 2);
        assert_eq!(result.logical_bytes, 520);
        assert!(!result.cancelled);
        let original = scan(root.path(), &ScanOptions::default(), &cancel).unwrap();
        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            serde_json::to_value(&original).unwrap(),
        );
    }

    #[test]
    fn observer_can_stop_before_the_next_filesystem_read() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("untouched.txt"), b"data").unwrap();
        let cancel = AtomicBool::new(false);
        let result = scan_with_progress(root.path(), &ScanOptions::default(), &cancel, |event| {
            if event.directories == 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();
        assert!(result.cancelled);
        assert!(result.files.is_empty());
        assert_eq!(result.directories, 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn denied_subtree_is_reported_once_by_the_normal_unprivileged_walk() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let denied = root.path().join("پوشه-بسته");
        fs::create_dir(&denied).unwrap();
        fs::write(denied.join("hidden.txt"), b"untouched").unwrap();
        fs::write(root.path().join("visible.txt"), b"shown").unwrap();
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
        // Root or DAC override makes the permission fixture nonrepresentative.
        let bypassed = fs::read_dir(&denied).is_ok();
        let result = scan(
            root.path(),
            &ScanOptions::default(),
            &AtomicBool::new(false),
        );
        let shared = summarize_for_sharing(
            root.path(),
            &ScanOptions::default(),
            &AtomicBool::new(false),
        );
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o700)).unwrap();
        if bypassed {
            eprintln!("permission fixture skipped: effective account can bypass mode 000");
            return;
        }
        let shared = shared.unwrap();
        let output = serde_json::to_string(&shared).unwrap();
        assert!(!output.contains("پوشه-بسته"));
        assert!(!output.contains("hidden.txt"));
        assert!(!output.contains("visible.txt"));
        assert!(!output.contains(root.path().to_str().unwrap()));
        assert_eq!(shared.error_count, 1);
        assert_eq!(shared.permission_denied, 1);
        assert_eq!(shared.changed_during_scan, 0);
        assert_eq!(shared.other_errors, 0);
        assert_eq!(shared.logical_bytes, 5);
        let result = result.unwrap();
        assert_eq!(result.files.len(), 1);
        assert!(result.files[0].path.ends_with("visible.txt"));
        assert_eq!(result.error_count, 1);
        assert_eq!(result.coverage.permission_denied, 1);
        assert_eq!(result.coverage.samples.len(), 1);
        assert_eq!(result.coverage.samples[0].kind, IssueKind::PermissionDenied);
        assert_eq!(
            result.coverage.samples[0].relative_path.as_deref(),
            Some(Path::new("پوشه-بسته"))
        );
        assert_eq!(fs::read(denied.join("hidden.txt")).unwrap(), b"untouched");
        let complete = scan(
            root.path(),
            &ScanOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(complete.files.len(), 2);
        assert_eq!(complete.error_count, 0);
        assert!(complete.coverage.samples.is_empty());
    }
}
