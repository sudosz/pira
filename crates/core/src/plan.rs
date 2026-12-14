use crate::scan::Scan;
use serde::Serialize;
use std::path::{Path, PathBuf};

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
    let mut plan = CleanupPlan {
        root: scan.root.clone(),
        candidates: Vec::new(),
        candidate_logical_bytes: 0,
        executable: false,
    };
    for entry in &scan.files {
        let Ok(relative) = entry.path.strip_prefix(&scan.root) else {
            continue;
        };
        let reason = if relative.components().any(|c| c.as_os_str() == "target") {
            let ancestor = entry
                .path
                .ancestors()
                .find(|p| p.file_name().is_some_and(|n| n == "target"));
            let verified_hint = ancestor
                .and_then(Path::parent)
                .is_some_and(|p| p.starts_with(&scan.root) && p.join("Cargo.toml").is_file());
            if !verified_hint {
                continue;
            }
            "Possible Cargo build output; verify project configuration and active builds"
        } else if relative.components().any(|c| c.as_os_str() == ".cache") {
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
