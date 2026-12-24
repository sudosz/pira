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
    VitePrebundle,
    RuffCache,
    PytestCache,
    FirefoxHttp,
    /// Legacy filter retained for callers; arbitrary cache directories no longer yield candidates.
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
    propose_indexed(scan, filter)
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

// Only recognize CPython's conventional cache basename. A .pyc file copied or
// renamed elsewhere is not evidence of a generated cache.
fn python_bytecode(path: &Path) -> bool {
    if path.parent().and_then(Path::file_name) != Some(OsStr::new("__pycache__")) {
        return false;
    }
    let Some((base, tag)) = path
        .file_name()
        .and_then(OsStr::to_str)
        .and_then(|name| name.strip_suffix(".pyc"))
        .and_then(|stem| stem.rsplit_once(".cpython-"))
    else {
        return false;
    };
    let version = tag
        .strip_suffix(".opt-1")
        .or_else(|| tag.strip_suffix(".opt-2"))
        .unwrap_or(tag);
    !base.is_empty()
        && matches!(version.len(), 2 | 3)
        && version.starts_with('3')
        && version.bytes().all(|byte| byte.is_ascii_digit())
}

// npm cacache splits a hex digest across two 2-character directories and
// the remaining basename. Index files, package metadata and arbitrary content-
// v2 children must not appear as suggestions.
fn npm_content_entry(path: &Path) -> bool {
    let mut parts = path.components().rev().map(|part| part.as_os_str());
    let (Some(rest), Some(second), Some(first), Some(algorithm)) = (
        parts.next().and_then(OsStr::to_str),
        parts.next().and_then(OsStr::to_str),
        parts.next().and_then(OsStr::to_str),
        parts.next().and_then(OsStr::to_str),
    ) else {
        return false;
    };
    let digest_len = match algorithm {
        "sha1" => 40,
        "sha256" => 64,
        "sha384" => 96,
        "sha512" => 128,
        _ => return false,
    };
    rest.len() == digest_len - 4
        && first.len() == 2
        && second.len() == 2
        && [rest, second, first]
            .iter()
            .all(|part| part.bytes().all(|byte| byte.is_ascii_hexdigit()))
        && parts.next() == Some(OsStr::new("content-v2"))
        && parts.next() == Some(OsStr::new("_cacache"))
        && parts.next() == Some(OsStr::new(".npm"))
}

/// Vite's default client dependency cache (not arbitrary .vite folders).
/// Only direct .js/.js.map files, and only with lexical project/optimizer
/// markers already observed in this scan. No new I/O or content reads.
fn vite_cache_project(cache: &Path) -> Option<&Path> {
    if cache.file_name()? != "deps" {
        return None;
    }
    let vite = cache.parent()?;
    if vite.file_name()? != ".vite" {
        return None;
    }
    let modules = vite.parent()?;
    if modules.file_name()? != "node_modules" {
        return None;
    }
    modules.parent()
}

fn vite_project(path: &Path) -> Option<&Path> {
    let name = path.file_name()?.to_str()?;
    let stem = name
        .strip_suffix(".js")
        .or_else(|| name.strip_suffix(".js.map"))?;
    if stem.is_empty() {
        return None;
    }
    vite_cache_project(path.parent()?)
}

/// Ruff stores a u64 package/settings cache key directly below its versioned
/// default cache. Recognize stable release versions only, with no arbitrary
/// nested files, custom locations, or marker contents read.
fn ruff_project(path: &Path) -> Option<&Path> {
    fn decimal(value: &str) -> bool {
        !value.is_empty()
            && (value.len() == 1 || !value.starts_with('0'))
            && value.bytes().all(|byte| byte.is_ascii_digit())
    }
    let name = path.file_name()?.to_str()?;
    if !decimal(name) || name.parse::<u64>().is_err() {
        return None;
    }
    let version = path.parent()?;
    let mut parts = version.file_name()?.to_str()?.split('.');
    for _ in 0..3 {
        let part = parts.next()?;
        if !decimal(part) || part.parse::<u64>().is_err() {
            return None;
        }
    }
    if parts.next().is_some() {
        return None;
    }
    let cache = version.parent()?;
    if cache.file_name()? != ".ruff_cache" {
        return None;
    }
    cache.parent()
}

/// Only current pytest built-in test-state values in the default layout.
/// Arbitrary plugin values and marker files are not candidate data.
fn pytest_project(path: &Path) -> Option<&Path> {
    if !matches!(path.file_name()?.to_str()?, "nodeids" | "lastfailed") {
        return None;
    }
    let values = path.parent()?;
    if values.file_name()? != "cache" {
        return None;
    }
    let prefix = values.parent()?;
    if prefix.file_name()? != "v" {
        return None;
    }
    let cache = prefix.parent()?;
    if cache.file_name()? != ".pytest_cache" {
        return None;
    }
    let project = cache.parent()?;
    // A copied config inside an installed dependency or generated tree
    // does not establish that it is a developer-owned pytest project.
    if project.components().any(|component| {
        component.as_os_str().to_str().is_some_and(|name| {
            [
                "node_modules",
                "site-packages",
                "dist-packages",
                ".venv",
                "venv",
                "virtualenv",
                ".tox",
                ".nox",
                ".eggs",
                "build",
                "dist",
                "target",
                "__pycache__",
                ".pytest_cache",
                ".ruff_cache",
                ".mypy_cache",
            ]
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known))
        })
    }) {
        return None;
    }
    Some(project)
}

