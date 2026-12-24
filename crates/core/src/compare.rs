//! Non-destructive comparison; equal sizes are not evidence of equal contents.
use crate::scan::{self, ScanOptions};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Component, Path, PathBuf},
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

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct SideScope {
    pub skipped_links: u64,
    pub excluded_directories: u64,
    pub excluded_file_paths: u64,
}

/// Scope of the metadata result, not a claim that every filesystem object
/// was compared. Nested filesystems are not traversed; empty directories
/// and special files do not appear in the comparison.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Scope {
    pub requested_exclusions: usize,
    pub first: SideScope,
    pub second: SideScope,
}

#[derive(Debug)]
pub struct Report {
    pub entries: Vec<Entry>,
    pub summary: Summary,
    pub scope: Scope,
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
    report_with_exclusions(left, right, &[], cancel)
}

/// Symmetric exact root-relative path exclusions, no globbing or link traversal.
/// A path that is a directory on either side is pruned before its contents are
/// visited; a file at that exact path on the other side is also excluded.
pub fn report_with_exclusions(
    left: &Path,
    right: &Path,
    exclusions: &[PathBuf],
    cancel: &AtomicBool,
) -> io::Result<Report> {
    let (entries, scope) = compare_scoped(left, right, exclusions, cancel)?;
    let summary = summarize(&entries, cancel)?;
    Ok(Report {
        entries,
        summary,
        scope,
    })
}

pub fn compare(left: &Path, right: &Path, cancel: &AtomicBool) -> io::Result<Vec<Entry>> {
    compare_scoped(left, right, &[], cancel).map(|(entries, _)| entries)
}

/// Validate exact relative paths without consulting either filesystem.
pub fn normalized_exclusions(exclusions: &[PathBuf]) -> io::Result<BTreeSet<PathBuf>> {
    if exclusions.len() > 64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "at most 64 exact comparison exclusions are supported",
        ));
    }
    exclusions
        .iter()
        .map(|path| {
            let mut normalized = PathBuf::new();
            for component in path.components() {
                let Component::Normal(name) = component else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "comparison exclusions must be nonempty relative paths inside both roots",
                    ));
                };
                normalized.push(name);
            }
            if normalized.as_os_str().is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the comparison root cannot be excluded",
                ));
            }
            Ok(normalized)
        })
        .collect()
}

fn compare_scoped(
    left: &Path,
    right: &Path,
    exclusions: &[PathBuf],
    cancel: &AtomicBool,
) -> io::Result<(Vec<Entry>, Scope)> {
    check_cancelled(cancel)?;
    let ignored = normalized_exclusions(exclusions)?;
    let options = ScanOptions {
        exclude_directories: ignored.iter().cloned().collect(),
        ..ScanOptions::default()
    };
    let a = scan::scan(left, &options, cancel)?;
    require_complete(&a, cancel)?;
    let b = scan::scan(right, &options, cancel)?;
    require_complete(&b, cancel)?;
    let mut scope = Scope {
        requested_exclusions: ignored.len(),
        first: SideScope {
            skipped_links: a.skipped_links,
            excluded_directories: a.excluded_directories,
            excluded_file_paths: 0,
        },
        second: SideScope {
            skipped_links: b.skipped_links,
            excluded_directories: b.excluded_directories,
            excluded_file_paths: 0,
        },
    };
    let mut map = BTreeMap::<PathBuf, (Option<u64>, Option<u64>)>::new();
    for e in a.files {
        check_cancelled(cancel)?;
        if let Ok(p) = e.path.strip_prefix(&a.root) {
            if ignored.contains(p) {
                scope.first.excluded_file_paths += 1;
            } else {
                map.entry(p.to_path_buf()).or_default().0 = Some(e.bytes);
            }
        }
    }
    for e in b.files {
        check_cancelled(cancel)?;
        if let Ok(p) = e.path.strip_prefix(&b.root) {
            if ignored.contains(p) {
                scope.second.excluded_file_paths += 1;
            } else {
                map.entry(p.to_path_buf()).or_default().1 = Some(e.bytes);
            }
        }
    }
    let entries = map
        .into_iter()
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
        .collect::<io::Result<Vec<_>>>()?;
    Ok((entries, scope))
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
    fn exact_symmetric_exclusions_prune_directories_and_counterpart_files() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        std::fs::create_dir(first.path().join("ignored")).unwrap();
        std::fs::write(first.path().join("ignored/child"), b"not compared").unwrap();
        std::fs::write(second.path().join("ignored"), b"opposite type").unwrap();
        for root in [first.path(), second.path()] {
            std::fs::write(root.join("keep"), b"a").unwrap();
            std::fs::write(root.join("ignored-neighbor"), b"b").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink("keep", second.path().join("link")).unwrap();
        let exclusions = ["ignored".into(), "ignored".into(), "not-present".into()];
        let result = report_with_exclusions(
            first.path(),
            second.path(),
            &exclusions,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            result
                .entries
                .iter()
                .map(|e| e.relative_path.as_path())
                .collect::<Vec<_>>(),
            vec![Path::new("ignored-neighbor"), Path::new("keep")]
        );
        assert_eq!(result.scope.requested_exclusions, 2);
        assert_eq!(result.scope.first.excluded_directories, 1);
        assert_eq!(result.scope.first.excluded_file_paths, 0);
        assert_eq!(result.scope.second.excluded_directories, 0);
        assert_eq!(result.scope.second.excluded_file_paths, 1);
        #[cfg(unix)]
        assert_eq!(result.scope.second.skipped_links, 1);
        assert_eq!(result.summary.same_size_unverified.paths, 2);
        assert_eq!(
            std::fs::read(first.path().join("ignored/child")).unwrap(),
            b"not compared"
        );
        assert_eq!(
            std::fs::read(second.path().join("ignored")).unwrap(),
            b"opposite type"
        );
        for invalid in [
            PathBuf::new(),
            ".".into(),
            "../outside".into(),
            first.path().into(),
        ] {
            assert_eq!(
                report_with_exclusions(
                    first.path(),
                    second.path(),
                    &[invalid],
                    &AtomicBool::new(false)
                )
                .unwrap_err()
                .kind(),
                io::ErrorKind::InvalidInput
            );
        }
        assert!(normalized_exclusions(&vec!["ignored".into(); 65]).is_err());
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
