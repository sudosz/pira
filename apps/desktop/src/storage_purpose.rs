//! Presentation adapter for the immutable scan's read-only location hints.
use pira_core::storage_roles::{Anchor, Coverage, RoleScope, RoleSummary, RoleTotal, StorageRole};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScopeOrigin {
    NativeProfile,
    #[cfg(target_os = "linux")]
    AccountHomeDefaults,
    #[cfg(target_os = "linux")]
    AccountHomeUnavailable,
}

// Only explicitly known local folders; no traversal, canonicalization, or
// inferred home/Trash paths for another user, mount, or remote inventory.
pub(crate) fn native_scope() -> (RoleScope, ScopeOrigin) {
    use StorageRole::*;
    // Preview processes may deliberately isolate HOME and XDG to protect
    // preferences. Keep that profile in normal use, including sandboxes.
    // The opt-in analysis context is separate and never changes any env var.
    #[cfg(target_os = "linux")]
    let (mut anchors, origin) = select_user_anchors(
        std::env::var_os("PIRA_ANALYSIS_ACCOUNT_HOME").is_some_and(|flag| flag == "1"),
        native_user_anchors,
        pira_core::local_account_home::current_home,
    );
    #[cfg(not(target_os = "linux"))]
    let (mut anchors, origin) = (native_user_anchors(), ScopeOrigin::NativeProfile);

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
    (compatible_scope(anchors), origin)
}

fn native_user_anchors() -> Vec<Anchor> {
    use StorageRole::*;
    let mut anchors = Vec::new();
    let home = dirs::home_dir();
    let mut add_user = |path: Option<PathBuf>, role| {
        add_profile_anchor(&mut anchors, home.as_deref(), path, role);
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
    add_developer_anchors(&mut anchors, home.as_deref());
    #[cfg(not(target_os = "linux"))]
    add_cargo_home(&mut anchors, home.as_deref());
    anchors
}

fn add_profile_anchor(
    anchors: &mut Vec<Anchor>,
    home: Option<&std::path::Path>,
    path: Option<PathBuf>,
    role: StorageRole,
) {
    // XDG user directories equal to HOME mean that special directory is
    // disabled; do not let one such value turn the entire home into a role.
    if let Some(path) = path
        && !home.is_some_and(|home| home.starts_with(&path))
    {
        anchors.push(Anchor { path, role });
    }
}

#[cfg(target_os = "linux")]
fn select_user_anchors(
    use_account: bool,
    native: impl FnOnce() -> Vec<Anchor>,
    account_home: impl FnOnce() -> Option<PathBuf>,
) -> (Vec<Anchor>, ScopeOrigin) {
    if use_account {
        account_default_anchors(account_home().as_deref())
    } else {
        (native(), ScopeOrigin::NativeProfile)
    }
}

// The documented default Cargo home may contain installed binaries, settings,
// credentials and downloaded sources. It is tool data, not disposable cache.
// https://doc.rust-lang.org/cargo/guide/cargo-home.html
fn add_cargo_home(anchors: &mut Vec<Anchor>, home: Option<&std::path::Path>) {
    if let Some(home) = home.filter(|path| path.is_absolute() && path.file_name().is_some()) {
        anchors.push(Anchor {
            path: home.join(".cargo"),
            role: StorageRole::DeveloperDataLocation,
        });
    }
}

#[cfg(target_os = "linux")]
fn add_developer_anchors(anchors: &mut Vec<Anchor>, home: Option<&std::path::Path>) {
    use StorageRole::DeveloperDataLocation;
    add_cargo_home(anchors, home);
    // The location hint covers installed toolchains and tool data, not just
    // disposable build output. Exact home-descendant anchors only.
    if let Some(home) = home.filter(|path| path.is_absolute() && path.file_name().is_some()) {
        for relative in [".rustup", ".nvm"] {
            anchors.push(Anchor {
                path: home.join(relative),
                role: DeveloperDataLocation,
            });
        }
    }
}

#[cfg(target_os = "linux")]
fn account_default_anchors(home: Option<&std::path::Path>) -> (Vec<Anchor>, ScopeOrigin) {
    use StorageRole::*;
    let Some(home) = home.filter(|path| path.is_absolute() && path.file_name().is_some()) else {
        return (Vec::new(), ScopeOrigin::AccountHomeUnavailable);
    };
    // Standard XDG base-directory defaults for the explicit local account
    // context, not claims about redirects or actual ownership. Do not read
    // that account's configuration or guess personal-folder names.
    let mut anchors: Vec<_> = [
        (".config", AppDataLocation),
        (".local/share", AppDataLocation),
        (".local/state", AppDataLocation),
        (".cache", CacheLocation),
        (".local/share/Trash", Trash),
    ]
    .into_iter()
    .map(|(relative, role)| Anchor {
        path: home.join(relative),
        role,
    })
    .collect();
    add_developer_anchors(&mut anchors, Some(home));
    (anchors, ScopeOrigin::AccountHomeDefaults)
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
    pub origin: ScopeOrigin,
    pub logical_bytes: u64,
    pub saturated: bool,
    pub coverage: Coverage,
    pub rows: Vec<PurposeRow>,
    pub unsupported: usize,
    /// Exact membership in the captured scan's file order. One byte per file.
    pub unclassified: Arc<[bool]>,
}

#[derive(Debug)]
pub(crate) struct PurposeRow {
    pub role: StorageRole,
    pub total: RoleTotal,
    pub share: Option<f64>,
}

impl PurposeSummary {
    pub(crate) fn from_summary(summary: RoleSummary, origin: ScopeOrigin) -> Self {
        // Retain only the small membership vector required for a read-only
        // drilldown. Drop full per-file evidence and never rerun the planner.
        let unclassified: Arc<[bool]> = summary
            .hints
            .iter()
            .map(|hint| hint.role == StorageRole::Other)
            .collect::<Vec<_>>()
            .into();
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
            origin,
            logical_bytes: summary.logical_bytes,
            saturated: summary.saturated,
            coverage: summary.coverage,
            rows,
            unsupported,
            unclassified,
        }
    }
}