#[derive(Default)]
struct IndexedEvidence<'a> {
    vite: HashMap<&'a Path, u8>,
    ruff: HashMap<&'a Path, u8>,
    pytest: HashMap<&'a Path, u8>,
    cargo: HashMap<&'a Path, u8>,
}

// Gather all project marker evidence in the same pair of inventory passes.
// None of these lookups opens a candidate or reads a manifest.
fn indexed_evidence(scan: &Scan, filter: ProposalFilter) -> IndexedEvidence<'_> {
    let mut evidence = IndexedEvidence::default();
    let check_vite = filter
        .kind
        .is_none_or(|kind| kind == CandidateKind::VitePrebundle);
    let check_ruff = filter
        .kind
        .is_none_or(|kind| kind == CandidateKind::RuffCache);
    let check_cargo = filter.kind.is_none_or(|kind| kind == CandidateKind::Cargo);
    let check_pytest = filter
        .kind
        .is_none_or(|kind| kind == CandidateKind::PytestCache);
    if !check_vite && !check_ruff && !check_cargo && !check_pytest {
        return evidence;
    }
    for entry in &scan.files {
        let candidate = if check_vite {
            vite_project(&entry.path).map(|project| (project, &mut evidence.vite))
        } else {
            None
        };
        let candidate = candidate.or_else(|| {
            if check_ruff {
                ruff_project(&entry.path).map(|project| (project, &mut evidence.ruff))
            } else {
                None
            }
        });
        let candidate = candidate.or_else(|| {
            if check_cargo {
                cargo_project(&entry.path).map(|project| (project, &mut evidence.cargo))
            } else {
                None
            }
        });
        let candidate = candidate.or_else(|| {
            if check_pytest {
                pytest_project(&entry.path).map(|project| (project, &mut evidence.pytest))
            } else {
                None
            }
        });
        if let Some((project, projects)) = candidate
            && project.starts_with(&scan.root)
            && !is_protected_cleanup_path(&entry.path, false)
        {
            projects.entry(project).or_insert(0);
        }
    }
    if evidence.vite.is_empty()
        && evidence.ruff.is_empty()
        && evidence.cargo.is_empty()
        && evidence.pytest.is_empty()
    {
        return evidence;
    }
    for entry in &scan.files {
        let Some(parent) = entry.path.parent() else {
            continue;
        };
        let name = entry.path.file_name();
        if !evidence.cargo.is_empty()
            && name == Some(OsStr::new("Cargo.toml"))
            && let Some(bits) = evidence.cargo.get_mut(parent)
        {
            *bits |= 1;
        }
        if !evidence.vite.is_empty() {
            if name == Some(OsStr::new("package.json")) {
                if let Some(bits) = evidence.vite.get_mut(parent) {
                    *bits |= 1;
                }
                if let Some(project) = vite_cache_project(parent)
                    && let Some(bits) = evidence.vite.get_mut(project)
                {
                    *bits |= 2;
                }
            } else if name == Some(OsStr::new("_metadata.json"))
                && let Some(project) = vite_cache_project(parent)
                && let Some(bits) = evidence.vite.get_mut(project)
            {
                *bits |= 4;
            }
        }
        if !evidence.pytest.is_empty() {
            if matches!(
                name.and_then(OsStr::to_str),
                Some("pytest.ini" | ".pytest.ini" | "pyproject.toml")
            ) && let Some(bits) = evidence.pytest.get_mut(parent)
            {
                *bits |= 1;
            }
            if parent.file_name() == Some(OsStr::new(".pytest_cache"))
                && let Some(project) = parent.parent()
                && let Some(bits) = evidence.pytest.get_mut(project)
            {
                let marker = match name.and_then(OsStr::to_str) {
                    Some("CACHEDIR.TAG") => 2,
                    Some(".gitignore") => 4,
                    Some("README.md") => 8,
                    _ => 0,
                };
                *bits |= marker;
            }
        }
        if !evidence.ruff.is_empty() {
            if matches!(
                name.and_then(OsStr::to_str),
                Some("ruff.toml" | ".ruff.toml" | "pyproject.toml")
            ) && let Some(bits) = evidence.ruff.get_mut(parent)
            {
                *bits |= 1;
            }
            if parent.file_name() == Some(OsStr::new(".ruff_cache"))
                && let Some(project) = parent.parent()
                && let Some(bits) = evidence.ruff.get_mut(project)
            {
                if name == Some(OsStr::new("CACHEDIR.TAG")) {
                    *bits |= 2;
                }
                if name == Some(OsStr::new(".gitignore")) {
                    *bits |= 4;
                }
            }
        }
    }
    evidence
}

