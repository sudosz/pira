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
    pub cancelled: bool,
    pub truncated: bool,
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

pub fn scan(root: &Path, options: &ScanOptions, cancel: &AtomicBool) -> io::Result<Scan> {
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
    while let Some(item) = walk.next() {
        if cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            break;
        }
        let entry = match item {
            Ok(e) => e,
            Err(e) => {
                record_error(&mut result, e.to_string());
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
        if result.files.len() >= options.max_entries {
            result.truncated = true;
            break;
        }
        let meta = match fs::symlink_metadata(entry.path()) {
            Ok(m) if m.is_file() && !m.file_type().is_symlink() => m,
            Ok(_) => {
                record_error(&mut result, "file changed during scan".into());
                continue;
            }
            Err(e) => {
                record_error(&mut result, format!("{}: {e}", entry.path().display()));
                continue;
            }
        };
        let bytes = meta.len();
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
        let category = classify(entry.path());
        let modified_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|t| t.as_secs());
        result.logical_bytes = result.logical_bytes.saturating_add(bytes);
        let total = result.category_bytes.entry(category).or_insert(0);
        *total = total.saturating_add(bytes);
        result.files.push(Entry {
            path: entry.into_path(),
            bytes,
            allocated,
            modified_secs,
            category,
        });
    }
    result
        .files
        .sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then(a.path.cmp(&b.path)));
    Ok(result)
}
fn record_error(result: &mut Scan, error: String) {
    result.error_count += 1;
    if result.errors.len() < 100 {
        result.errors.push(error);
    }
}
