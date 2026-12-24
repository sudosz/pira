//! Presentation adapter for the immutable scan's read-only location hints.
use pira_core::storage_roles::{Anchor, Coverage, RoleScope, RoleSummary, RoleTotal, StorageRole};
use std::path::PathBuf;

// Only explicitly known local folders; no traversal, canonicalization, or
// inferred home/Trash paths for another user, mount, or remote inventory.
pub(crate) fn native_scope() -> RoleScope {
    use StorageRole::*;
    let mut anchors = Vec::new();
    let home = dirs::home_dir();
    let mut add_user = |path: Option<PathBuf>, role| {
        if let Some(path) = path
            && !home.as_ref().is_some_and(|home| home.starts_with(&path))
        {
            anchors.push(Anchor { path, role });
        }
    };
    for path in [
        dirs::desktop_dir(),
        dirs::document_dir(),
        dirs::download_dir(),
        dirs::picture_dir(),
        dirs::audio_dir(),
        dirs::video_dir(),
    ] {
        add_user(path, PersonalFiles);
    }
    for path in [
        dirs::config_dir(),
        dirs::config_local_dir(),
        dirs::data_dir(),
        dirs::data_local_dir(),
        dirs::preference_dir(),
    ] {
        add_user(path, AppDataLocation);
    }
    #[cfg(not(windows))]
    add_user(dirs::cache_dir(), CacheLocation);
    #[cfg(target_os = "linux")]
    add_user(dirs::data_dir().map(|dir| dir.join("Trash")), Trash);
    #[cfg(target_os = "macos")]
    {
        add_user(home.as_ref().map(|dir| dir.join(".Trash")), Trash);
        add_user(
            home.as_ref().map(|dir| dir.join("Applications")),
            AppLocation,
        );
    }

    #[cfg(target_os = "linux")]
    for (path, role) in [
        ("/usr", SystemLocation),
        ("/etc", SystemLocation),
        ("/boot", SystemLocation),
        ("/opt", AppLocation),
        ("/var/cache", CacheLocation),
    ] {
        anchors.push(Anchor {
            path: path.into(),
            role,
        });
    }
    #[cfg(target_os = "macos")]
    for (path, role) in [
        ("/System", SystemLocation),
        ("/Applications", AppLocation),
        ("/Library/Application Support", AppDataLocation),
        ("/Library/Caches", CacheLocation),
    ] {
        anchors.push(Anchor {
            path: path.into(),
            role,
        });
    }
    #[cfg(windows)]
    for (name, role) in [
        ("SystemRoot", SystemLocation),
        ("ProgramFiles", AppLocation),
        ("ProgramFiles(x86)", AppLocation),
        ("ProgramW6432", AppLocation),
    ] {
        if let Some(path) = std::env::var_os(name).map(PathBuf::from) {
            anchors.push(Anchor { path, role });
        }
    }
    compatible_scope(anchors)
}

// Reject invalid hints individually. Identical hints can be deduplicated, but
// incompatible overlap makes BOTH ambiguous; never choose a role by ordering.
fn compatible_scope(anchors: Vec<Anchor>) -> RoleScope {
    let mut valid = Vec::new();
    for anchor in anchors {
        if !valid.contains(&anchor) && RoleScope::new(vec![anchor.clone()]).is_ok() {
            valid.push(anchor);
        }
    }
    let reliable = valid
        .iter()
        .enumerate()
        .filter(|(index, anchor)| {
            valid.iter().enumerate().all(|(other_index, other)| {
                *index == other_index
                    || RoleScope::new(vec![(*anchor).clone(), other.clone()]).is_ok()
            })
        })
        .map(|(_, anchor)| anchor.clone())
        .collect();
    RoleScope::new(reliable).unwrap_or_default()
}

#[derive(Debug)]
pub(crate) enum PurposeState {
    Stopped,
    Unavailable,
    Ready(PurposeSummary),
}

#[derive(Debug)]
pub(crate) struct PurposeSummary {
    pub logical_bytes: u64,
    pub saturated: bool,
    pub coverage: Coverage,
    pub rows: Vec<PurposeRow>,
    pub unsupported: usize,
}

#[derive(Debug)]
pub(crate) struct PurposeRow {
    pub role: StorageRole,
    pub total: RoleTotal,
    pub share: Option<f64>,
}

impl From<RoleSummary> for PurposeSummary {
    fn from(summary: RoleSummary) -> Self {
        // The desktop currently needs totals only. Drop the per-file hint
        // vector instead of retaining another full index.
        let mut rows: Vec<_> = StorageRole::ALL
            .into_iter()
            .filter(|&role| summary.applicable(role))
            .map(|role| PurposeRow {
                role,
                total: summary.total(role),
                share: summary.share(role),
            })
            .collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.total.logical_bytes));
        let unsupported = StorageRole::ALL.len() - rows.len();
        Self {
            logical_bytes: summary.logical_bytes,
            saturated: summary.saturated,
            coverage: summary.coverage,
            rows,
            unsupported,
        }
    }
}

pub(crate) fn role_name(role: StorageRole) -> &'static str {
    use StorageRole::*;
    match role {
        Trash => "Trash location",
        SystemLocation => "System locations",
        AppLocation => "Application locations",
        AppDataLocation => "App data locations",
        CacheLocation => "Cache locations",
        DeveloperArtifact => "Developer artifacts",
        PersonalFiles => "Personal folders",
        Other => "Other / unclassified",
    }
}

pub(crate) fn share_label(share: Option<f64>) -> String {
    match share {
        None => "—".into(),
        Some(value) if value > 0.0 && value < 0.0005 => "<0.1%".into(),
        Some(value) if (0.9995..1.0).contains(&value) => ">99.9%".into(),
        Some(value) => format!("{:.1}%", value * 100.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn conflicting_and_protected_anchors_do_not_discard_reliable_locations() {
        use StorageRole::*;
        use pira_core::{scan::Scan, storage_roles::role_summary};
        let anchor = |path: &str, role| Anchor {
            path: path.into(),
            role,
        };
        let scope = compatible_scope(vec![
            anchor("/fixture/conflict", PersonalFiles),
            anchor("/fixture/conflict/system", SystemLocation),
            anchor("/fixture/cache", CacheLocation),
            anchor("/fixture/cache", CacheLocation),
            anchor("/fixture/.ssh", AppDataLocation),
        ]);
        let scan = Scan {
            root: "/fixture".into(),
            files: Vec::new(),
            logical_bytes: 0,
            allocated_bytes: None,
            category_bytes: Default::default(),
            directories: 0,
            skipped_links: 0,
            excluded_directories: 0,
            errors: Vec::new(),
            error_count: 0,
            coverage: Default::default(),
            cancelled: false,
            truncated: false,
        };
        let summary = role_summary(&scan, &scope).unwrap();
        assert!(summary.applicable(CacheLocation));
        assert!(!summary.applicable(PersonalFiles));
        assert!(!summary.applicable(SystemLocation));
        assert!(!summary.applicable(AppDataLocation));
        assert!(summary.applicable(Other));
    }

    #[test]
    fn observed_share_never_rounds_nonzero_to_zero_or_partial_to_whole() {
        assert_eq!(share_label(None), "—");
        assert_eq!(share_label(Some(0.0)), "0.0%");
        assert_eq!(share_label(Some(0.0001)), "<0.1%");
        assert_eq!(share_label(Some(0.9999)), ">99.9%");
        assert_eq!(share_label(Some(1.0)), "100.0%");
    }
}
