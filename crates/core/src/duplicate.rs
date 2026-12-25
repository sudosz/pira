use crate::scan::Scan;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Serialize)]
pub struct Group {
    pub bytes_per_file: u64,
    pub hash: String,
    pub paths: Vec<PathBuf>,
}
#[derive(Debug, Default, Serialize)]
pub struct Duplicates {
    pub groups: Vec<Group>,
    pub errors: Vec<String>,
    pub cancelled: bool,
    pub scan_complete: bool,
}

/// A live, selected keeper review only; never permission to delete an entry.
#[derive(Debug, Serialize)]
pub struct KeeperReview {
    pub state: &'static str,
    pub root: PathBuf,
    pub keeper: PathBuf,
    pub byte_equal_to_keeper: Vec<PathBuf>,
    pub bytes_per_file: u64,
    pub candidate_group_hash: String,
    pub removal_authorized: bool,
}

mod trash;
pub use trash::{DuplicateTrashReview, apply_trash, protected_trash_candidate, review_trash};

#[cfg(target_os = "linux")]
mod candidate_linux;
#[cfg(target_os = "linux")]
mod keeper_linux;

#[cfg(any(not(target_os = "linux"), test))]
use std::fs;

/// Verify the selected files against an explicit keeper and candidate hash.
/// The result describes checked live files, not old scan identities or future state.
pub fn review_keeper(
    root: &Path,
    keeper: &Path,
    candidates: &[PathBuf],
    expected_hash: &str,
    cancel: &AtomicBool,
) -> io::Result<KeeperReview> {
    #[cfg(target_os = "linux")]
    {
        keeper_linux::review(root, keeper, candidates, expected_hash, cancel)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (root, keeper, candidates, expected_hash, cancel);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "duplicate keeper review currently requires Linux",
        ))
    }
}

#[cfg(not(target_os = "linux"))]
fn fingerprint(path: &Path, expected: u64, cancel: &AtomicBool) -> io::Result<String> {
    let before = fs::symlink_metadata(path)?;
    if !before.is_file() || before.file_type().is_symlink() || before.len() != expected {
        return Err(io::Error::other("file changed since scan"));
    }
    let mut file = File::open(path)?;
    let opened = file.metadata()?;
    if opened.len() != before.len() || opened.modified().ok() != before.modified().ok() {
        return Err(io::Error::other("file changed while opening"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (opened.dev(), opened.ino()) != (before.dev(), before.ino()) {
            return Err(io::Error::other("file identity changed"));
        }
    }
    let hash = hash_contents(&mut file, expected, cancel)?;
    let after = file.metadata()?;
    if after.len() != opened.len() || after.modified().ok() != opened.modified().ok() {
        return Err(io::Error::other("file changed during hash"));
    }
    Ok(hash)
}

fn hash_contents(file: &mut File, mut remaining: u64, cancel: &AtomicBool) -> io::Result<String> {
    let mut hash = blake3::Hasher::new();
    let mut data = [0; 64 * 1024];
    while remaining > 0 {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let limit = remaining.min(data.len() as u64) as usize;
        let bytes = file.read(&mut data[..limit])?;
        if bytes == 0 {
            return Err(io::Error::other("file length changed during hash"));
        }
        hash.update(&data[..bytes]);
        remaining -= bytes as u64;
    }
    Ok(hash.finalize().to_hex().to_string())
}

/// Hash-equal candidates, not authorization to remove a file.
pub fn find_duplicates(scan: &Scan, cancel: &AtomicBool) -> Duplicates {
    #[cfg(target_os = "linux")]
    {
        use candidate_linux::Scope;

        let mut scope = None;
        let mut result = find_duplicates_with(scan, cancel, |path, bytes, cancel| {
            let scope = scope.get_or_insert_with(|| Scope::open(&scan.root));
            match scope {
                Ok(scope) => scope.hash(path, bytes, cancel),
                Err(_) => Ok(None), // Report an unavailable root once below.
            }
        });
        if !result.cancelled {
            let failure = match scope {
                Some(Ok(scope)) => scope.check_root().err(),
                Some(Err(error)) => Some(error),
                None => None,
            };
            if let Some(error) = failure {
                result.groups.clear();
                result
                    .errors
                    .push(format!("Duplicate scan scope unavailable: {error}"));
                result.scan_complete = false;
            }
        }
        result
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut inodes = HashSetForCandidates::default();
        find_duplicates_with(scan, cancel, |path, size, cancel| {
            if inodes.already_seen(path) {
                Ok(None)
            } else {
                fingerprint(path, size, cancel).map(Some)
            }
        })
    }
}
#[cfg(not(target_os = "linux"))]
#[derive(Default)]
struct HashSetForCandidates {
    #[cfg(unix)]
    seen: std::collections::HashSet<(u64, u64)>,
}

#[cfg(not(target_os = "linux"))]
impl HashSetForCandidates {
    fn already_seen(&mut self, _path: &Path) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            fs::symlink_metadata(_path)
                .is_ok_and(|metadata| !self.seen.insert((metadata.dev(), metadata.ino())))
        }
        #[cfg(not(unix))]
        false
    }
}

