//! Non-destructive comparison; equal sizes are not evidence of equal contents.
use crate::scan::{self, ScanOptions};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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

/// Logical-byte totals for a single metadata comparison status.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct GroupSummary {
    pub paths: u64,
    pub first_bytes: u64,
    pub second_bytes: u64,
}

impl GroupSummary {
    fn add(&mut self, entry: &Entry) -> io::Result<()> {
        let add = |value: u64, extra: u64| {
            value
                .checked_add(extra)
                .ok_or_else(|| io::Error::other("comparison totals exceed supported range"))
        };
        self.paths = add(self.paths, 1)?;
        self.first_bytes = add(self.first_bytes, entry.left_bytes.unwrap_or(0))?;
        self.second_bytes = add(self.second_bytes, entry.right_bytes.unwrap_or(0))?;
        Ok(())
    }
}

/// Exact counts and logical bytes derived from a complete comparison snapshot.
/// Equal sizes remain unverified; none of these totals estimates reclaimable space.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub first_only: GroupSummary,
    pub second_only: GroupSummary,
    pub different_size: GroupSummary,
    pub same_size_unverified: GroupSummary,
}

#[derive(Debug)]
pub struct Report {
    pub entries: Vec<Entry>,
    pub summary: Summary,
}

pub fn summarize(entries: &[Entry], cancel: &AtomicBool) -> io::Result<Summary> {
    let mut summary = Summary::default();
    check_cancelled(cancel)?;
    for (index, entry) in entries.iter().enumerate() {
        if index % 128 == 0 {
            check_cancelled(cancel)?;
        }
        match entry.difference {
            Difference::LeftOnly => &mut summary.first_only,
            Difference::RightOnly => &mut summary.second_only,
            Difference::SizeChanged => &mut summary.different_size,
            Difference::SameSizeUnverified => &mut summary.same_size_unverified,
        }
        .add(entry)?;
    }
    check_cancelled(cancel)?;
    Ok(summary)
}

/// Produce one immutable result for the desktop without rescanning or reading bytes.
pub fn report(left: &Path, right: &Path, cancel: &AtomicBool) -> io::Result<Report> {
    let entries = compare(left, right, cancel)?;
    let summary = summarize(&entries, cancel)?;
    Ok(Report { entries, summary })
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
    fn summary_keeps_both_sides_and_does_not_claim_equal_content() {
        let left = tempfile::tempdir().unwrap();
        let right = tempfile::tempdir().unwrap();
        for (root, name, bytes) in [
            (left.path(), "first-only", &b"abc"[..]),
            (right.path(), "second-only", &b"xy"[..]),
            (left.path(), "changed", &b"a"[..]),
            (right.path(), "changed", &b"abcd"[..]),
            (left.path(), "same-size", &b"abc"[..]),
            (right.path(), "same-size", &b"XYZ"[..]),
            (left.path(), "empty", &b""[..]),
        ] {
            std::fs::write(root.join(name), bytes).unwrap();
        }
        let cancel = AtomicBool::new(false);
        let result = report(left.path(), right.path(), &cancel).unwrap();
        assert_eq!(result.entries.len(), 5);
        assert_eq!(
            result.summary.first_only,
            GroupSummary {
                paths: 2,
                first_bytes: 3,
                second_bytes: 0
            }
        );
        assert_eq!(
            result.summary.second_only,
            GroupSummary {
                paths: 1,
                first_bytes: 0,
                second_bytes: 2
            }
        );
        assert_eq!(
            result.summary.different_size,
            GroupSummary {
                paths: 1,
                first_bytes: 1,
                second_bytes: 4
            }
        );
        assert_eq!(
            result.summary.same_size_unverified,
            GroupSummary {
                paths: 1,
                first_bytes: 3,
                second_bytes: 3
            }
        );
        assert_eq!(
            std::fs::read(left.path().join("same-size")).unwrap(),
            b"abc"
        );
        assert_eq!(
            std::fs::read(right.path().join("same-size")).unwrap(),
            b"XYZ"
        );
        assert_eq!(summarize(&[], &cancel).unwrap(), Summary::default());
        assert_eq!(
            summarize(&result.entries, &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn summary_rejects_overflow_instead_of_wrapping() {
        let entries = [
            Entry {
                relative_path: "a".into(),
                left_bytes: Some(u64::MAX),
                right_bytes: None,
                difference: Difference::LeftOnly,
            },
            Entry {
                relative_path: "b".into(),
                left_bytes: Some(1),
                right_bytes: None,
                difference: Difference::LeftOnly,
            },
        ];
        assert!(summarize(&entries, &AtomicBool::new(false)).is_err());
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
