//! Cancellable read-only search of an already indexed scan. No filesystem IO.
use crate::{classify::Category, scan::Scan};
use std::sync::atomic::{AtomicBool, Ordering};

pub fn normalized_query(value: &str) -> String {
    value
        .trim()
        .replace(std::path::MAIN_SEPARATOR, "/")
        .to_lowercase()
}

pub fn matching_indices_cancellable(
    scan: &Scan,
    order: Option<&[usize]>,
    query: &str,
    category: Option<Category>,
    cancel: &AtomicBool,
) -> Option<Vec<usize>> {
    match order {
        Some(indices) => {
            matching_candidates_cancellable(scan, indices.iter().copied(), query, category, cancel)
        }
        None => matching_candidates_cancellable(scan, 0..scan.files.len(), query, category, cancel),
    }
}

/// A superseded query must not finish a million-row CPU-bound path search.
/// Return no partial results on cancellation or invalid candidate indices; the caller guards snapshot generation.
pub fn matching_candidates_cancellable(
    scan: &Scan,
    candidates: impl Iterator<Item = usize>,
    query: &str,
    category: Option<Category>,
    cancel: &AtomicBool,
) -> Option<Vec<usize>> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let mut found = Vec::new();
    for (offset, index) in candidates.enumerate() {
        if offset.is_multiple_of(128) && cancel.load(Ordering::Relaxed) {
            return None;
        }
        let entry = scan.files.get(index)?;
        if category.is_some_and(|kind| entry.category != kind) {
            continue;
        }
        if query.is_empty() {
            found.push(index);
            continue;
        }
        let path = entry.path.strip_prefix(&scan.root).unwrap_or(&entry.path);
        if normalized_query(&path.to_string_lossy()).contains(query) {
            found.push(index);
        }
    }
    (!cancel.load(Ordering::Relaxed)).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{ScanOptions, scan};
    use std::fs;

    #[test]
    fn cancellation_stops_candidate_work_and_never_returns_partial_rows() {
        use std::cell::Cell;

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("report.txt"), b"fixture").unwrap();
        let scan = scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let cancel = AtomicBool::new(true);
        let visits = Cell::new(0);
        let candidates = std::iter::repeat_n(0, 10000).inspect(|_| visits.set(visits.get() + 1));
        assert!(
            matching_candidates_cancellable(&scan, candidates, "report", None, &cancel).is_none()
        );
        assert_eq!(visits.get(), 0);

        cancel.store(false, Ordering::Relaxed);
        let candidates = std::iter::repeat_n(0, 10000).inspect(|_| {
            visits.set(visits.get() + 1);
            if visits.get() == 7 {
                cancel.store(true, Ordering::Relaxed);
            }
        });
        assert!(
            matching_candidates_cancellable(&scan, candidates, "report", None, &cancel).is_none()
        );
        assert!((7..=129).contains(&visits.get()));
    }

    #[test]
    fn exact_order_and_category_are_preserved_without_reopening_paths() {
        let directory = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("small.txt", b"a".as_slice()),
            ("large.txt", b"aaaa"),
            ("photo.png", b"aa"),
        ] {
            fs::write(directory.path().join(name), bytes).unwrap();
        }
        let snapshot = scan(
            directory.path(),
            &ScanOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        for entry in &snapshot.files {
            fs::remove_file(&entry.path).unwrap();
        }
        let order: Vec<_> = (0..snapshot.files.len()).rev().collect();
        let result = matching_indices_cancellable(
            &snapshot,
            Some(&order),
            "txt",
            Some(Category::Document),
            &AtomicBool::new(false),
        )
        .unwrap();
        let expected: Vec<_> = order
            .into_iter()
            .filter(|&i| snapshot.files[i].category == Category::Document)
            .collect();
        assert_eq!(result, expected);
        assert_eq!(result.len(), 2);
        assert!(
            matching_indices_cancellable(
                &snapshot,
                Some(&[usize::MAX]),
                "",
                None,
                &AtomicBool::new(false)
            )
            .is_none()
        );
    }
}
