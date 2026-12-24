//! Cancellable read-only search of an already indexed scan. No filesystem IO.
use crate::{classify::Category, scan::Scan};
use std::sync::atomic::{AtomicBool, Ordering};

pub fn normalized_query(value: &str) -> String {
    let trimmed = value.trim();
    if std::path::MAIN_SEPARATOR == '/' {
        trimmed.to_lowercase()
    } else {
        trimmed
            .replace(std::path::MAIN_SEPARATOR, "/")
            .to_lowercase()
    }
}

/// Already-normalized ASCII paths need no temporary String. Preserve the full
/// Unicode lowercase and platform-separator semantics for every other path.
fn path_contains(value: &str, query: &str) -> bool {
    let value = value.trim();
    let sep = std::path::MAIN_SEPARATOR as u8;
    if value
        .bytes()
        .all(|byte| byte.is_ascii() && !byte.is_ascii_uppercase() && (sep == b'/' || byte != sep))
    {
        value.contains(query)
    } else {
        normalized_query(value).contains(query)
    }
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
        if path_contains(&path.to_string_lossy(), query) {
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

    fn legacy_contains(value: &str, query: &str) -> bool {
        value
            .trim()
            .replace(std::path::MAIN_SEPARATOR, "/")
            .to_lowercase()
            .contains(query)
    }

    #[test]
    fn allocation_free_match_has_identical_legacy_semantics() {
        let paths = [
            "a/sub/report.txt",
            "A/Report.TXT",
            "a\\sub\\Report.TXT",
            "گزارش/Report.txt",
            "  root/path  ",
            "ΣΟΣ/ΟΣ.txt",
            "İ/FILE.txt",
            "ß/other",
            "a/é/CAFÉ.txt",
        ];
        let queries = [
            "report",
            "txt",
            "root/path",
            "گزارش",
            "σος",
            "i",
            "é",
            "\\",
            "/",
            "",
            "missing",
        ];
        for path in paths {
            for raw_query in queries {
                let query = normalized_query(raw_query);
                assert_eq!(
                    path_contains(path, &query),
                    legacy_contains(path, &query),
                    "{path:?} {query:?}"
                );
            }
        }
    }

    /// Opt-in CPU-only paired measurement; no filesystem reads and no CI threshold.
    #[test]
    #[ignore = "manual timing on an idle development host"]
    fn benchmark_indexed_path_match() {
        use std::{hint::black_box, time::Instant};
        const RECORDS: usize = 200_000;
        let query = "/report";
        for (label, mix) in [("lower-ascii", false), ("mixed-ascii-unicode", true)] {
            let paths: Vec<_> = (0..RECORDS)
                .map(|i| {
                    let folder = i % 997;
                    if mix && i % 5 == 0 {
                        format!("project-{folder}/گزارش/Report-{i:06}.TXT")
                    } else if mix && i % 5 == 1 {
                        format!("Project-{folder}/Report-{i:06}.TXT")
                    } else if i % 3 == 0 {
                        format!("project-{folder}/report-{i:06}.txt")
                    } else {
                        format!("project-{folder}/assets/image-{i:06}.png")
                    }
                })
                .collect();
            let expected: Vec<_> = paths.iter().map(|p| legacy_contains(p, query)).collect();
            assert_eq!(
                expected,
                paths
                    .iter()
                    .map(|p| path_contains(p, query))
                    .collect::<Vec<_>>()
            );
            let expected_count = expected.iter().filter(|value| **value).count();
            let timed = |fast: bool| {
                let start = Instant::now();
                let count = paths
                    .iter()
                    .filter(|p| {
                        let value = black_box(p.as_str());
                        if fast {
                            path_contains(value, black_box(query))
                        } else {
                            legacy_contains(value, black_box(query))
                        }
                    })
                    .count();
                let elapsed_ms = start.elapsed().as_secs_f64() * 1000.;
                assert_eq!(black_box(count), expected_count);
                elapsed_ms
            };
            timed(false);
            timed(true);
            for run in 0..7 {
                let (legacy, candidate) = if run % 2 == 0 {
                    (timed(false), timed(true))
                } else {
                    let candidate = timed(true);
                    (timed(false), candidate)
                };
                println!(
                    "indexed-path-match {label} {RECORDS} run={} legacy_ms={legacy:.3} candidate_ms={candidate:.3}",
                    run + 1
                );
            }
        }
    }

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