/// Intersect an existing ordered candidate list with captured membership on
/// the filter worker. Unknown or stale indices fail closed.
pub(crate) fn retain_unclassified(
    matches: &mut Vec<usize>,
    membership: &[bool],
    cancel: &AtomicBool,
) -> bool {
    matches
        .retain(|&index| !cancel.load(Ordering::Relaxed) && membership.get(index) == Some(&true));
    !cancel.load(Ordering::Relaxed)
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
        DeveloperDataLocation => "Developer tool data",
        PersonalFiles => "Personal folders",
        BrowserNamed => "Browser-named locations",
        VersionControlNamed => "Version control locations",
        OtherProtected => "Other protected locations",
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

    #[cfg(target_os = "linux")]
    #[test]
    fn explicit_account_context_is_separate_from_isolated_or_redirected_profile() {
        use StorageRole::*;
        use pira_core::{
            classify::classify,
            plan,
            scan::{Entry, Scan},
            storage_roles::{Evidence, role_summary_and_plan},
        };
        use std::path::Path;
        let profile_home = Path::new("/fixture/profile");
        let account_home = Path::new("/fixture/account");
        let root = Path::new("/fixture");
        let profile = || {
            let mut anchors = Vec::new();
            add_profile_anchor(
                &mut anchors,
                Some(profile_home),
                Some(profile_home.to_owned()),
                PersonalFiles,
            );
            add_profile_anchor(
                &mut anchors,
                Some(profile_home),
                Some(profile_home.join("redirected-cache")),
                CacheLocation,
            );
            add_developer_anchors(&mut anchors, Some(profile_home));
            anchors
        };
        let (native, native_origin) = select_user_anchors(false, profile, || {
            panic!("normal mode must not look up account home")
        });
        let (account, account_origin) = select_user_anchors(
            true,
            || panic!("explicit account mode must not read profile folders"),
            || Some(account_home.to_owned()),
        );
        assert_eq!(native_origin, ScopeOrigin::NativeProfile);
        assert_eq!(account_origin, ScopeOrigin::AccountHomeDefaults);
        let files: Vec<_> = [
            ("account/.rustup/toolchains/rustc", 20),
            ("account/.nvm/versions/node/node", 30),
            ("account/.rustup-other/unrelated", 7),
            ("account/.nvm/.git/config", 5),
            ("account/.cache/cache.bin", 4),
            ("account/.config/browser/ordinary.txt", 3),
            ("account/.config/google-chrome/Protected", 8),
            ("account/.local/share/Trash/files/old.txt", 2),
            ("account/Downloads/not-guessed.txt", 6),
            ("profile/.rustup/toolchains/rustc", 11),
            ("profile/redirected-cache/cache.bin", 9),
            ("profile/plain.txt", 10),
        ]
        .into_iter()
        .map(|(name, bytes)| {
            let path = root.join(name);
            Entry {
                category: classify(&path),
                path,
                bytes,
                allocated: None,
                modified_secs: None,
                preview_stamp: None,
                #[cfg(target_os = "linux")]
                indexed_identity: None,
            }
        })
        .collect();
        let scan = Scan {
            root: root.to_owned(),
            logical_bytes: files.iter().map(|entry| entry.bytes).sum(),
            files,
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
        let plan_before = serde_json::to_vec(&plan::propose(&scan)).unwrap();
        let scan_before = serde_json::to_vec(&scan).unwrap();
        let (native_summary, native_plan) =
            role_summary_and_plan(&scan, &compatible_scope(native)).unwrap();
        let (account_summary, account_plan) =
            role_summary_and_plan(&scan, &compatible_scope(account)).unwrap();
        assert_eq!(
            native_summary.total(DeveloperDataLocation).logical_bytes,
            11
        );
        assert_eq!(native_summary.total(CacheLocation).logical_bytes, 9);
        assert!(!native_summary.applicable(PersonalFiles));
        assert_eq!(
            account_summary.total(DeveloperDataLocation).logical_bytes,
            50
        );
        assert_eq!(account_summary.total(CacheLocation).logical_bytes, 4);
        assert_eq!(account_summary.total(AppDataLocation).logical_bytes, 3);
        assert_eq!(account_summary.total(Trash).logical_bytes, 2);
        assert_eq!(account_summary.hints[2].role, Other);
        assert_eq!(account_summary.hints[3].evidence, Evidence::ProtectedScope);
        assert_eq!(account_summary.hints[3].role, VersionControlNamed);
        assert_eq!(account_summary.hints[6].evidence, Evidence::ProtectedScope);
        assert_eq!(account_summary.hints[6].role, BrowserNamed);
        assert_eq!(account_summary.hints[8].role, Other);
        assert_eq!(account_summary.hints[9].role, Other);
        assert_eq!(account_summary.hints[10].role, Other);
        assert_eq!(account_summary.total(DeveloperArtifact).logical_bytes, 0);
        assert_eq!(native_summary.logical_bytes, scan.logical_bytes);
        assert_eq!(account_summary.logical_bytes, scan.logical_bytes);
        assert_eq!(serde_json::to_vec(&native_plan).unwrap(), plan_before);
        assert_eq!(serde_json::to_vec(&account_plan).unwrap(), plan_before);
        assert_eq!(serde_json::to_vec(&scan).unwrap(), scan_before);
        let (unknown, origin) = select_user_anchors(
            true,
            || panic!("never fall back to isolated profile"),
            || None,
        );
        assert!(unknown.is_empty());
        assert_eq!(origin, ScopeOrigin::AccountHomeUnavailable);
    }

    #[test]
    fn cargo_home_is_only_an_explicit_home_relative_tool_location() {
        #[cfg(unix)]
        let home = std::path::Path::new("/fixture/account");
        #[cfg(windows)]
        let home = std::path::Path::new(r"C:\fixture\account");
        let mut anchors = Vec::new();
        add_cargo_home(&mut anchors, None);
        assert!(anchors.is_empty());
        add_cargo_home(&mut anchors, Some(std::path::Path::new("relative")));
        assert!(anchors.is_empty());
        add_cargo_home(&mut anchors, Some(home));
        assert_eq!(
            anchors,
            vec![Anchor {
                path: home.join(".cargo"),
                role: StorageRole::DeveloperDataLocation
            }]
        );
    }

    #[test]
    fn unclassified_membership_intersects_order_and_refuses_stale_indices() {
        let cancel = AtomicBool::new(false);
        let mut ordered = vec![3, 1, 2, 0, 100];
        assert!(retain_unclassified(
            &mut ordered,
            &[true, false, true, false],
            &cancel
        ));
        assert_eq!(ordered, vec![2, 0]);
        cancel.store(true, Ordering::Relaxed);
        assert!(!retain_unclassified(
            &mut ordered,
            &[true, false, true, false],
            &cancel
        ));
        assert!(ordered.is_empty());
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
