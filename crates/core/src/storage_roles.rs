//! A second, read-only classification axis over an existing inventory.
//!
//! These are location and candidate hints, not verified ownership, file types,
//! cleanup approvals or free-space estimates. No path is reopened here.
use crate::{
    plan::{self, CandidateKind, CleanupPlan},
    scan::Scan,
};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    path::{Component, Path, PathBuf},
};

const MAX_ANCHORS: usize = 64;
const MAX_ANCHOR_COMPONENTS: usize = 64;
const MAX_ANCHOR_BYTES: usize = 4096;
const MAX_ENTRIES: usize = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum StorageRole {
    Trash,
    SystemLocation,
    AppLocation,
    AppDataLocation,
    CacheLocation,
    DeveloperArtifact,
    DeveloperDataLocation,
    PersonalFiles,
    BrowserNamed,
    VersionControlNamed,
    OtherProtected,
    Other,
}

impl StorageRole {
    pub const ALL: [Self; 12] = [
        Self::Trash,
        Self::SystemLocation,
        Self::AppLocation,
        Self::AppDataLocation,
        Self::CacheLocation,
        Self::DeveloperArtifact,
        Self::DeveloperDataLocation,
        Self::PersonalFiles,
        Self::BrowserNamed,
        Self::VersionControlNamed,
        Self::OtherProtected,
        Self::Other,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    const fn is_location(self) -> bool {
        !matches!(
            self,
            Self::DeveloperArtifact
                | Self::BrowserNamed
                | Self::VersionControlNamed
                | Self::OtherProtected
                | Self::Other
        )
    }
}

/// A local caller's explicit directory-location hint. The constructor checks
/// path syntax and conflicts, not the filesystem, ownership or existence.
/// Do not synthesize native anchors for an imported/remote inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    pub path: PathBuf,
    pub role: StorageRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeError {
    TooManyAnchors,
    InvalidAnchor,
    ProtectedAnchor,
    DuplicateAnchor,
    ConflictingOverlap,
}

#[derive(Debug, Default)]
struct Node {
    role: Option<StorageRole>,
    children: HashMap<OsString, Node>,
}

/// Validated lexical anchor set. Native spelling is preserved; aliases or
/// case differences that cannot be matched exactly remain unclassified.
#[derive(Debug, Default)]
pub struct RoleScope {
    anchors: Vec<Anchor>,
    trie: Node,
}

fn absolute_path(path: &Path) -> bool {
    path.is_absolute()
        && !path.as_os_str().as_encoded_bytes().contains(&0)
        && path.components().all(|part| {
            matches!(
                part,
                Component::Prefix(_) | Component::RootDir | Component::Normal(_)
            )
        })
}

fn local_anchor_path(path: &Path) -> bool {
    #[cfg(windows)]
    let native_local = {
        use std::path::Prefix;
        matches!(
            path.components().next(),
            Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        )
    };
    #[cfg(not(windows))]
    let native_local = true;
    native_local
        && absolute_path(path)
        && path.file_name().is_some()
        && path.components().count() <= MAX_ANCHOR_COMPONENTS
        && path.as_os_str().len() <= MAX_ANCHOR_BYTES
}

fn trash_name(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            ["Trash", ".Trash", ".Trashes", "$Recycle.Bin", "Recycler"]
                .iter()
                .any(|known| name.eq_ignore_ascii_case(known))
                || name
                    .split_at_checked(".Trash-".len())
                    .is_some_and(|(prefix, uid)| {
                        prefix.eq_ignore_ascii_case(".Trash-")
                            && !uid.is_empty()
                            && uid.bytes().all(|byte| byte.is_ascii_digit())
                    })
        })
}

// The same exact component comparison that the trie uses, including native
// prefix spelling. Do not advertise a role anchor that the trie cannot match.
fn component_prefix(path: &Path, prefix: &Path) -> bool {
    let mut components = path.components();
    prefix.components().all(|expected| {
        components
            .next()
            .is_some_and(|actual| actual.as_os_str() == expected.as_os_str())
    })
}

fn valid_overlap(parent: StorageRole, child: StorageRole) -> bool {
    parent == child
        || matches!(
            (parent, child),
            (
                StorageRole::AppDataLocation,
                StorageRole::CacheLocation | StorageRole::Trash
            ) | (
                StorageRole::PersonalFiles,
                StorageRole::AppDataLocation | StorageRole::CacheLocation | StorageRole::Trash
            ) | (StorageRole::SystemLocation, StorageRole::AppLocation)
        )
}

