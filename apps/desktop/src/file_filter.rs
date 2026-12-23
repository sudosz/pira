use pira_core::{classify::Category, scan::Scan};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

#[derive(Clone, Copy)]
pub enum Trigger {
    Typing,
    Action,
}

impl Trigger {
    pub fn debounce(self) -> Option<Duration> {
        match self {
            Self::Typing => Some(Duration::from_millis(90)),
            Self::Action => None,
        }
    }
}

#[derive(Default)]
pub struct Generation(u64);

impl Generation {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1);
        self.0
    }

    pub fn is_current(&self, request: u64) -> bool {
        self.0 == request
    }
}

pub const CATEGORIES: [Category; 9] = [
    Category::Archive,
    Category::Audio,
    Category::Document,
    Category::Executable,
    Category::Image,
    Category::Other,
    Category::Source,
    Category::Temporary,
    Category::Video,
];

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
/// Return no partial results; the caller already guards snapshot generation.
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
        let entry = &scan.files[index];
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
fn matching_indices(
    scan: &Scan,
    order: Option<&[usize]>,
    query: &str,
    category: Option<Category>,
) -> Vec<usize> {
    matching_indices_cancellable(scan, order, query, category, &AtomicBool::new(false)).unwrap()
}

#[cfg(test)]
fn matching_candidates(
    scan: &Scan,
    candidates: impl Iterator<Item = usize>,
    query: &str,
    category: Option<Category>,
) -> Vec<usize> {
    matching_candidates_cancellable(scan, candidates, query, category, &AtomicBool::new(false))
        .unwrap()
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::atomic::AtomicBool};

    use super::*;
    use pira_core::scan::{ScanOptions, scan};

    #[test]
    fn only_text_requests_debounce_and_superseded_scopes_cannot_apply() {
        assert_eq!(Trigger::Typing.debounce(), Some(Duration::from_millis(90)));
        assert_eq!(Trigger::Action.debounce(), None);
        let mut generation = Generation::default();
        let old_typing = generation.next();
        let clicked_folder = generation.next();
        assert!(!generation.is_current(old_typing));
        assert!(generation.is_current(clicked_folder));
        let invalidated = generation.next();
        assert!(!generation.is_current(clicked_folder));
        assert!(generation.is_current(invalidated));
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
    fn recursive_folder_search_uses_only_indexed_descendants() {
        use crate::folders::Folders;
        use std::path::Path;

        let dir = tempfile::tempdir().unwrap();
        for file in [
            "work/direct.txt",
            "work/deep/گزارش.txt",
            "work/deep/next/Report.txt",
            "work/deep/next/Report.png",
            "workbench/Report.txt",
            "Report.txt",
        ] {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"file").unwrap();
        }
        let scan = scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let index = Folders::from_scan(&scan);
        let work = Path::new("work");
        let direct = matching_indices(&scan, Some(&index.get(work).unwrap().files), "", None);
        assert_eq!(direct.len(), 1);
        assert!(scan.files[direct[0]].path.ends_with("direct.txt"));

        // Removing an indexed file and adding an unindexed one do not cause a rescan.
        fs::remove_file(dir.path().join("work/deep/next/Report.txt")).unwrap();
        fs::write(dir.path().join("work/deep/new-report.txt"), b"file").unwrap();

        let all = matching_candidates(&scan, index.subtree_file_indices(work), "", None);
        assert_eq!(all.len(), 4);
        let documents = matching_candidates(
            &scan,
            index.subtree_file_indices(work),
            &normalized_query(" REPORT "),
            Some(Category::Document),
        );
        assert_eq!(documents.len(), 1);
        assert!(
            scan.files[documents[0]].path.ends_with(
                Path::new("work")
                    .join("deep")
                    .join("next")
                    .join("Report.txt")
            )
        );
        assert_eq!(
            matching_candidates(&scan, index.subtree_file_indices(work), "گزارش", None).len(),
            1
        );
        assert_eq!(
            index.subtree_file_indices(Path::new("")).count(),
            scan.files.len()
        );
        assert_eq!(index.subtree_file_indices(Path::new("missing")).count(), 0);
    }

    #[test]
    fn relative_case_insensitive_path_and_category_keep_supplied_order() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("Rooted")).unwrap();
        fs::write(dir.path().join("Archive.ZIP"), b"file").unwrap();
        fs::write(dir.path().join("Rooted/Report.TXT"), b"file").unwrap();
        fs::write(dir.path().join("Rooted/گزارش.txt"), b"file").unwrap();
        fs::write(dir.path().join("Rooted/Report.PNG"), b"file").unwrap();
        let data = scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let order: Vec<_> = (0..data.files.len()).rev().collect();
        let found = matching_indices(&data, Some(&order), "rooted", Some(Category::Document));
        assert_eq!(found.len(), 2);
        assert!(found[0] > found[1]);
        assert_eq!(
            matching_indices(&data, None, &normalized_query(" ROOTED/REPORT "), None).len(),
            2
        );
        assert_eq!(
            matching_indices(&data, None, "گزارش", Some(Category::Document)).len(),
            1
        );
        assert!(matching_indices(&data, None, "report", Some(Category::Archive)).is_empty());
        assert!(
            matching_indices(
                &data,
                None,
                &normalized_query(&data.root.to_string_lossy()),
                None
            )
            .is_empty()
        );
    }
}
