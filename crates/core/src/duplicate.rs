use crate::scan::Scan;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs::{self, File},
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

#[cfg(target_os = "linux")]
mod keeper_linux;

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
    let mut h = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let after = file.metadata()?;
    if after.len() != opened.len() || after.modified().ok() != opened.modified().ok() {
        return Err(io::Error::other("file changed during hash"));
    }
    Ok(h.finalize().to_hex().to_string())
}

/// Hash-equal candidates, not authorization to remove a file.
pub fn find_duplicates(scan: &Scan, cancel: &AtomicBool) -> Duplicates {
    find_duplicates_with(scan, cancel, fingerprint)
}
fn find_duplicates_with(
    scan: &Scan,
    cancel: &AtomicBool,
    mut hash_file: impl FnMut(&Path, u64, &AtomicBool) -> io::Result<String>,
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
        #[cfg(unix)]
        let mut inodes = std::collections::HashSet::new();
        for p in paths {
            if cancel.load(Ordering::Relaxed) {
                result.cancelled = true;
                break;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if let Ok(m) = fs::symlink_metadata(p)
                    && !inodes.insert((m.dev(), m.ino()))
                {
                    continue;
                }
            }
            match hash_file(p, bytes, cancel) {
                Ok(hash) => hashes.entry(hash).or_default().push(p.to_path_buf()),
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
    result.groups.sort_by_key(|g| {
        std::cmp::Reverse(g.bytes_per_file.saturating_mul(g.paths.len() as u64 - 1))
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{self, ScanOptions};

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
            fingerprint(path, size, flag)
        });
        assert_eq!(calls, 2);
        assert!(outcome.cancelled);
        assert!(outcome.errors.is_empty());
        assert!(outcome.groups.is_empty());
    }
}