impl RoleScope {
    pub fn new(anchors: Vec<Anchor>) -> Result<Self, ScopeError> {
        if anchors.len() > MAX_ANCHORS {
            return Err(ScopeError::TooManyAnchors);
        }
        for (index, anchor) in anchors.iter().enumerate() {
            if !anchor.role.is_location() || !local_anchor_path(&anchor.path) {
                return Err(ScopeError::InvalidAnchor);
            }
            // A caller cannot rebrand a browser/key/recovery directory a safe
            // location. The one intentional Trash exception is an explicitly
            // supplied standard Trash-named directory outside protected parents.
            if anchor.role == StorageRole::Trash {
                if !trash_name(&anchor.path) {
                    return Err(ScopeError::InvalidAnchor);
                }
                if anchor
                    .path
                    .parent()
                    .is_some_and(|parent| plan::is_protected_cleanup_path(parent, false))
                {
                    return Err(ScopeError::ProtectedAnchor);
                }
            } else if plan::is_protected_cleanup_path(&anchor.path, false) {
                return Err(ScopeError::ProtectedAnchor);
            }
            for other in &anchors[..index] {
                if anchor.path == other.path {
                    return Err(ScopeError::DuplicateAnchor);
                }
                if component_prefix(&anchor.path, &other.path)
                    && !valid_overlap(other.role, anchor.role)
                    || component_prefix(&other.path, &anchor.path)
                        && !valid_overlap(anchor.role, other.role)
                {
                    return Err(ScopeError::ConflictingOverlap);
                }
            }
        }

        let mut trie = Node::default();
        for anchor in &anchors {
            let mut node = &mut trie;
            for part in anchor.path.components() {
                node = node
                    .children
                    .entry(part.as_os_str().to_os_string())
                    .or_default();
            }
            node.role = Some(anchor.role);
        }
        Ok(Self { anchors, trie })
    }

    /// Only proper descendants of an anchor count as part of that location.
    fn location(&self, file: &Path) -> Option<StorageRole> {
        let mut node = &self.trie;
        let mut matched = None;
        for part in file.parent()?.components() {
            let Some(child) = node.children.get(part.as_os_str()) else {
                break;
            };
            node = child;
            if let Some(role) = node.role {
                matched = Some(role);
            }
        }
        matched
    }

