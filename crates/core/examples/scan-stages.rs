//! Timing harness for the real scanner and immutable purpose/cleanup analysis.
//! Invoke on a disposable synthetic fixture only.
use pira_core::{
    scan::{ScanOptions, scan_with_progress},
    storage_roles::{Anchor, RoleScope, StorageRole, role_summary_and_plan},
};
use std::{path::PathBuf, sync::atomic::AtomicBool, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("supply a synthetic fixture root")?,
    );
    let root = root.canonicalize()?;
    let scope = RoleScope::new(vec![Anchor {
        path: root.join("personal"),
        role: StorageRole::PersonalFiles,
    }])
    .map_err(|e| format!("{e:?}"))?;
    let start = Instant::now();
    let mut walk = None;
    let inventory = scan_with_progress(
        &root,
        &ScanOptions::default(),
        &AtomicBool::new(false),
        |event| {
            if event.walk_finished {
                walk = Some(start.elapsed());
            }
        },
    )?;
    let full = start.elapsed();
    assert!(!inventory.cancelled && !inventory.truncated && inventory.error_count == 0);
    let begin = Instant::now();
    let (summary, plan) =
        role_summary_and_plan(&inventory, &scope).map_err(|e| format!("{e:?}"))?;
    let analysis = begin.elapsed();
    let inventory_hash = blake3::hash(&serde_json::to_vec(&inventory)?);
    let plan_hash = blake3::hash(&serde_json::to_vec(&plan)?);
    let purpose_hash = blake3::hash(format!("{summary:?}").as_bytes());
    println!(
        "{}",
        serde_json::json!({
            "files": inventory.files.len(),
            "walk_ms": walk.ok_or("no finished walk event")?.as_secs_f64()*1000.0,
            "full_scan_ms": full.as_secs_f64()*1000.0,
            "purpose_and_cleanup_ms": analysis.as_secs_f64()*1000.0,
            "inventory_blake3": inventory_hash.to_hex().to_string(),
            "plan_blake3": plan_hash.to_hex().to_string(),
            "purpose_blake3": purpose_hash.to_hex().to_string(),
        })
    );
    Ok(())
}
