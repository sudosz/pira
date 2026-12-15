use crate::{cargo_cleanup::QUARANTINE_DIR, organize::RECOVERY_DIR, scan::Scan};
use serde::Serialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize)]
pub struct Candidate {
    pub path: PathBuf,
    pub logical_bytes: u64,
    pub reason: &'static str,
    pub risk: &'static str,
    pub selected: bool,
}
#[derive(Debug, Serialize)]
pub struct CleanupPlan {
    pub root: PathBuf,
    pub candidates: Vec<Candidate>,
    pub candidate_logical_bytes: u64,
    pub executable: bool,
}

/// Conservative, review-only suggestions. No extension alone grants deletion rights.
pub fn propose(scan: &Scan) -> CleanupPlan {
    propose_with_probe(scan, Path::is_file)
}

fn propose_with_probe(scan: &Scan, mut is_file: impl FnMut(&Path) -> bool) -> CleanupPlan {
    let mut plan = CleanupPlan {
        root: scan.root.clone(),
        candidates: Vec::new(),
        candidate_logical_bytes: 0,
        executable: false,
    };
    let mut project_hints = HashMap::<&Path, bool>::new();
    'entries: for entry in &scan.files {
        let Ok(relative) = entry.path.strip_prefix(&scan.root) else {
            continue;
        };
        let (mut target, mut cache) = (false, false);
        for component in relative.components() {
            let name = component.as_os_str();
            if name == QUARANTINE_DIR || name == RECOVERY_DIR {
                // Recovery files still occupy disk, but are never cleanup suggestions.
                continue 'entries;
            }
            target |= name == "target";
            cache |= name == ".cache";
        }
        let reason = if target {
            let ancestor = entry
                .path
                .ancestors()
                .find(|p| p.file_name().is_some_and(|n| n == "target"));
            let verified_hint = ancestor.and_then(Path::parent).is_some_and(|p| {
                p.starts_with(&scan.root)
                    && *project_hints
                        .entry(p)
                        .or_insert_with(|| is_file(&p.join("Cargo.toml")))
            });
            if !verified_hint {
                continue;
            }
            "Possible Cargo build output; verify project configuration and active builds"
        } else if cache {
            "Cache-directory hint; owner, purpose and active use must be verified"
        } else {
            continue;
        };
        plan.candidate_logical_bytes = plan.candidate_logical_bytes.saturating_add(entry.bytes);
        plan.candidates.push(Candidate {
            path: entry.path.clone(),
            logical_bytes: entry.bytes,
            reason,
            risk: "unverified",
            selected: false,
        });
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{ScanOptions, scan};
    use std::{fs, sync::atomic::AtomicBool};

    #[test]
    fn probes_each_project_once_and_keeps_nested_roots_separate() {
        let dir = tempfile::tempdir().unwrap();
        for path in [
            "project/target",
            "project/target/nested/target",
            "project/target/debug/.pira-quarantine/receipt-id",
            "other/target",
            "project/.cache/.pira-organizer",
        ] {
            fs::create_dir_all(dir.path().join(path)).unwrap();
        }
        for path in [
            "project/Cargo.toml",
            "project/target/a",
            "project/target/b",
            "project/target/nested/target/a",
            "project/target/debug/.pira-quarantine/receipt-id/payload",
            "project/target/debug/.pira-quarantine/receipt-id/receipt.json",
            "other/target/a",
            "other/target/b",
            "project/.cache/item",
            "project/.cache/.pira-organizer/hold-payload",
        ] {
            fs::write(dir.path().join(path), b"one").unwrap();
        }
        let inventory = scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let mut calls = Vec::new();
        let plan = propose_with_probe(&inventory, |manifest| {
            calls.push(manifest.to_owned());
            manifest.is_file()
        });
        assert_eq!(calls.len(), 3);
        assert!(
            inventory
                .files
                .iter()
                .any(|entry| entry.path.ends_with("payload"))
        );
        assert!(
            inventory
                .files
                .iter()
                .any(|entry| entry.path.ends_with("hold-payload"))
        );
        assert!(plan.candidates.iter().all(|candidate| {
            !candidate
                .path
                .components()
                .any(|part| part.as_os_str() == QUARANTINE_DIR || part.as_os_str() == RECOVERY_DIR)
        }));
        calls.sort();
        calls.dedup();
        assert_eq!(calls.len(), 3);
        assert_eq!(plan.candidates.len(), 3);
        assert_eq!(plan.candidate_logical_bytes, 9);
        assert!(!plan.executable);
        assert!(plan.candidates.iter().all(|c| !c.selected));
    }
}
