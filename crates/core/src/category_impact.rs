//! Compare saved category overrides against an already indexed scan.
//! No filesystem walk, content read, index mutation, or cleanup action.
use crate::{
    classify::{Category, ExtensionRules},
    scan::Scan,
};
use std::{
    collections::BTreeMap,
    io,
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_FILES: usize = 1_000_000;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub files: u64,
    pub logical_bytes: u64,
}

impl Totals {
    fn add(&mut self, bytes: u64) -> io::Result<()> {
        self.files = self.files.checked_add(1).ok_or_else(invalid)?;
        self.logical_bytes = self.logical_bytes.checked_add(bytes).ok_or_else(invalid)?;
        Ok(())
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CategoryImpact {
    pub built_in: Totals,
    pub proposed: Totals,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleImpact {
    pub suffix: String,
    pub category: Category,
    pub matched: Totals,
    pub changed: Totals,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeSample {
    pub path: std::path::PathBuf,
    pub built_in: Category,
    pub proposed: Category,
    pub logical_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Impact {
    pub indexed: Totals,
    pub matched: Totals,
    pub changed: Totals,
    pub categories: BTreeMap<Category, CategoryImpact>,
    pub rules: Vec<RuleImpact>,
    /// First changed rows in the original scan order (at most twelve).
    pub examples: Vec<ChangeSample>,
    pub cancelled_scan: bool,
    pub truncated_scan: bool,
    pub scan_errors: u64,
    pub skipped_links: u64,
    pub excluded_directories: u64,
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Existing scan totals or built-in categories are inconsistent",
    )
}

/// Use only the existing filenames and indexed logical sizes; do not reopen
/// paths even if a file disappeared. Cancellation returns no comparison.
pub fn compare(scan: &Scan, rules: &ExtensionRules, cancel: &AtomicBool) -> io::Result<Impact> {
    compare_bounded(scan, rules, cancel, MAX_FILES)
}

fn compare_bounded(
    scan: &Scan,
    rules: &ExtensionRules,
    cancel: &AtomicBool,
    max_files: usize,
) -> io::Result<Impact> {
    if scan.files.len() > max_files {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Rule impact is limited to one million indexed files",
        ));
    }
    let mut output = Impact {
        indexed: Totals::default(),
        matched: Totals::default(),
        changed: Totals::default(),
        categories: BTreeMap::new(),
        rules: rules
            .rules()
            .iter()
            .map(|rule| RuleImpact {
                suffix: rule.suffix().to_owned(),
                category: rule.category(),
                matched: Totals::default(),
                changed: Totals::default(),
            })
            .collect(),
        examples: Vec::new(),
        cancelled_scan: scan.cancelled,
        truncated_scan: scan.truncated,
        scan_errors: scan.error_count,
        skipped_links: scan.skipped_links,
        excluded_directories: scan.excluded_directories,
    };
    let interrupted = || {
        io::Error::new(
            io::ErrorKind::Interrupted,
            "Rule impact comparison cancelled",
        )
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(interrupted());
    }
    for (index, entry) in scan.files.iter().enumerate() {
        if index.is_multiple_of(1024) && cancel.load(Ordering::Relaxed) {
            return Err(interrupted());
        }
        let (hint, matched_index) = rules.hint_with_index(&entry.path);
        if entry.category != hint.default {
            return Err(invalid());
        }
        output.indexed.add(entry.bytes)?;
        output
            .categories
            .entry(hint.default)
            .or_default()
            .built_in
            .add(entry.bytes)?;
        output
            .categories
            .entry(hint.proposed)
            .or_default()
            .proposed
            .add(entry.bytes)?;
        if let Some(index) = matched_index {
            let rule = output.rules.get_mut(index).ok_or_else(invalid)?;
            rule.matched.add(entry.bytes)?;
            output.matched.add(entry.bytes)?;
            if hint.default != hint.proposed {
                rule.changed.add(entry.bytes)?;
                output.changed.add(entry.bytes)?;
                if output.examples.len() < 12 {
                    output.examples.push(ChangeSample {
                        path: entry.path.clone(),
                        built_in: hint.default,
                        proposed: hint.proposed,
                        logical_bytes: entry.bytes,
                    });
                }
            }
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(interrupted());
    }
    let default_bytes: BTreeMap<_, _> = output
        .categories
        .iter()
        .filter(|(_, row)| row.built_in.files > 0)
        .map(|(category, row)| (*category, row.built_in.logical_bytes))
        .collect();
    if output.indexed.logical_bytes != scan.logical_bytes || default_bytes != scan.category_bytes {
        return Err(invalid());
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        classify::ExtensionRule,
        scan::{self, ScanOptions},
    };
    use std::fs;

    #[test]
    fn exact_impact_of_snapshot_never_reads_deleted_or_changed_files() {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("گزارش.CSV", b"1234".as_slice()),
            ("keep.csv", b"abc"),
            ("photo.jpg", b"12"),
            ("archive.zip", b""),
            (".csv", b"x"),
        ] {
            fs::write(dir.path().join(name), bytes).unwrap();
        }
        let cancel = AtomicBool::new(false);
        let scan = scan::scan(dir.path(), &ScanOptions::default(), &cancel).unwrap();
        let original = serde_json::to_vec(&scan).unwrap();
        let rules = ExtensionRules::default()
            .with_rule(ExtensionRule::new("csv", Category::Source).unwrap())
            .unwrap()
            .with_rule(ExtensionRule::new("jpg", Category::Image).unwrap())
            .unwrap()
            .with_rule(ExtensionRule::new("zip", Category::Other).unwrap())
            .unwrap();
        // The prior indexed sizes remain evidence even if the disk changes.
        fs::remove_file(dir.path().join("گزارش.CSV")).unwrap();
        fs::write(dir.path().join("keep.csv"), b"longer data").unwrap();
        let impact = compare(&scan, &rules, &cancel).unwrap();
        assert_eq!(
            impact.indexed,
            Totals {
                files: 5,
                logical_bytes: 10
            }
        );
        assert_eq!(
            impact.matched,
            Totals {
                files: 4,
                logical_bytes: 9
            }
        );
        assert_eq!(
            impact.changed,
            Totals {
                files: 3,
                logical_bytes: 7
            }
        );
        assert_eq!(
            impact.categories[&Category::Document].built_in,
            Totals {
                files: 2,
                logical_bytes: 7
            }
        );
        assert_eq!(
            impact.categories[&Category::Document].proposed,
            Totals::default()
        );
        assert_eq!(
            impact.categories[&Category::Source].proposed,
            Totals {
                files: 2,
                logical_bytes: 7
            }
        );
        assert_eq!(
            impact.categories[&Category::Other].proposed,
            Totals {
                files: 2,
                logical_bytes: 1
            }
        );
        assert_eq!(
            impact
                .rules
                .iter()
                .find(|row| row.suffix == "jpg")
                .unwrap()
                .changed,
            Totals::default()
        );
        assert_eq!(impact.examples.len(), 3);
        assert!(
            impact
                .examples
                .iter()
                .any(|row| row.path.ends_with("گزارش.CSV") && row.logical_bytes == 4)
        );
        assert_eq!(serde_json::to_vec(&scan).unwrap(), original);
        assert_eq!(
            fs::read(dir.path().join("keep.csv")).unwrap(),
            b"longer data"
        );
        assert!(!dir.path().join("گزارش.CSV").exists());
    }

    #[test]
    fn default_rules_partial_provenance_and_bad_scan_refusal() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("report.csv"), b"abc").unwrap();
        let cancel = AtomicBool::new(false);
        let mut scan = scan::scan(dir.path(), &ScanOptions::default(), &cancel).unwrap();
        scan.truncated = true;
        scan.skipped_links = 2;
        scan.error_count = 1;
        scan.excluded_directories = 3;
        let empty = ExtensionRules::default();
        assert_eq!(
            compare_bounded(&scan, &empty, &cancel, 0)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        let report = compare(&scan, &empty, &cancel).unwrap();
        assert_eq!(report.changed, Totals::default());
        assert!(report.truncated_scan);
        assert_eq!(
            (
                report.scan_errors,
                report.skipped_links,
                report.excluded_directories
            ),
            (1, 2, 3)
        );
        assert_eq!(
            report.categories[&Category::Document].built_in,
            report.categories[&Category::Document].proposed
        );
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            compare(&scan, &empty, &cancel).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        cancel.store(false, Ordering::Relaxed);
        scan.files[0].category = Category::Source;
        assert!(compare(&scan, &empty, &cancel).is_err());
        scan.files[0].category = Category::Document;
        scan.logical_bytes += 1;
        assert!(compare(&scan, &empty, &cancel).is_err());
    }
}
