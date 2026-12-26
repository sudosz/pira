//! Storage intelligence with read-only defaults and explicit, scoped file operations.
#![forbid(unsafe_code)]
pub mod backup;
pub mod cargo_cleanup;
pub mod catalog;
pub mod category_impact;
#[cfg(target_os = "linux")]
pub mod category_rules_store;
pub mod classify;
pub mod cleanup_impact;
pub mod compare;
#[cfg(target_os = "linux")]
pub mod desktop_apps;
pub mod duplicate;
pub mod file_preview;
pub mod health;
pub mod health_status;
pub mod history;
pub mod home_trash;
pub mod indexed_search;
pub mod integrity_manifest;
#[cfg(target_os = "linux")]
pub mod live_browse;
#[cfg(target_os = "linux")]
pub mod local_account_home;
#[cfg(any(target_os = "macos", all(target_os = "linux", test)))]
pub mod macos_apps;
#[cfg(any(target_os = "macos", test))]
pub mod macos_health;
pub mod name_similarity;
pub mod organize;
pub mod packages;
pub mod permanent_delete;
pub mod plan;
pub mod providers;
pub mod python_cache;
pub mod remote;
pub mod scan;
pub mod smart;
pub mod snapshot;
pub mod storage_roles;
pub mod sync;
pub mod transfer;
pub mod transfer_plan;
#[cfg(any(windows, test))]
pub mod windows_health;
pub mod zip_inventory;
#[cfg(windows)]
pub use pira_windows_apps as windows_apps;

pub fn human_bytes(bytes: u64) -> String {
    let mut amount = bytes as f64;
    let mut unit = "B";
    for next in ["KiB", "MiB", "GiB", "TiB", "PiB"] {
        if amount < 1024.0 {
            break;
        }
        amount /= 1024.0;
        unit = next;
    }
    if unit == "B" {
        format!("{bytes} B")
    } else {
        format!("{amount:.1} {unit}")
    }
}

#[cfg(any(windows, test))]
mod windows_directory_records;
#[cfg(windows)]
pub mod windows_live_browse;
