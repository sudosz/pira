use crate::{
    cargo_cleanup::QUARANTINE_DIR, classify::Category, organize::RECOVERY_DIR, scan::Scan,
    transfer::is_move_receipt_component,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    ffi::OsStr,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateKind {
    Cargo,
    PythonBytecode,
    NpmContent,
    FirefoxHttp,
    CacheDirectory,
}

/// Filters for display only; they never authorize or nominate removal.
#[derive(Debug, Default, Clone, Copy)]
pub struct ProposalFilter {
    pub kind: Option<CandidateKind>,
    pub file_category: Option<Category>,
}

#[derive(Debug, Serialize)]
pub struct Candidate {
    pub path: PathBuf,
    pub logical_bytes: u64,
    pub kind: CandidateKind,
    pub file_category: Category,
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
    /// Whether the walk finished without truncation, cancellation or read errors.
    /// Deliberately excluded paths are not part of this scope.
    pub scan_complete: bool,
    pub excluded_directories: u64,
}

/// Conservative, review-only suggestions. No extension alone grants deletion rights.
pub fn propose(scan: &Scan) -> CleanupPlan {
    propose_filtered(scan, ProposalFilter::default())
}

pub fn propose_filtered(scan: &Scan, filter: ProposalFilter) -> CleanupPlan {
    propose_with_probe(scan, filter, |manifest| {
        manifest.symlink_metadata().is_ok_and(|meta| meta.is_file())
    })
}

/// Narrow hint for the Mozilla Firefox HTTP disk-cache entry layout.
/// This checks names only; it never opens an entry or a profile database.
fn firefox_http_entry(path: &Path) -> bool {
    let mut parts = path.components().rev().map(|part| part.as_os_str());
    let Some(name) = parts.next().and_then(OsStr::to_str) else {
        return false;
    };
    name.len() == 40
        && name.bytes().all(|byte| byte.is_ascii_hexdigit())
        && parts.next() == Some(OsStr::new("entries"))
        && parts.next() == Some(OsStr::new("cache2"))
        && parts.next().is_some_and(|profile| !profile.is_empty())
        && parts.next() == Some(OsStr::new("firefox"))
        && parts.next() == Some(OsStr::new("mozilla"))
}

fn is_recovery_directory(name: &OsStr) -> bool {
    name == QUARANTINE_DIR || name == RECOVERY_DIR || is_move_receipt_component(name)
}

fn propose_with_probe(
    scan: &Scan,
    filter: ProposalFilter,
    mut is_file: impl FnMut(&Path) -> bool,
) -> CleanupPlan {
    let mut plan = CleanupPlan {
        root: scan.root.clone(),
        candidates: Vec::new(),
        candidate_logical_bytes: 0,
        executable: false,
        scan_complete: !scan.truncated && !scan.cancelled && scan.error_count == 0,
        excluded_directories: scan.excluded_directories,
    };
    // Cache hints only use names; preserve the scan root's cache context without
    // rewalking its ancestors for every file. Never use it for Cargo probes.
    let (mut root_cache, mut root_npm_content) = (false, false);
    let (mut root_previous, mut root_penultimate) = (None, None);
    for component in scan.root.components() {
        let name = component.as_os_str();
        if is_recovery_directory(name) {
            return plan;
        }
        root_cache |= name == ".cache";
        root_npm_content |= root_penultimate == Some(OsStr::new(".npm"))
            && root_previous == Some(OsStr::new("_cacache"))
            && name == "content-v2";
        root_penultimate = root_previous;
        root_previous = Some(name);
    }
    let mut project_hints = HashMap::<&Path, bool>::new();
    'entries: for entry in &scan.files {
        if filter
            .file_category
            .is_some_and(|category| entry.category != category)
        {
            continue;
        }
        let Ok(relative) = entry.path.strip_prefix(&scan.root) else {
            continue;
        };
        let (mut target, mut cache, mut npm_content) = (false, root_cache, root_npm_content);
        let (mut previous, mut penultimate) = (root_previous, root_penultimate);
        let Some(parent) = relative.parent() else {
            continue;
        };
        for component in parent.components() {
            let name = component.as_os_str();
            if is_recovery_directory(name) {
                // Recovery files still occupy disk, but are never cleanup suggestions.
                continue 'entries;
            }
            target |= name == "target";
            cache |= name == ".cache";
            npm_content |= penultimate == Some(OsStr::new(".npm"))
                && previous == Some(OsStr::new("_cacache"))
                && name == "content-v2";
            penultimate = previous;
            previous = Some(name);
        }
        let python_bytecode = entry.path.extension().is_some_and(|ext| ext == "pyc")
            && entry
                .path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name == "__pycache__");
        let kind = if target {
            CandidateKind::Cargo
        } else if python_bytecode {
            CandidateKind::PythonBytecode
        } else if npm_content {
            CandidateKind::NpmContent
        } else if firefox_http_entry(&entry.path) {
            CandidateKind::FirefoxHttp
        } else if cache {
            CandidateKind::CacheDirectory
        } else {
            continue;
        };
        if filter.kind.is_some_and(|selected| selected != kind) {
            continue;
        }
        let reason = match kind {
            CandidateKind::Cargo => {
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
            }
            CandidateKind::PythonBytecode => {
                "Possible Python bytecode cache; source and active use have not been checked"
            }
            CandidateKind::NpmContent => {
                "Possible npm content cache; package-manager activity has not been checked"
            }
            CandidateKind::FirefoxHttp => {
                "Possible Firefox HTTP cache entry; browser activity has not been checked"
            }
            CandidateKind::CacheDirectory => {
                "Cache-directory hint; owner, purpose and active use must be verified"
            }
        };
        plan.candidate_logical_bytes = plan.candidate_logical_bytes.saturating_add(entry.bytes);
        plan.candidates.push(Candidate {
            path: entry.path.clone(),
            logical_bytes: entry.bytes,
            kind,
            file_category: entry.category,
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
        let plan = propose_with_probe(&inventory, ProposalFilter::default(), |manifest| {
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
                .any(|part| is_recovery_directory(part.as_os_str()))
        }));
        calls.sort();
        calls.dedup();
        assert_eq!(calls.len(), 3);
        assert_eq!(plan.candidates.len(), 3);
        assert_eq!(plan.candidate_logical_bytes, 9);
        assert!(!plan.executable);
        assert!(plan.candidates.iter().all(|c| !c.selected));
    }

    #[test]
    fn recovery_roots_and_nested_journals_never_propose_cache_entries() {
        use crate::transfer::MOVE_RECEIPT_DIR;

        let temp = tempfile::tempdir().unwrap();
        let control = temp.path().join("public/.cache/public.bin");
        fs::create_dir_all(control.parent().unwrap()).unwrap();
        fs::write(&control, b"visible hint").unwrap();

        let namespaces = [
            MOVE_RECEIPT_DIR,
            QUARANTINE_DIR,
            RECOVERY_DIR,
            ".PIRA-TRANSFER-MOVE",
        ];
        for (index, namespace) in namespaces.into_iter().enumerate() {
            let journal = temp.path().join(index.to_string()).join(namespace);
            let nested = journal.join("inner");
            let evidence = nested.join(".cache/evidence.bin");
            fs::create_dir_all(evidence.parent().unwrap()).unwrap();
            fs::write(&evidence, b"private evidence").unwrap();
            for root in [&journal, &nested] {
                let inventory =
                    scan(root, &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
                assert_eq!(inventory.files.len(), 1);
                let plan = propose(&inventory);
                assert!(plan.scan_complete);
                assert!(plan.candidates.is_empty());
                assert_eq!(plan.candidate_logical_bytes, 0);
            }
        }
        let inventory = scan(
            temp.path(),
            &ScanOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(inventory.files.len(), namespaces.len() + 1);
        let plan = propose(&inventory);
        assert_eq!(plan.candidates.len(), 1);
        assert!(
            plan.candidates[0]
                .path
                .ends_with("public/.cache/public.bin")
        );
    }

    #[test]
    fn selecting_cache_roots_directly_keeps_read_only_suggestions() {
        let temp = tempfile::tempdir().unwrap();
        let cases = [
            (".cache", "nested/item", CandidateKind::CacheDirectory),
            (
                "project/__pycache__",
                "demo.cpython-312.pyc",
                CandidateKind::PythonBytecode,
            ),
            (
                ".npm/_cacache/content-v2",
                "sha512/aa/entry",
                CandidateKind::NpmContent,
            ),
        ];
        for (scope, leaf, kind) in cases {
            let scope = temp.path().join(scope);
            let path = scope.join(leaf);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"untouched").unwrap();
            let inventory = scan(&scope, &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
            let plan = propose_with_probe(
                &inventory,
                ProposalFilter {
                    kind: Some(kind),
                    file_category: None,
                },
                |_| panic!("path-only hints must not probe the filesystem"),
            );
            assert!(!plan.executable);
            assert_eq!(plan.candidates.len(), 1);
            let item = &plan.candidates[0];
            assert_eq!(item.kind, kind);
            assert_eq!(item.path, inventory.root.join(leaf));
            assert!(!item.selected);
            assert_eq!(item.risk, "unverified");
            assert_eq!(fs::read(&path).unwrap(), b"untouched");
        }

        let project = temp.path().join("cargo-project");
        let target = project.join("target");
        fs::create_dir_all(&target).unwrap();
        fs::write(project.join("Cargo.toml"), b"[package]").unwrap();
        fs::write(target.join("build-output"), b"untouched").unwrap();
        let inventory = scan(&target, &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let plan = propose_with_probe(&inventory, ProposalFilter::default(), |_| {
            panic!("manifest outside the selected root must not be probed")
        });
        assert!(plan.candidates.is_empty());
    }
}
