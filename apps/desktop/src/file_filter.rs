use pira_core::{classify::Category, scan::Scan};
use std::time::Duration;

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

pub fn matching_indices(
    scan: &Scan,
    order: Option<&[usize]>,
    query: &str,
    category: Option<Category>,
) -> Vec<usize> {
    let matches = |&index: &usize| {
        let entry = &scan.files[index];
        if category.is_some_and(|kind| entry.category != kind) {
            return false;
        }
        if query.is_empty() {
            return true;
        }
        let path = entry.path.strip_prefix(&scan.root).unwrap_or(&entry.path);
        normalized_query(&path.to_string_lossy()).contains(query)
    };
    match order {
        Some(indices) => indices.iter().copied().filter(matches).collect(),
        None => (0..scan.files.len()).filter(matches).collect(),
    }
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
