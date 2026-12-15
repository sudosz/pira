//! Non-destructive comparison; equal sizes are not evidence of equal contents.
use crate::scan::{self, ScanOptions};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Difference {
    LeftOnly,
    RightOnly,
    SizeChanged,
    SameSizeUnverified,
}

#[derive(Debug, Serialize)]
pub struct Entry {
    pub relative_path: PathBuf,
    pub left_bytes: Option<u64>,
    pub right_bytes: Option<u64>,
    pub difference: Difference,
}

pub fn compare(left: &Path, right: &Path, cancel: &AtomicBool) -> io::Result<Vec<Entry>> {
    let options = ScanOptions::default();
    check_cancelled(cancel)?;
    let a = scan::scan(left, &options, cancel)?;
    require_complete(&a, cancel)?;
    let b = scan::scan(right, &options, cancel)?;
    require_complete(&b, cancel)?;
    let mut map = BTreeMap::<PathBuf, (Option<u64>, Option<u64>)>::new();
    for e in a.files {
        check_cancelled(cancel)?;
        if let Ok(p) = e.path.strip_prefix(&a.root) {
            map.entry(p.to_path_buf()).or_default().0 = Some(e.bytes);
        }
    }
    for e in b.files {
        check_cancelled(cancel)?;
        if let Ok(p) = e.path.strip_prefix(&b.root) {
            map.entry(p.to_path_buf()).or_default().1 = Some(e.bytes);
        }
    }
    map.into_iter()
        .map(|(relative_path, (left_bytes, right_bytes))| {
            check_cancelled(cancel)?;
            let difference = match (left_bytes, right_bytes) {
                (Some(_), None) => Difference::LeftOnly,
                (None, Some(_)) => Difference::RightOnly,
                (Some(x), Some(y)) if x != y => Difference::SizeChanged,
                _ => Difference::SameSizeUnverified,
            };
            Ok(Entry {
                relative_path,
                left_bytes,
                right_bytes,
                difference,
            })
        })
        .collect()
}

fn check_cancelled(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "comparison cancelled",
        ))
    } else {
        Ok(())
    }
}

fn require_complete(inventory: &scan::Scan, cancel: &AtomicBool) -> io::Result<()> {
    check_cancelled(cancel)?;
    if inventory.cancelled || inventory.truncated || inventory.error_count > 0 {
        Err(io::Error::other("cannot compare incomplete inventories"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_request_never_starts_inventory() {
        let missing = Path::new("nonexistent-comparison-test-directory");
        let error = compare(missing, missing, &AtomicBool::new(true)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn rejects_incomplete_inventory() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("file"), b"content").unwrap();
        let cancel = AtomicBool::new(false);
        let options = ScanOptions {
            max_entries: 0,
            ..ScanOptions::default()
        };
        let inventory = scan::scan(dir.path(), &options, &cancel).unwrap();
        assert!(inventory.truncated);
        assert_eq!(
            require_complete(&inventory, &cancel)
                .unwrap_err()
                .to_string(),
            "cannot compare incomplete inventories"
        );
    }
}