fn cargo_project(path: &Path) -> Option<&Path> {
    if path.extension()? != OsStr::new("d") || path.file_stem()?.is_empty() {
        return None;
    }
    let mut profile = path.parent()?;
    if profile.file_name()? == OsStr::new("deps") {
        profile = profile.parent()?;
    }
    if !matches!(profile.file_name()?.to_str()?, "debug" | "release") {
        return None;
    }
    let target = profile.parent()?;
    if target.file_name()? == OsStr::new("target") {
        target.parent()
    } else {
        None
    }
}

// In particular, Playwright installs actual browser binaries under .cache.
// Profiles and managed browsers stay outside the default review even when a
// child resembles a build artifact. This affects suggestions, not scanning.
pub(crate) fn is_browser_scope(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    // Browser identifiers are bounded ASCII tokens. A stack-normalized
    // exact match avoids comparing every browser against every component.
    let raw = name.as_bytes();
    let mut normalized = [0u8; 33];
    if raw.len() > normalized.len() || !raw.is_ascii() {
        return false;
    }
    let name = if raw.iter().any(u8::is_ascii_uppercase) {
        normalized[..raw.len()].copy_from_slice(raw);
        normalized[..raw.len()].make_ascii_lowercase();
        &normalized[..raw.len()]
    } else {
        raw
    };
    matches!(
        name,
        b"ms-playwright"
            | b"mozilla"
            | b"firefox"
            | b"google-chrome"
            | b"chrome"
            | b"chrome beta"
            | b"chrome canary"
            | b"chrome for testing"
            | b"com.google.chrome"
            | b"com.google.chrome.beta"
            | b"com.google.chrome.canary"
            | b"chromium"
            | b"org.chromium.chromium"
            | b"bravesoftware"
            | b"brave browser"
            | b"com.brave.browser"
            | b"microsoft-edge"
            | b"microsoft edge"
            | b"com.microsoft.edgemac"
            | b"vivaldi"
            | b"com.vivaldi.vivaldi"
            | b"opera browser"
            | b"com.operasoftware.opera"
            | b"safari"
            | b"com.apple.safari"
            | b"com.apple.safaritechnologypreview"
            | b"tor browser"
            | b"librewolf"
            | b"waterfox"
            | b"floorp"
            | b"zen"
            | b".zen"
            | b"app.zen-browser.zen"
    )
}

// A cleanup hint is weaker than evidence about the role of the enclosing
// directory. Refuse known protected namespaces before any candidate probe.
fn is_protected_review_scope(name: &OsStr) -> bool {
    is_recovery_directory(name)
        || name.to_str().is_some_and(|name| {
            [
                ".git",
                ".hg",
                ".svn",
                ".ssh",
                ".gnupg",
                ".trash",
                ".trashes",
                "$recycle.bin",
                "recycler",
            ]
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known))
                || name
                    .split_at_checked(".trash-".len())
                    .is_some_and(|(prefix, uid)| {
                        prefix.eq_ignore_ascii_case(".trash-")
                            && !uid.is_empty()
                            && uid.bytes().all(|byte| byte.is_ascii_digit())
                    })
        })
}

// Home Trash convention is $XDG_DATA_HOME/Trash (normally .local/share/Trash).
// Recognize the default root, and the standardized files/info subdirectories
// when the data root has moved. Do not blanket-exclude arbitrary folders
// called Trash that do not match one of those layouts.
fn is_home_trash_path(path: &Path) -> bool {
    #[derive(Clone, Copy)]
    enum Previous {
        Local,
        LocalShare,
        Trash,
        Other,
    }
    let mut previous = Previous::Other;
    for part in path.components() {
        let std::path::Component::Normal(part) = part else {
            previous = Previous::Other;
            continue;
        };
        let Some(name) = part.to_str() else {
            previous = Previous::Other;
            continue;
        };
        if name.eq_ignore_ascii_case("Trash") {
            if matches!(previous, Previous::LocalShare) {
                return true;
            }
            previous = Previous::Trash;
        } else if matches!(previous, Previous::Trash)
            && (name.eq_ignore_ascii_case("files") || name.eq_ignore_ascii_case("info"))
        {
            return true;
        } else if name.eq_ignore_ascii_case(".local") {
            previous = Previous::Local;
        } else if matches!(previous, Previous::Local) && name.eq_ignore_ascii_case("share") {
            previous = Previous::LocalShare;
        } else {
            previous = Previous::Other;
        }
    }
    false
}

// Presentation-only subdivision of the exact existing default cleanup guard.
// This is lexical protection evidence, not verification of a browser profile,
// repository ownership, or the contents of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProtectedLocation {
    BrowserNamed,
    VersionControlNamed,
    Other,
}