fn find_duplicates_with(
    scan: &Scan,
    cancel: &AtomicBool,
    mut hash_file: impl FnMut(&Path, u64, &AtomicBool) -> io::Result<Option<String>>,
) -> Duplicates {
    let mut result = Duplicates {
        scan_complete: !scan.cancelled && !scan.truncated && scan.error_count == 0,
        ..Duplicates::default()
    };
    let mut by_size = BTreeMap::<u64, Vec<&Path>>::new();
    for entry in &scan.files {
        if cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            return result;
        }
        if entry.bytes > 0 {
            by_size.entry(entry.bytes).or_default().push(&entry.path);
        }
    }
    for (bytes, paths) in by_size {
        if cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            break;
        }
        if paths.len() < 2 {
            continue;
        }
        let mut hashes = BTreeMap::<String, Vec<PathBuf>>::new();
        for p in paths {
            if cancel.load(Ordering::Relaxed) {
                result.cancelled = true;
                break;
            }
            match hash_file(p, bytes, cancel) {
                Ok(Some(hash)) => hashes.entry(hash).or_default().push(p.to_path_buf()),
                Ok(None) => {}
                Err(err)
                    if err.kind() == io::ErrorKind::Interrupted
                        && cancel.load(Ordering::Relaxed) =>
                {
                    result.cancelled = true;
                    break;
                }
                Err(err) => result.errors.push(format!("{}: {err}", p.display())),
            }
        }
        for (hash, paths) in hashes {
            if paths.len() > 1 {
                result.groups.push(Group {
                    bytes_per_file: bytes,
                    hash,
                    paths,
                });
            }
        }
    }
    result.cancelled |= cancel.load(Ordering::Relaxed);
    if result.cancelled {
        result.groups.clear();
    }
    result.scan_complete &= !result.cancelled && result.errors.is_empty();
    result.groups.sort_by_key(|g| {
        std::cmp::Reverse(g.bytes_per_file.saturating_mul(g.paths.len() as u64 - 1))
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{self, ScanOptions};

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_entry_marks_duplicate_coverage_partial() {
        let area = tempfile::tempdir().unwrap();
        for file in ["a", "b", "gone"] {
            fs::write(area.path().join(file), b"same").unwrap();
        }
        let cancel = AtomicBool::new(false);
        let scan = scan::scan(area.path(), &ScanOptions::default(), &cancel).unwrap();
        fs::remove_file(area.path().join("gone")).unwrap();
        let outcome = find_duplicates(&scan, &cancel);
        assert!(!outcome.scan_complete);
        assert_eq!(outcome.errors.len(), 1);
        assert_eq!(outcome.groups.len(), 1);
        assert_eq!(outcome.groups[0].paths.len(), 2);
        assert!(!outcome.cancelled);
    }

    #[test]
    fn cancellation_during_final_hash_is_not_a_file_error() {
        let fixture = tempfile::tempdir().unwrap();
        fs::write(fixture.path().join("a"), b"same").unwrap();
        fs::write(fixture.path().join("b"), b"same").unwrap();
        let cancel = AtomicBool::new(false);
        let scan = scan::scan(fixture.path(), &ScanOptions::default(), &cancel).unwrap();
        let mut calls = 0;
        let outcome = find_duplicates_with(&scan, &cancel, |path, size, flag| {
            calls += 1;
            if calls == 2 {
                flag.store(true, Ordering::Relaxed);
            }
            let mut file = File::open(path)?;
            hash_contents(&mut file, size, flag).map(Some)
        });
        assert_eq!(calls, 2);
        assert!(outcome.cancelled);
        assert!(!outcome.scan_complete);
        assert!(outcome.errors.is_empty());
        assert!(outcome.groups.is_empty());
    }
}
