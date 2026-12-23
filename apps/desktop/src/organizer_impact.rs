//! The read-only result is tied to one in-memory scan and loaded rule snapshot.
use pira_core::{category_impact::Impact, classify::ExtensionRules, scan::Scan};
use std::{
    path::PathBuf,
    sync::{Arc, Weak},
};

pub struct ImpactPreview {
    scan: Weak<Scan>,
    pub root: PathBuf,
    pub rules: ExtensionRules,
    pub report: Impact,
}

impl ImpactPreview {
    pub fn new(scan: &Arc<Scan>, rules: ExtensionRules, report: Impact) -> Self {
        Self {
            scan: Arc::downgrade(scan),
            root: scan.root.clone(),
            rules,
            report,
        }
    }

    pub fn is_current(&self, scan: Option<&Arc<Scan>>, rules: Option<&ExtensionRules>) -> bool {
        rules == Some(&self.rules)
            && scan.is_some_and(|current| {
                self.scan
                    .upgrade()
                    .is_some_and(|old| Arc::ptr_eq(&old, current))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pira_core::{
        category_impact,
        classify::{Category, ExtensionRule},
        scan::{self, ScanOptions},
    };
    use std::{fs, sync::atomic::AtomicBool};

    #[test]
    fn exact_scan_identity_and_rule_snapshot_are_required() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("image.jpg"), b"sample").unwrap();
        let cancel = AtomicBool::new(false);
        let scan = Arc::new(scan::scan(dir.path(), &ScanOptions::default(), &cancel).unwrap());
        let rules = ExtensionRules::default()
            .with_rule(ExtensionRule::new("jpg", Category::Other).unwrap())
            .unwrap();
        let preview = ImpactPreview::new(
            &scan,
            rules.clone(),
            category_impact::compare(&scan, &rules, &cancel).unwrap(),
        );
        assert!(preview.is_current(Some(&scan), Some(&rules)));
        let alias = Arc::clone(&scan);
        assert!(preview.is_current(Some(&alias), Some(&rules)));
        let different = Arc::new((*scan).clone());
        assert!(!preview.is_current(Some(&different), Some(&rules)));
        assert!(!preview.is_current(Some(&scan), Some(&ExtensionRules::default())));
        assert!(!preview.is_current(None, Some(&rules)));
        drop(scan);
        drop(alias);
        assert!(!preview.is_current(Some(&different), Some(&rules)));
    }
}