    fn locations_in_scope(&self, root: &Path) -> [bool; StorageRole::ALL.len()] {
        let mut present = [false; StorageRole::ALL.len()];
        for anchor in &self.anchors {
            if component_prefix(&anchor.path, root) || component_prefix(root, &anchor.path) {
                present[anchor.role.index()] = true;
            }
        }
        present
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    ExplicitLocation,
    IndexedCandidate(CandidateKind),
    ProtectedScope,
    NoEvidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoleHint {
    pub role: StorageRole,
    pub evidence: Evidence,
}

impl RoleHint {
    fn location(role: StorageRole) -> Self {
        Self {
            role,
            evidence: Evidence::ExplicitLocation,
        }
    }

    fn other(evidence: Evidence) -> Self {
        Self {
            role: StorageRole::Other,
            evidence,
        }
    }
}

fn classify_role(file: &Path, scope: &RoleScope, candidate: Option<CandidateKind>) -> RoleHint {
    let location = scope.location(file);
    // Trash remains Trash, never a suggestion. Existing protected namespace
    // evidence takes precedence over generic app/cache/personal locations.
    if location == Some(StorageRole::Trash) {
        return RoleHint::location(StorageRole::Trash);
    }
    if let Some(protection) = plan::protected_location(file) {
        let role = match protection {
            plan::ProtectedLocation::BrowserNamed => StorageRole::BrowserNamed,
            plan::ProtectedLocation::VersionControlNamed => StorageRole::VersionControlNamed,
            plan::ProtectedLocation::Other => StorageRole::OtherProtected,
        };
        return RoleHint {
            role,
            evidence: Evidence::ProtectedScope,
        };
    }
    if let Some(
        role @ (StorageRole::SystemLocation
        | StorageRole::AppLocation
        | StorageRole::AppDataLocation
        | StorageRole::DeveloperDataLocation),
    ) = location
    {
        return RoleHint::location(role);
    }

    if let Some(kind) = candidate {
        let role = match kind {
            CandidateKind::Cargo
            | CandidateKind::PythonBytecode
            | CandidateKind::VitePrebundle
            | CandidateKind::RuffCache
            | CandidateKind::PytestCache => Some(StorageRole::DeveloperArtifact),
            CandidateKind::NpmContent => Some(StorageRole::CacheLocation),
            CandidateKind::FirefoxHttp | CandidateKind::CacheDirectory => None,
        };
        if let Some(role) = role {
            return RoleHint {
                role,
                evidence: Evidence::IndexedCandidate(kind),
            };
        }
    }
    if let Some(role) = location {
        RoleHint::location(role)
    } else {
        RoleHint::other(Evidence::NoEvidence)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RoleTotal {
    pub files: usize,
    pub logical_bytes: u64,
    /// The indexed logical sum exceeded the u64 reporting range.
    pub saturated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coverage {
    pub cancelled: bool,
    pub truncated: bool,
    pub errors: u64,
    pub excluded_directories: u64,
    pub skipped_links: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleSummary {
    totals: [RoleTotal; StorageRole::ALL.len()],
    /// Exactly aligned to the existing `Scan::files` order for later read-only filtering.
    pub hints: Vec<RoleHint>,
    /// Aligned to the exact plan returned with this summary, not a new eligibility policy.
    pub candidate_roles: Vec<StorageRole>,
    applicable_locations: [bool; StorageRole::ALL.len()],
    pub logical_bytes: u64,
    pub saturated: bool,
    pub coverage: Coverage,
}

impl RoleSummary {
    pub fn total(&self, role: StorageRole) -> RoleTotal {
        self.totals[role.index()]
    }

    /// Whether the supplied evidence supports showing an indexed result for
    /// this role. A zero for an unsupported location is not a measured size.
    pub fn applicable(&self, role: StorageRole) -> bool {
        matches!(role, StorageRole::DeveloperArtifact | StorageRole::Other)
            || self.applicable_locations[role.index()]
            || self.total(role).files > 0
    }

    /// Only the fraction of the observed logical inventory, never the volume.
    pub fn share(&self, role: StorageRole) -> Option<f64> {
        if self.logical_bytes == 0 || self.saturated || !self.applicable(role) {
            return None;
        }
        Some(self.total(role).logical_bytes as f64 / self.logical_bytes as f64)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleError {
    InvalidRoot,
    TooManyEntries,
    InvalidEntry,
    DuplicateEntry,
    InconsistentLogicalTotal,
}

/// Partition the bounded, immutable inventory. Hard-link aliases deliberately
/// follow the scan's existing logical-per-path convention; per-entry allocated
/// bytes are never summed as those can describe the same inode twice.
pub fn role_summary(scan: &Scan, scope: &RoleScope) -> Result<RoleSummary, RoleError> {
    role_summary_and_plan(scan, scope).map(|(summary, _)| summary)
}

/// Produce the storage-purpose summary and the usual review-only cleanup plan
/// together. Both results describe the same immutable snapshot and reuse one
/// planner pass. The returned plan grants no authorization or new I/O.
pub fn role_summary_and_plan(
    scan: &Scan,
    scope: &RoleScope,
) -> Result<(RoleSummary, CleanupPlan), RoleError> {
    if !absolute_path(&scan.root) {
        return Err(RoleError::InvalidRoot);
    }
    if scan.files.len() > MAX_ENTRIES {
        return Err(RoleError::TooManyEntries);
    }

    // Validate the inventory before interpreting a caller-constructed Scan.
    // Drop the borrowed path set before building candidates to cap peak memory.
    let mut seen = HashSet::with_capacity(scan.files.len());
    let mut logical = 0u128;
    for entry in &scan.files {
        let relative = entry
            .path
            .strip_prefix(&scan.root)
            .map_err(|_| RoleError::InvalidEntry)?;
        if !absolute_path(&entry.path)
            || !component_prefix(&entry.path, &scan.root)
            || relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(RoleError::InvalidEntry);
        }
        if !seen.insert(entry.path.as_path()) {
            return Err(RoleError::DuplicateEntry);
        }
        logical += u128::from(entry.bytes);
    }
    drop(seen);
    let saturated = logical > u128::from(u64::MAX);
    if logical.min(u128::from(u64::MAX)) as u64 != scan.logical_bytes {
        return Err(RoleError::InconsistentLogicalTotal);
    }

    // Reuse the review planner's exact, marker-backed, protected-scope rules.
    // Borrow its keys rather than copying them; the caller can reuse the plan
    // instead of repeating the default planner pass on the same snapshot.
    let cleanup = plan::propose(scan);
    let candidates: HashMap<_, _> = cleanup
        .candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| (candidate.path.as_path(), (index, candidate.kind)))
        .collect();
    let mut counts = [0usize; StorageRole::ALL.len()];
    let mut bytes = [0u128; StorageRole::ALL.len()];
    let mut hints = Vec::with_capacity(scan.files.len());
    let mut candidate_roles = vec![StorageRole::Other; cleanup.candidates.len()];
    for entry in &scan.files {
        let candidate = candidates.get(entry.path.as_path()).copied();
        let hint = classify_role(&entry.path, scope, candidate.map(|(_, kind)| kind));
        if let Some((index, _)) = candidate {
            candidate_roles[index] = hint.role;
        }
        counts[hint.role.index()] += 1;
        bytes[hint.role.index()] += u128::from(entry.bytes);
        hints.push(hint);
    }
    let totals = std::array::from_fn(|index| RoleTotal {
        files: counts[index],
        logical_bytes: bytes[index].min(u128::from(u64::MAX)) as u64,
        saturated: bytes[index] > u128::from(u64::MAX),
    });
    let summary = RoleSummary {
        totals,
        hints,
        candidate_roles,
        applicable_locations: scope.locations_in_scope(&scan.root),
        logical_bytes: scan.logical_bytes,
        saturated,
        coverage: Coverage {
            cancelled: scan.cancelled,
            truncated: scan.truncated,
            errors: scan.error_count,
            excluded_directories: scan.excluded_directories,
            skipped_links: scan.skipped_links,
        },
    };
    Ok((summary, cleanup))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        classify::classify,
        scan::{Entry, ScanCoverage},
    };

    fn fixture_root() -> PathBuf {
        #[cfg(windows)]
        return PathBuf::from(r"C:\pira-role-fixture");
        #[cfg(not(windows))]
        PathBuf::from("/pira-role-fixture")
    }

    fn synthetic(root: &Path, entries: &[(&str, u64)]) -> Scan {
        let mut category_bytes = std::collections::BTreeMap::new();
        let files: Vec<_> = entries
            .iter()
            .map(|(name, bytes)| {
                let path = root.join(name);
                let category = classify(&path);
                let total = category_bytes.entry(category).or_insert(0u64);
                *total = total.saturating_add(*bytes);
                Entry {
                    path,
                    bytes: *bytes,
                    allocated: Some(4096),
                    modified_secs: None,
                    category,
                    #[cfg(target_os = "linux")]
                    preview_stamp: None,
                    #[cfg(target_os = "linux")]
                    indexed_identity: None,
                }
            })
            .collect();
        Scan {
            root: root.to_owned(),
            files,
            logical_bytes: entries
                .iter()
                .fold(0u64, |total, (_, bytes)| total.saturating_add(*bytes)),
            allocated_bytes: Some(4096),
            category_bytes,
            directories: 1,
            skipped_links: 0,
            excluded_directories: 0,
            errors: Vec::new(),
            error_count: 0,
            coverage: ScanCoverage::default(),
            cancelled: false,
            truncated: false,
        }
    }

    fn anchor(root: &Path, relative: &str, role: StorageRole) -> Anchor {
        Anchor {
            path: root.join(relative),
            role,
        }
    }

    fn partition(summary: &RoleSummary, scan: &Scan) {
        assert_eq!(summary.hints.len(), scan.files.len());
        assert_eq!(
            StorageRole::ALL
                .iter()
                .map(|role| summary.total(*role).files)
                .sum::<usize>(),
            scan.files.len()
        );
        assert_eq!(
            StorageRole::ALL.iter().fold(0u64, |sum, role| sum
                .saturating_add(summary.total(*role).logical_bytes)),
            scan.logical_bytes
        );
    }

    #[test]
    fn developer_tool_locations_are_not_the_same_as_artifact_candidates() {
        use StorageRole::*;
        let root = fixture_root();
        let scope = RoleScope::new(vec![
            anchor(&root, "home/.rustup", DeveloperDataLocation),
            anchor(&root, "home/.nvm", DeveloperDataLocation),
        ])
        .unwrap();
        let scan = synthetic(
            &root,
            &[
                ("home/.rustup/toolchains/rustc", 20),
                ("home/.nvm/versions/node/node", 30),
                ("home/.rustup-other/unrelated", 7),
                ("home/.nvm/.git/config", 5),
            ],
        );
        let scan_before = serde_json::to_vec(&scan).unwrap();
        let plan_before = serde_json::to_vec(&plan::propose(&scan)).unwrap();
        let (summary, cleanup) = role_summary_and_plan(&scan, &scope).unwrap();
        partition(&summary, &scan);
        assert_eq!(summary.total(DeveloperDataLocation).logical_bytes, 50);
        assert_eq!(summary.total(DeveloperArtifact).logical_bytes, 0);
        assert_eq!(summary.hints[2].evidence, Evidence::NoEvidence);
        assert_eq!(summary.hints[3].evidence, Evidence::ProtectedScope);
        assert_eq!(summary.hints[3].role, VersionControlNamed);
        assert_eq!(serde_json::to_vec(&cleanup).unwrap(), plan_before);
        assert_eq!(serde_json::to_vec(&scan).unwrap(), scan_before);
    }

    #[test]
    fn exact_role_partition_is_independent_of_extension_and_allocation() {
        use StorageRole::*;
        let root = fixture_root();
        let scope = RoleScope::new(vec![
            anchor(&root, "home/.local/share", AppDataLocation),
            anchor(&root, "home/.local/share/Trash", Trash),
            anchor(&root, "home/.local/share/specific-cache", CacheLocation),
            anchor(&root, "home/.cache", CacheLocation),
            anchor(&root, "home/Documents", PersonalFiles),
            anchor(&root, "system", SystemLocation),
            anchor(&root, "system/apps/Editor", AppLocation),
        ])
        .unwrap();
        let cases = [
            (
                "home/.local/share/Trash/files/deleted.png",
                3,
                Trash,
                Evidence::ExplicitLocation,
            ),
            (
                "home/.local/share/app/state.json",
                5,
                AppDataLocation,
                Evidence::ExplicitLocation,
            ),
            (
                "home/.local/share/specific-cache/data",
                7,
                CacheLocation,
                Evidence::ExplicitLocation,
            ),
            (
                "home/.cache/photo.png",
                11,
                CacheLocation,
                Evidence::ExplicitLocation,
            ),
            (
                "home/.cache/project/__pycache__/module.cpython-312.pyc",
                13,
                DeveloperArtifact,
                Evidence::IndexedCandidate(CandidateKind::PythonBytecode),
            ),
            (
                "home/.cache/google-chrome/Default/__pycache__/module.cpython-312.pyc",
                17,
                BrowserNamed,
                Evidence::ProtectedScope,
            ),
            (
                "home/.local/share/.git/__pycache__/module.cpython-312.pyc",
                19,
                VersionControlNamed,
                Evidence::ProtectedScope,
            ),
            (
                "home/.local/share/app/__pycache__/module.cpython-312.pyc",
                23,
                AppDataLocation,
                Evidence::ExplicitLocation,
            ),
            (
                "home/Documents/photo.png",
                29,
                PersonalFiles,
                Evidence::ExplicitLocation,
            ),
            ("home/Documents2/photo.png", 31, Other, Evidence::NoEvidence),
            ("home/.cache2/photo.png", 37, Other, Evidence::NoEvidence),
            (
                "system/apps/Editor/binary",
                41,
                AppLocation,
                Evidence::ExplicitLocation,
            ),
            (
                "system/service.log",
                43,
                SystemLocation,
                Evidence::ExplicitLocation,
            ),
            (
                "home/Documents/project/pyproject.toml",
                1,
                PersonalFiles,
                Evidence::ExplicitLocation,
            ),
            (
                "home/Documents/project/.pytest_cache/CACHEDIR.TAG",
                1,
                PersonalFiles,
                Evidence::ExplicitLocation,
            ),
            (
                "home/Documents/project/.pytest_cache/.gitignore",
                1,
                PersonalFiles,
                Evidence::ExplicitLocation,
            ),
            (
                "home/Documents/project/.pytest_cache/README.md",
                1,
                PersonalFiles,
                Evidence::ExplicitLocation,
            ),
            (
                "home/Documents/project/.pytest_cache/v/cache/nodeids",
                47,
                DeveloperArtifact,
                Evidence::IndexedCandidate(CandidateKind::PytestCache),
            ),
            (
                "home/Documents/project/.pytest_cache/v/plugin/nodeids",
                53,
                PersonalFiles,
                Evidence::ExplicitLocation,
            ),
            (
                "home/Documents/incomplete/.pytest_cache/v/cache/nodeids",
                59,
                PersonalFiles,
                Evidence::ExplicitLocation,
            ),
            (
                "unconfigured/Trash/ordinary.txt",
                61,
                Other,
                Evidence::NoEvidence,
            ),
        ];
        let entries: Vec<_> = cases
            .iter()
            .map(|(path, bytes, _, _)| (*path, *bytes))
            .collect();
        let scan = synthetic(&root, &entries);
        let (summary, plan) = role_summary_and_plan(&scan, &scope).unwrap();
        partition(&summary, &scan);
        assert_eq!(summary.candidate_roles.len(), plan.candidates.len());
        for (candidate, role) in plan.candidates.iter().zip(&summary.candidate_roles) {
            let index = scan
                .files
                .iter()
                .position(|entry| entry.path == candidate.path)
                .unwrap();
            assert_eq!(*role, summary.hints[index].role);
            assert!(!candidate.selected);
        }
        assert!(summary.candidate_roles.contains(&AppDataLocation));
        assert!(summary.candidate_roles.contains(&DeveloperArtifact));
        for (hint, (path, _, role, evidence)) in summary.hints.iter().zip(cases) {
            assert_eq!(*hint, RoleHint { role, evidence }, "{path}");
        }
        // Both pictures keep their extension-based Image category while their
        // purpose differs. Allocated bytes supplied per entry never enter totals.
        assert_eq!(scan.files[3].category, scan.files[8].category);
        assert_eq!(summary.total(CacheLocation).logical_bytes, 18);
        assert_eq!(summary.total(DeveloperArtifact).logical_bytes, 60);
        assert_eq!(summary.total(AppDataLocation).logical_bytes, 28);
        assert_eq!(summary.total(Trash).logical_bytes, 3);
        assert_eq!(
            summary.share(CacheLocation),
            Some(18. / scan.logical_bytes as f64)
        );
        let exact = synthetic(&root, &[("home/Documents", 67)]);
        assert_eq!(role_summary(&exact, &scope).unwrap().hints[0].role, Other);
    }

    #[test]
    fn protected_namespace_partition_is_exact_and_keeps_cleanup_plan_unchanged() {
        use StorageRole::*;
        let root = fixture_root();
        let scope = RoleScope::new(vec![anchor(&root, "home", PersonalFiles)]).unwrap();
        let cases = [
            ("home/.config/google-chrome/Default/History", BrowserNamed),
            (
                "home/AppData/Local/Google/Chrome/User Data/Preferences",
                BrowserNamed,
            ),
            ("home/Library/Caches/com.apple.Safari/cache", BrowserNamed),
            ("home/.git/objects/pack", VersionControlNamed),
            ("home/.hg/store/data", VersionControlNamed),
            ("home/.SVN/wc.db", VersionControlNamed),
            ("home/.ssh/id_key", OtherProtected),
            ("home/.gnupg/private-key", OtherProtected),
            ("home/.local/share/Trash/files/document", OtherProtected),
            ("home/$Recycle.Bin/document", OtherProtected),
            ("home/.git/google-chrome/record", VersionControlNamed),
            ("home/google-chrome/.git/record", BrowserNamed),
            ("home/chromebook/photos.jpg", PersonalFiles),
            ("home/.github/workflows/ci.yml", PersonalFiles),
            ("home/photos/trash.txt", PersonalFiles),
        ];
        let entries: Vec<_> = cases.iter().map(|(name, _)| (*name, 1)).collect();
        let scan = synthetic(&root, &entries);
        let (summary, actual_plan) = role_summary_and_plan(&scan, &scope).unwrap();
        partition(&summary, &scan);
        for ((name, role), hint) in cases.iter().zip(&summary.hints) {
            assert_eq!(hint.role, *role, "{name}");
            assert_eq!(
                hint.evidence == Evidence::ProtectedScope,
                plan::is_protected_cleanup_path(&root.join(name), false),
                "{name}"
            );
        }
        assert_eq!(summary.total(BrowserNamed).files, 4);
        assert_eq!(summary.total(VersionControlNamed).files, 4);
        assert_eq!(summary.total(OtherProtected).files, 4);
        assert_eq!(summary.total(PersonalFiles).files, 3);
        assert_eq!(summary.total(Other).files, 0);
        assert_eq!(
            serde_json::to_vec(&actual_plan).unwrap(),
            serde_json::to_vec(&plan::propose(&scan)).unwrap()
        );
    }

    #[test]
    fn anchor_configuration_rejects_ambiguous_or_protected_locations() {
        use StorageRole::*;
        let root = fixture_root();
        let check = |anchors, error| assert_eq!(RoleScope::new(anchors).unwrap_err(), error);

        check(
            vec![anchor(&root, "home/../bad", CacheLocation)],
            ScopeError::InvalidAnchor,
        );
        check(
            vec![Anchor {
                path: PathBuf::from(".cache"),
                role: CacheLocation,
            }],
            ScopeError::InvalidAnchor,
        );
        check(
            vec![anchor(&root, "home", DeveloperArtifact)],
            ScopeError::InvalidAnchor,
        );
        check(
            vec![anchor(&root, "home/.ssh", PersonalFiles)],
            ScopeError::ProtectedAnchor,
        );
        check(
            vec![anchor(&root, "home/.cache/chrome", CacheLocation)],
            ScopeError::ProtectedAnchor,
        );
        check(
            vec![anchor(&root, "home/.ssh/Trash", Trash)],
            ScopeError::ProtectedAnchor,
        );
        check(
            vec![anchor(&root, "home/waste", Trash)],
            ScopeError::InvalidAnchor,
        );
        check(
            vec![anchor(&root, "home/cache\0", CacheLocation)],
            ScopeError::InvalidAnchor,
        );
        check(
            vec![
                anchor(&root, "home", AppDataLocation),
                anchor(&root, "home", PersonalFiles),
            ],
            ScopeError::DuplicateAnchor,
        );
        for anchors in [
            vec![
                anchor(&root, "home", CacheLocation),
                anchor(&root, "home/data", AppDataLocation),
            ],
            vec![
                anchor(&root, "home/data", AppDataLocation),
                anchor(&root, "home", CacheLocation),
            ],
        ] {
            check(anchors, ScopeError::ConflictingOverlap);
        }
        check(
            (0..=MAX_ANCHORS)
                .map(|i| anchor(&root, &format!("home/{i}"), PersonalFiles))
                .collect(),
            ScopeError::TooManyAnchors,
        );

        let scope = RoleScope::new(vec![anchor(&root, "outside", CacheLocation)]).unwrap();
        let scan = synthetic(&root.join("selected"), &[("file.txt", 1)]);
        let summary = role_summary(&scan, &scope).unwrap();
        assert!(!summary.applicable(CacheLocation));
        assert_eq!(summary.share(CacheLocation), None);
        assert_eq!(summary.hints[0].role, Other);
    }

    #[test]
    fn combined_summary_and_cleanup_preserve_the_default_plan() {
        let root = fixture_root();
        let scan = synthetic(
            &root,
            &[
                ("project/pyproject.toml", 10),
                ("project/.pytest_cache/README.md", 1),
                ("project/.pytest_cache/.gitignore", 1),
                ("project/.pytest_cache/CACHEDIR.TAG", 1),
                ("project/.pytest_cache/v/cache/lastfailed", 9),
                ("ordinary.txt", 100),
            ],
        );
        let scope = RoleScope::default();
        let (summary, plan) = role_summary_and_plan(&scan, &scope).unwrap();
        assert_eq!(summary, role_summary(&scan, &scope).unwrap());
        assert_eq!(
            serde_json::to_value(plan).unwrap(),
            serde_json::to_value(plan::propose(&scan)).unwrap()
        );
        partition(&summary, &scan);
        assert_eq!(
            summary.total(StorageRole::DeveloperArtifact).logical_bytes,
            9
        );
    }

    #[test]
    fn empty_scope_and_partial_inventory_never_guess_missing_bytes() {
        let root = fixture_root();
        let mut scan = synthetic(&root, &[("Documents/photo.png", 5)]);
        scan.cancelled = true;
        scan.truncated = true;
        scan.error_count = 2;
        scan.excluded_directories = 3;
        scan.skipped_links = 4;
        let scope = RoleScope::default();
        let summary = role_summary(&scan, &scope).unwrap();
        partition(&summary, &scan);
        assert_eq!(
            summary.coverage,
            Coverage {
                cancelled: true,
                truncated: true,
                errors: 2,
                excluded_directories: 3,
                skipped_links: 4
            }
        );
        assert_eq!(summary.share(StorageRole::Other), Some(1.));
        for unclassified in [
            StorageRole::Trash,
            StorageRole::AppLocation,
            StorageRole::AppDataLocation,
            StorageRole::CacheLocation,
            StorageRole::DeveloperDataLocation,
            StorageRole::SystemLocation,
            StorageRole::PersonalFiles,
            StorageRole::BrowserNamed,
            StorageRole::VersionControlNamed,
            StorageRole::OtherProtected,
        ] {
            assert!(!summary.applicable(unclassified));
            assert_eq!(summary.share(unclassified), None);
        }
        let zero = role_summary(&synthetic(&root, &[("zero", 0)]), &scope).unwrap();
        assert_eq!(zero.total(StorageRole::Other).files, 1);
        assert_eq!(zero.share(StorageRole::Other), None);
        let full = role_summary(&synthetic(&root, &[("a", u64::MAX), ("b", 1)]), &scope).unwrap();
        assert!(full.saturated && full.total(StorageRole::Other).saturated);
        assert_eq!(full.logical_bytes, u64::MAX);
        assert_eq!(full.share(StorageRole::Other), None);
    }

    #[test]
    fn malformed_or_duplicate_inventories_refuse_classification() {
        let root = fixture_root();
        let scope = RoleScope::default();
        let mut scan = synthetic(&root, &[("file.txt", 1), ("file.txt", 2)]);
        assert_eq!(role_summary(&scan, &scope), Err(RoleError::DuplicateEntry));
        scan.files[1].path = PathBuf::from("relative");
        assert_eq!(role_summary(&scan, &scope), Err(RoleError::InvalidEntry));
        scan.files[1].path = root.join("sub/../escape");
        assert_eq!(role_summary(&scan, &scope), Err(RoleError::InvalidEntry));
        scan.files[1].path = root.clone();
        assert_eq!(role_summary(&scan, &scope), Err(RoleError::InvalidEntry));
        scan.files[1].path = root.parent().unwrap().join("outside.txt");
        assert_eq!(role_summary(&scan, &scope), Err(RoleError::InvalidEntry));
        scan.files[1].path = root.join("also.txt");
        scan.logical_bytes = 123;
        assert_eq!(
            role_summary(&scan, &scope),
            Err(RoleError::InconsistentLogicalTotal)
        );
        scan.root = PathBuf::from("relative");
        assert_eq!(role_summary(&scan, &scope), Err(RoleError::InvalidRoot));
    }

    #[test]
    fn actual_inventory_remains_a_pure_snapshot_after_fixture_disappears() {
        use std::{fs, sync::atomic::AtomicBool};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::create_dir(root.join("cache")).unwrap();
        fs::create_dir(root.join("personal")).unwrap();
        fs::write(root.join("personal/report.txt"), b"abc").unwrap();
        #[cfg(unix)]
        {
            fs::hard_link(
                root.join("personal/report.txt"),
                root.join("cache/alias.txt"),
            )
            .unwrap();
            std::os::unix::fs::symlink(
                root.join("personal/report.txt"),
                root.join("cache/symbolic.txt"),
            )
            .unwrap();
        }
        #[cfg(not(unix))]
        fs::write(root.join("cache/alias.txt"), b"abc").unwrap();
        let scan = crate::scan::scan(
            &root,
            &crate::scan::ScanOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let scope = RoleScope::new(vec![
            anchor(&root, "cache", StorageRole::CacheLocation),
            anchor(&root, "personal", StorageRole::PersonalFiles),
        ])
        .unwrap();
        let before = role_summary(&scan, &scope).unwrap();
        partition(&before, &scan);
        assert_eq!(before.logical_bytes, 6);
        assert_eq!(before.total(StorageRole::CacheLocation).logical_bytes, 3);
        assert_eq!(before.total(StorageRole::PersonalFiles).logical_bytes, 3);
        assert_eq!(fs::read(root.join("personal/report.txt")).unwrap(), b"abc");
        temp.close().unwrap();
        let after = role_summary(&scan, &scope).unwrap();
        assert_eq!(
            before, after,
            "role summary must not query the now-missing fixture"
        );
    }

    #[test]
    fn bounded_anchor_trie_partitions_a_large_synthetic_inventory() {
        // Exercise the configured maximum number of anchors without filesystem
        // work or timing-dependent assertions. A later benchmark may time this.
        let root = fixture_root();
        let scope = RoleScope::new(
            (0..MAX_ANCHORS)
                .map(|i| {
                    anchor(
                        &root,
                        &format!("home/cache-{i}"),
                        StorageRole::CacheLocation,
                    )
                })
                .collect(),
        )
        .unwrap();
        let names: Vec<_> = (0..MAX_ANCHORS)
            .flat_map(|i| (0..128).map(move |j| format!("home/cache-{i}/deep/nested/file-{j}.txt")))
            .collect();
        let entries: Vec<_> = names.iter().map(|name| (name.as_str(), 1)).collect();
        let scan = synthetic(&root, &entries);
        let summary = role_summary(&scan, &scope).unwrap();
        partition(&summary, &scan);
        assert_eq!(
            summary.total(StorageRole::CacheLocation).files,
            MAX_ANCHORS * 128
        );
        assert_eq!(summary.share(StorageRole::CacheLocation), Some(1.));
    }

    #[cfg(unix)]
    #[test]
    fn native_non_utf8_components_match_without_lossy_conversion() {
        use std::os::unix::ffi::OsStringExt;
        let root = fixture_root();
        let cache = root.join(OsString::from_vec(b"cache-\xff".to_vec()));
        let scope = RoleScope::new(vec![Anchor {
            path: cache.clone(),
            role: StorageRole::CacheLocation,
        }])
        .unwrap();
        let mut scan = synthetic(&root, &[("placeholder", 3)]);
        scan.files[0].path = cache.join("data");
        assert_eq!(
            role_summary(&scan, &scope).unwrap().hints[0].role,
            StorageRole::CacheLocation
        );
        scan.files[0].path = root.join("cache-�").join("data");
        assert_eq!(
            role_summary(&scan, &scope).unwrap().hints[0].role,
            StorageRole::Other
        );
    }
}