pub(crate) fn protected_location(path: &Path) -> Option<ProtectedLocation> {
    if is_home_trash_path(path) {
        return Some(ProtectedLocation::Other);
    }
    path.components().find_map(|part| {
        let name = part.as_os_str();
        if is_protected_review_scope(name) {
            if name.to_str().is_some_and(|name| {
                [".git", ".hg", ".svn"]
                    .iter()
                    .any(|known| name.eq_ignore_ascii_case(known))
            }) {
                Some(ProtectedLocation::VersionControlNamed)
            } else {
                Some(ProtectedLocation::Other)
            }
        } else if is_browser_scope(name) {
            Some(ProtectedLocation::BrowserNamed)
        } else {
            None
        }
    })
}

/// Recognize protected namespaces on the path itself, without probing any files.
pub(crate) fn is_protected_cleanup_path(path: &Path, inspect_firefox: bool) -> bool {
    is_home_trash_path(path)
        || path.components().any(|component| {
            let name = component.as_os_str();
            is_protected_review_scope(name) || (!inspect_firefox && is_browser_scope(name))
        })
}

fn propose_indexed(scan: &Scan, filter: ProposalFilter) -> CleanupPlan {
    let mut plan = CleanupPlan {
        root: scan.root.clone(),
        candidates: Vec::new(),
        candidate_logical_bytes: 0,
        executable: false,
        scan_complete: !scan.truncated && !scan.cancelled && scan.error_count == 0,
        excluded_directories: scan.excluded_directories,
    };
    // Firefox inspection is still available to an explicit CLI caller; it is
    // not part of the default plan (including the desktop view).
    let inspect_firefox = filter.kind == Some(CandidateKind::FirefoxHttp);
    if is_protected_cleanup_path(&scan.root, inspect_firefox) {
        return plan;
    }
    let evidence = indexed_evidence(scan, filter);
    for entry in &scan.files {
        if filter
            .file_category
            .is_some_and(|category| entry.category != category)
        {
            continue;
        }
        let Ok(relative) = entry.path.strip_prefix(&scan.root) else {
            continue;
        };
        let Some(parent) = relative.parent() else {
            continue;
        };
        if entry.path.parent().is_some_and(is_home_trash_path)
            || parent.components().any(|component| {
                let name = component.as_os_str();
                is_protected_review_scope(name) || (!inspect_firefox && is_browser_scope(name))
            })
        {
            continue;
        }
        let (kind, reason) = if inspect_firefox && firefox_http_entry(&entry.path) {
            (
                CandidateKind::FirefoxHttp,
                "Possible Firefox HTTP entry; browser activity has not been checked",
            )
        } else if python_bytecode(&entry.path) {
            (
                CandidateKind::PythonBytecode,
                "Possible CPython bytecode; source and active use have not been checked",
            )
        } else if npm_content_entry(&entry.path) {
            (
                CandidateKind::NpmContent,
                "Possible npm content entry; package-manager activity has not been checked",
            )
        } else if let Some(project) = vite_project(&entry.path) {
            if evidence.vite.get(project) != Some(&7) {
                continue;
            }
            (
                CandidateKind::VitePrebundle,
                "Possible Vite dependency prebundle; project and optimizer markers were indexed, not read. Stop the dev server before reviewing.",
            )
        } else if let Some(project) = ruff_project(&entry.path) {
            if evidence.ruff.get(project) != Some(&7) {
                continue;
            }
            (
                CandidateKind::RuffCache,
                "Possible Ruff lint/format cache; project and cache marker names were indexed, not read. Stop Ruff before reviewing.",
            )
        } else if let Some(project) = pytest_project(&entry.path) {
            if evidence.pytest.get(project) != Some(&15) {
                continue;
            }
            (
                CandidateKind::PytestCache,
                "Possible pytest test-state cache; project and cache marker names were indexed, not read. Active tests have not been checked.",
            )
        } else if let Some(project) = cargo_project(&entry.path) {
            if evidence.cargo.get(project) != Some(&1) {
                continue;
            }
            (
                CandidateKind::Cargo,
                "Possible Cargo dependency record; project Cargo.toml was indexed, not read. Active builds have not been checked.",
            )
        } else {
            continue;
        };
        if filter.kind.is_some_and(|selected| selected != kind) {
            continue;
        }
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
    fn pytest_review_requires_indexed_markers_and_excludes_nested_and_protected_scopes() {
        let root = tempfile::tempdir().unwrap();
        let fixture = b"opaque synthetic marker or value";
        let put = |relative: &str| {
            let path = root.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, fixture).unwrap();
        };
        for project in [
            "valid",
            "missing-project",
            "missing-tag",
            "missing-ignore",
            "missing-readme",
            ".git/protected",
            ".config/google-chrome/protected",
            ".local/share/Trash/files/protected",
            "node_modules/copied",
            ".venv/lib/site-packages/copied",
            "dist-packages/copied",
            "dist/copied",
            "target/copied",
        ] {
            put(&format!("{project}/.pytest_cache/v/cache/nodeids"));
            if project != "missing-project" {
                put(&format!("{project}/pytest.ini"));
            }
            for (name, omission) in [
                ("CACHEDIR.TAG", "missing-tag"),
                (".gitignore", "missing-ignore"),
                ("README.md", "missing-readme"),
            ] {
                if project != omission {
                    put(&format!("{project}/.pytest_cache/{name}"));
                }
            }
        }
        let valid = [
            "valid/.pytest_cache/v/cache/lastfailed",
            "valid/.pytest_cache/v/cache/nodeids",
        ];
        put(valid[0]);
        for near_miss in [
            "valid/.pytest_cache/v/cache/stepwise",
            "valid/.pytest_cache/v/cache/nodeids.json",
            "valid/.pytest_cache/v/cache/nested/nodeids",
            "valid/.pytest_cache/v/third-party/nodeids",
            "valid/.pytest_cache/d/cache/nodeids",
            "valid/pytest_cache/v/cache/nodeids",
            "valid/.pytest_cache-old/v/cache/nodeids",
        ] {
            put(near_miss);
        }
        let take_scan =
            |path: &Path| scan(path, &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let filter = ProposalFilter {
            kind: Some(CandidateKind::PytestCache),
            file_category: None,
        };
        let snapshot = take_scan(root.path());
        let assert_exact = |result: &CleanupPlan| {
            let mut names: Vec<_> = result
                .candidates
                .iter()
                .map(|entry| entry.path.strip_prefix(&snapshot.root).unwrap())
                .collect();
            names.sort_unstable();
            assert_eq!(names, valid.map(Path::new));
            assert_eq!(result.candidate_logical_bytes, 2 * fixture.len() as u64);
            assert!(
                !result.executable
                    && result
                        .candidates
                        .iter()
                        .all(|entry| entry.kind == CandidateKind::PytestCache
                            && !entry.selected
                            && entry.risk == "unverified")
            );
        };
        assert_exact(&propose_filtered(&snapshot, filter));
        assert_exact(&propose(&snapshot));
        let partial = take_scan(&root.path().join("valid/.pytest_cache"));
        assert!(propose_filtered(&partial, filter).candidates.is_empty());
        // Actual files are unchanged; removing a synthetic marker after the
        // scan does not change its inventory result or trigger new I/O.
        for relative in valid {
            assert_eq!(fs::read(root.path().join(relative)).unwrap(), fixture);
        }
        let marker = root.path().join("valid/.pytest_cache/CACHEDIR.TAG");
        fs::remove_file(&marker).unwrap();
        assert_exact(&propose_filtered(&snapshot, filter));
        assert!(
            propose_filtered(&take_scan(root.path()), filter)
                .candidates
                .is_empty()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(
                root.path()
                    .join("missing-ignore/.pytest_cache/CACHEDIR.TAG"),
                &marker,
            )
            .unwrap();
            assert!(
                propose_filtered(&take_scan(root.path()), filter)
                    .candidates
                    .is_empty()
            );
            fs::remove_file(&marker).unwrap();
            put("valid/.pytest_cache/CACHEDIR.TAG");
            let candidate = root.path().join(valid[0]);
            fs::remove_file(&candidate).unwrap();
            symlink(root.path().join(valid[1]), candidate).unwrap();
            let fresh = propose_filtered(&take_scan(root.path()), filter);
            assert_eq!(fresh.candidates.len(), 1);
            assert_eq!(fresh.candidates[0].path, snapshot.root.join(valid[1]));
        }
    }

    #[test]
    fn ruff_review_is_marker_backed_and_never_reads_file_contents() {
        let root = tempfile::tempdir().unwrap();
        let put = |path: &str| {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"unparsed synthetic bytes").unwrap();
        };
        for project in [
            "valid",
            "missing-tag",
            "missing-project",
            "missing-ignore",
            ".git/protected",
            ".config/google-chrome/protected",
        ] {
            put(&format!(
                "{project}/.ruff_cache/0.12.3/18446744073709551615"
            ));
            if project != "missing-project" {
                put(&format!("{project}/ruff.toml"));
            }
            if project != "missing-tag" {
                put(&format!("{project}/.ruff_cache/CACHEDIR.TAG"));
            }
            if project != "missing-ignore" {
                put(&format!("{project}/.ruff_cache/.gitignore"));
            }
        }
        for invalid in [
            "0.12.3/18446744073709551616",
            "0.12.3/0001",
            "0.12.3/1.json",
            "0.12.3/nested/1",
            "0.12.3-beta/42",
            "0.12/42",
            "0.12.03/4",
        ] {
            put(&format!("valid/.ruff_cache/{invalid}"));
        }
        put("valid/.ruff_cache/0.12.3/0");
        let filter = ProposalFilter {
            kind: Some(CandidateKind::RuffCache),
            file_category: None,
        };
        let take_scan =
            |path: &Path| scan(path, &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let snapshot = take_scan(root.path());
        let result = propose_filtered(&snapshot, filter);
        let mut paths: Vec<_> = result
            .candidates
            .iter()
            .map(|entry| entry.path.strip_prefix(&snapshot.root).unwrap())
            .collect();
        paths.sort_unstable();
        assert_eq!(
            paths,
            [
                Path::new("valid/.ruff_cache/0.12.3/0"),
                Path::new("valid/.ruff_cache/0.12.3/18446744073709551615")
            ]
        );
        assert!(
            !result.executable
                && result
                    .candidates
                    .iter()
                    .all(|entry| !entry.selected && entry.risk == "unverified")
        );
        assert!(
            propose_filtered(&take_scan(&root.path().join("valid/.ruff_cache")), filter)
                .candidates
                .is_empty()
        );
        #[cfg(unix)]
        {
            let marker = root.path().join("valid/.ruff_cache/CACHEDIR.TAG");
            fs::remove_file(&marker).unwrap();
            std::os::unix::fs::symlink(
                root.path().join("missing-ignore/.ruff_cache/CACHEDIR.TAG"),
                marker,
            )
            .unwrap();
            assert!(
                propose_filtered(&take_scan(root.path()), filter)
                    .candidates
                    .is_empty()
            );
        }
    }

    #[test]
    fn vite_review_requires_all_indexed_markers_without_any_new_probe() {
        let root = tempfile::tempdir().unwrap();
        let put = |relative: &str| {
            let path = root.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"metadata fixture, not parsed").unwrap();
        };
        for project in [
            "work/app",
            "work/missing",
            "work/no-package",
            "work/.git/app",
        ] {
            put(&format!("{project}/node_modules/.vite/deps/chunk-A.js"));
            put(&format!("{project}/node_modules/.vite/deps/chunk-A.js.map"));
            put(&format!("{project}/node_modules/.vite/deps/keep.txt"));
            if project != "work/no-package" {
                put(&format!("{project}/package.json"));
            }
            put(&format!("{project}/node_modules/.vite/deps/package.json"));
            if project != "work/missing" {
                put(&format!("{project}/node_modules/.vite/deps/_metadata.json"));
            }
        }
        put("work/app/node_modules/.vite/other/chunk-B.js");
        put("work/app/node_modules/.vite/deps/subdir/chunk-B.js");
        let snapshot = scan(
            root.path(),
            &ScanOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let filter = ProposalFilter {
            kind: Some(CandidateKind::VitePrebundle),
            file_category: None,
        };
        let plan = propose_filtered(&snapshot, filter);
        let mut paths: Vec<_> = plan
            .candidates
            .iter()
            .map(|candidate| candidate.path.strip_prefix(&snapshot.root).unwrap())
            .collect();
        paths.sort_unstable();
        assert_eq!(
            paths,
            [
                Path::new("work/app/node_modules/.vite/deps/chunk-A.js"),
                Path::new("work/app/node_modules/.vite/deps/chunk-A.js.map")
            ]
        );
        assert!(
            plan.candidates
                .iter()
                .all(|candidate| !candidate.selected && candidate.risk == "unverified")
        );
        assert!(!plan.executable);
        let nested = scan(
            &root.path().join("work/app/node_modules"),
            &ScanOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(propose_filtered(&nested, filter).candidates.is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let marker = root
                .path()
                .join("work/app/node_modules/.vite/deps/_metadata.json");
            fs::remove_file(&marker).unwrap();
            symlink(
                root.path()
                    .join("work/.git/app/node_modules/.vite/deps/_metadata.json"),
                marker,
            )
            .unwrap();
            let snapshot = scan(
                root.path(),
                &ScanOptions::default(),
                &AtomicBool::new(false),
            )
            .unwrap();
            assert!(propose_filtered(&snapshot, filter).candidates.is_empty());
        }
    }

    #[test]
    fn exact_browser_scope_preserves_all_old_tokens_and_case() {
        let known = [
            "ms-playwright",
            "mozilla",
            "firefox",
            "google-chrome",
            "chrome",
            "chrome beta",
            "chrome canary",
            "chrome for testing",
            "com.google.chrome",
            "com.google.chrome.beta",
            "com.google.chrome.canary",
            "chromium",
            "org.chromium.chromium",
            "bravesoftware",
            "brave browser",
            "com.brave.browser",
            "microsoft-edge",
            "microsoft edge",
            "com.microsoft.edgemac",
            "vivaldi",
            "com.vivaldi.vivaldi",
            "opera browser",
            "com.operasoftware.opera",
            "safari",
            "com.apple.safari",
            "com.apple.safaritechnologypreview",
            "tor browser",
            "librewolf",
            "waterfox",
            "floorp",
            "zen",
            ".zen",
            "app.zen-browser.zen",
        ];
        for name in known {
            let mixed: String = name
                .bytes()
                .enumerate()
                .map(|(i, b)| {
                    if i % 2 == 0 {
                        b.to_ascii_uppercase() as char
                    } else {
                        b as char
                    }
                })
                .collect();
            for variant in [name.to_owned(), name.to_ascii_uppercase(), mixed] {
                assert!(is_browser_scope(OsStr::new(&variant)), "{variant}");
            }
            assert!(!is_browser_scope(OsStr::new(&format!("x{name}"))));
            assert!(!is_browser_scope(OsStr::new(&format!("{name}x"))));
        }
        for unknown in [
            "",
            "FIREFOΧ",
            "Firefox/",
            "firefox ",
            "mozillaish",
            "abcdefghijklmnopqrstuvwxyzabcdefghi",
        ] {
            assert!(!is_browser_scope(OsStr::new(unknown)));
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            assert!(!is_browser_scope(OsStr::from_bytes(b"firefox\xff")));
        }
    }

    #[test]
    fn linear_trash_layout_agrees_with_ancestor_oracle() {
        fn previous(path: &Path) -> bool {
            fn has_name(path: &Path, name: &str) -> bool {
                path.file_name()
                    .and_then(OsStr::to_str)
                    .is_some_and(|part| part.eq_ignore_ascii_case(name))
            }

            path.ancestors().any(|dir| {
                let Some(parent) = dir.parent() else {
                    return false;
                };
                (has_name(dir, "Trash")
                    && has_name(parent, "share")
                    && parent
                        .parent()
                        .is_some_and(|parent| has_name(parent, ".local")))
                    || ((has_name(dir, "files") || has_name(dir, "info"))
                        && has_name(parent, "Trash"))
            })
        }
        let tokens = [
            ".local", "SHARE", "Trash", "FiLeS", "info", "normal", ".", "..", "",
        ];
        for a in tokens {
            for b in tokens {
                for c in tokens {
                    for d in tokens {
                        for name in [format!("{a}/{b}/{c}/{d}"), format!("/{a}//{b}/{c}/{d}/")] {
                            let path = Path::new(&name);
                            assert_eq!(is_home_trash_path(path), previous(path), "{name}");
                        }
                    }
                }
            }
        }
        #[cfg(windows)]
        for name in [
            r"C:\.local\share\Trash",
            r"\\?\C:\.local\.\share\Trash",
            r"\\server\share\Trash\files",
        ] {
            let path = Path::new(name);
            assert_eq!(is_home_trash_path(path), previous(path), "{name}");
        }
    }

    #[test]
    fn home_trash_matches_layout_but_not_an_unrelated_folder_name() {
        for protected in [
            "home/.local/share/Trash",
            "home/.local/share/Trash/files/item",
            "relocated/Trash/files/item",
            "relocated/Trash/info",
        ] {
            assert!(is_home_trash_path(Path::new(protected)), "{protected}");
        }
        for ordinary in [
            "project/Trash/src",
            "project/Trash",
            "project/Trashcan/files",
        ] {
            assert!(!is_home_trash_path(Path::new(ordinary)), "{ordinary}");
        }
    }

    #[test]
    fn protected_review_rejects_generated_lookalikes_with_indexed_markers() {
        let dir = tempfile::tempdir().unwrap();
        let protected = [
            "AppData/Local/Google/Chrome/User Data",
            "Library/Caches/COM.APPLE.SAFARI",
            "Library/Application Support/Zen",
            "xdg-cache/vivaldi/Default",
            "project/.git/objects",
            "private/.SSH",
            "mount/.Trash-1000/files",
            "home/.local/share/Trash/files",
            "relocated-data/Trash/info",
            "volume/$RECYCLE.BIN/SID",
        ];
        let leaves = [
            "__pycache__/private.cpython-312.pyc",
            "Cargo.toml",
            "target/debug/private.d",
        ];
        for scope in protected
            .into_iter()
            .chain(["work/chrome-extension-project"])
        {
            for leaf in leaves {
                let file = dir.path().join(scope).join(leaf);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(&file, b"untouched").unwrap();
            }
        }
        let scan_path =
            |p: &Path| scan(p, &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let plan = propose(&scan_path(dir.path()));
        assert_eq!(plan.candidates.len(), 2);
        assert_eq!(plan.candidate_logical_bytes, 18);
        assert!(!plan.executable);
        assert!(plan.candidates.iter().all(|c| !c.selected));
        assert!(plan.candidates.iter().all(|candidate| {
            candidate.path.starts_with(
                dir.path()
                    .canonicalize()
                    .unwrap()
                    .join("work/chrome-extension-project"),
            )
        }));
        for scope in protected {
            let scan = scan_path(&dir.path().join(scope));
            assert_eq!(scan.files.len(), 3);
            let plan = propose(&scan);
            assert!(plan.candidates.is_empty(), "{scope}");
            for file in scan.files {
                assert_eq!(fs::read(file.path).unwrap(), b"untouched");
            }
        }
    }

    #[test]
    fn cargo_requires_an_indexed_in_scope_manifest_and_never_reopens_it() {
        let dir = tempfile::tempdir().unwrap();
        for path in [
            "project/Cargo.toml",
            "project/target/debug/crate.d",
            "project/target/debug/deps/hash.d",
            "project/target/release/crate.d",
            "project/target/debug/.pira-quarantine/receipt-id/payload",
            "project/target/debug/db.sqlite",
            "project/target/debug/runtime",
            "project/target/other.d",
            "other/target/debug/manifestless.d",
            "arbitrary/.cache/item",
        ] {
            let file = dir.path().join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"one").unwrap();
        }
        let inventory = scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        // After the inventory, remove the observed marker and create the
        // missing one. The preview must refer only to the original snapshot.
        fs::remove_file(dir.path().join("project/Cargo.toml")).unwrap();
        fs::write(dir.path().join("other/Cargo.toml"), b"new marker").unwrap();
        let plan = propose(&inventory);
        assert_eq!(plan.candidates.len(), 3);
        assert_eq!(plan.candidate_logical_bytes, 9);
        assert!(!plan.executable);
        assert!(plan.candidates.iter().all(|c| !c.selected
            && c.kind == CandidateKind::Cargo
            && c.path.starts_with(inventory.root.join("project"))));
        let refreshed = scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let refreshed_plan = propose(&refreshed);
        assert_eq!(refreshed_plan.candidates.len(), 1);
        assert!(
            refreshed_plan.candidates[0]
                .path
                .ends_with("other/target/debug/manifestless.d")
        );
    }

    #[test]
    fn default_review_excludes_generic_cache_browsers_and_lookalikes_even_when_selected_as_root() {
        let dir = tempfile::tempdir().unwrap();
        let hash = "0123456789ABCDEF0123456789ABCDEF01234567";
        for leaf in [
            ".cache/ms-playwright/chromium/chrome".to_owned(),
            ".cache/ms-playwright/chromium/__pycache__/shim.cpython-312.pyc".to_owned(),
            ".cache/copilot/node".to_owned(),
            ".cache/cliphist/db".to_owned(),
            ".cache/project/unverified.tmp".to_owned(),
            ".cache/project/__pycache__/important.pyc".to_owned(),
            ".npm/_cacache/content-v2/sha512/aa/bb/database.sqlite".to_owned(),
            format!(".cache/mozilla/firefox/test.default/cache2/entries/{hash}"),
        ] {
            let file = dir.path().join(leaf);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, b"preserve").unwrap();
            let local = scan(
                file.parent().unwrap(),
                &ScanOptions::default(),
                &AtomicBool::new(false),
            )
            .unwrap();
            assert!(propose(&local).candidates.is_empty());
            assert_eq!(fs::read(file).unwrap(), b"preserve");
        }
        let full = scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        assert_eq!(full.files.len(), 8);
        assert!(propose(&full).candidates.is_empty());
        assert!(
            propose_filtered(
                &full,
                ProposalFilter {
                    kind: Some(CandidateKind::CacheDirectory),
                    ..ProposalFilter::default()
                }
            )
            .candidates
            .is_empty()
        );
        let firefox = propose_filtered(
            &full,
            ProposalFilter {
                kind: Some(CandidateKind::FirefoxHttp),
                ..ProposalFilter::default()
            },
        );
        assert_eq!(firefox.candidates.len(), 1);
        assert!(firefox.candidates[0].path.ends_with(hash));
        assert!(!firefox.executable);
    }

    #[test]
    fn recovery_roots_and_nested_journals_never_propose_cache_entries() {
        use crate::transfer::MOVE_RECEIPT_DIR;

        let temp = tempfile::tempdir().unwrap();
        let control = temp
            .path()
            .join("public/__pycache__/public.cpython-312.pyc");
        fs::create_dir_all(control.parent().unwrap()).unwrap();
        fs::write(&control, b"fixture cache").unwrap();

        let namespaces = [
            MOVE_RECEIPT_DIR,
            QUARANTINE_DIR,
            RECOVERY_DIR,
            ".PIRA-TRANSFER-MOVE",
        ];
        for (index, namespace) in namespaces.into_iter().enumerate() {
            let journal = temp.path().join(index.to_string()).join(namespace);
            let nested = journal.join("inner");
            let evidence = nested.join("__pycache__/evidence.cpython-312.pyc");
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
                .ends_with("public/__pycache__/public.cpython-312.pyc")
        );
    }

    #[test]
    fn selecting_cache_roots_directly_keeps_read_only_suggestions() {
        let temp = tempfile::tempdir().unwrap();
        let cases = [
            (
                "project/__pycache__",
                "demo.cpython-312.pyc",
                CandidateKind::PythonBytecode,
            ),
            (
                ".npm/_cacache/content-v2",
                "sha1/aa/bb/0123456789abcdef0123456789abcdef0123",
                CandidateKind::NpmContent,
            ),
        ];
        for (scope, leaf, kind) in cases {
            let scope = temp.path().join(scope);
            let path = scope.join(leaf);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"untouched").unwrap();
            let inventory = scan(&scope, &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
            let plan = propose_filtered(
                &inventory,
                ProposalFilter {
                    kind: Some(kind),
                    file_category: None,
                },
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
        fs::create_dir_all(target.join("debug")).unwrap();
        fs::write(project.join("Cargo.toml"), b"[package]").unwrap();
        fs::write(target.join("debug/build-output.d"), b"untouched").unwrap();
        let inventory = scan(&target, &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let plan = propose(&inventory);
        assert!(plan.candidates.is_empty());
    }
}
