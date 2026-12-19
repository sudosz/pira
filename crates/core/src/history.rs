//! Explicit local space history. Saves aggregate samples, not file paths or contents.
use crate::scan::{self, ScanOptions};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{SystemTime, UNIX_EPOCH},
};

const SCHEMA: u8 = 1;
const MAX_RECORDS: usize = 10_000;
const MAX_BYTES: u64 = 4096;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    schema: u8,
    pub sampled_unix_ns: u64,
    pub logical_bytes: u64,
    pub allocated_bytes: Option<u64>,
    pub files: u64,
    pub directories: u64,
    pub skipped_links: u64,
    pub error_count: u64,
    pub truncated: bool,
    pub cancelled: bool,
    excluded_store: Option<String>,
}

// Keep the local identity hint out of Sample and Point, including CLI JSON.
#[derive(Serialize, Deserialize)]
struct StoredSample<S, I> {
    #[serde(flatten)]
    sample: S,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope_identity: Option<I>,
}

struct GrowthBaseline {
    logical_bytes: i128,
    excluded_store: Option<String>,
    scope_identity: Option<String>,
}

impl Sample {
    fn comparable(&self) -> bool {
        !self.truncated && !self.cancelled && self.error_count == 0
    }
}

#[derive(Debug, Serialize)]
pub struct Point {
    #[serde(flatten)]
    pub sample: Sample,
    /// Compared only to the immediately previous complete sample on the same root.
    pub logical_change_bytes: Option<i128>,
}

fn check_store(store: &Path) -> io::Result<()> {
    let info = fs::symlink_metadata(store)?;
    if !info.is_dir() || info.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "use an existing private directory for history",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if info.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "history directory must not grant group or other access",
            ));
        }
    }
    Ok(())
}

fn root_prefix(root: &Path) -> String {
    // Platform-encoded path bytes preserve non-UTF-8 names and avoid writing
    // the clear-text path into each record. This is not encryption.
    format!("{}-", blake3::hash(root.as_os_str().as_encoded_bytes()))
}

#[cfg(unix)]
fn scope_identity(root: &Path, metadata: &fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;

    let mut stamp = blake3::Hasher::new_derive_key("Pira private space history scope identity v1");
    stamp.update(&metadata.dev().to_le_bytes());
    stamp.update(&metadata.ino().to_le_bytes());
    if let Some(created) = metadata
        .created()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
    {
        stamp.update(&[1]);
        stamp.update(&created.as_secs().to_le_bytes());
        stamp.update(&created.subsec_nanos().to_le_bytes());
    } else {
        stamp.update(&[0]);
    }
    // Bind the hint to the private scope instead of persisting raw device or
    // inode numbers. It is not proof of durable identity across inode reuse.
    stamp.update(root.as_os_str().as_encoded_bytes());
    stamp.finalize().to_hex().to_string()
}

fn directory_identity(root: &Path) -> io::Result<Option<String>> {
    #[cfg(unix)]
    {
        Ok(Some(scope_identity(root, &fs::metadata(root)?)))
    }
    #[cfg(not(unix))]
    {
        let _ = root;
        Ok(None)
    }
}

fn comparable_scope(old: Option<&str>, new: Option<&str>) -> bool {
    // Older Unix records are still readable, but their totals do not prove
    // continuity. Preserve path-based behavior on platforms without a stamp.
    (!cfg!(unix) || new.is_some()) && old == new
}

fn point_path(store: &Path, root: &Path, sample: &Sample) -> PathBuf {
    store.join(format!(
        "{}{:020}.json",
        root_prefix(root),
        sample.sampled_unix_ns
    ))
}

pub fn record(store: &Path, root: &Path, cancel: &AtomicBool) -> io::Result<Sample> {
    check_store(store)?;
    let root_path = fs::canonicalize(root)?;
    let store_path = fs::canonicalize(store)?;
    if root_path == store_path {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the history directory cannot be the scan root",
        ));
    }
    let excluded = store_path.strip_prefix(&root_path).ok();
    let options = ScanOptions {
        exclude_directories: excluded.map_or_else(Vec::new, |path| vec![path.to_owned()]),
        ..ScanOptions::default()
    };
    let before = directory_identity(&root_path)?;
    let scan = scan::scan(root, &options, cancel)?;
    let after = directory_identity(&scan.root)?;
    if scan.root != root_path || before != after {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "history scope changed while scanning; no sample saved",
        ));
    }
    let sample = sample_from_scan(
        &scan,
        sampled_time()?,
        excluded.map(|path| {
            blake3::hash(path.as_os_str().as_encoded_bytes())
                .to_hex()
                .to_string()
        }),
    );
    save_sample(store, &scan.root, &sample, after.as_deref())?;
    Ok(sample)
}

fn sampled_time() -> io::Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_nanos()).ok())
        .ok_or_else(|| io::Error::other("system clock is outside the supported range"))
}

fn sample_from_scan(
    scan: &scan::Scan,
    sampled_unix_ns: u64,
    excluded_store: Option<String>,
) -> Sample {
    Sample {
        schema: SCHEMA,
        sampled_unix_ns,
        logical_bytes: scan.logical_bytes,
        allocated_bytes: scan.allocated_bytes,
        files: scan.files.len() as u64,
        directories: scan.directories,
        skipped_links: scan.skipped_links,
        error_count: scan.error_count,
        truncated: scan.truncated,
        cancelled: scan.cancelled,
        excluded_store,
    }
}

fn save_sample(
    store: &Path,
    root: &Path,
    sample: &Sample,
    scope_identity: Option<&str>,
) -> io::Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(store)?;
    serde_json::to_writer(
        &mut temp,
        &StoredSample {
            sample,
            scope_identity,
        },
    )?;
    temp.write_all(b"\n")?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(point_path(store, root, sample))?;
    #[cfg(target_os = "linux")]
    File::open(store)?.sync_all()?;
    Ok(())
}

#[cfg(target_os = "linux")]
mod completed;
#[cfg(target_os = "linux")]
pub use completed::{
    CompleteCapture, RecordReview, scan_for_history, scan_for_history_with_progress,
};

pub fn list(store: &Path, root: &Path) -> io::Result<Vec<Point>> {
    check_store(store)?;
    let root = fs::canonicalize(root)?;
    let prefix = root_prefix(&root);
    let mut samples = Vec::new();
    for entry in fs::read_dir(store)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(nanos) = name
            .to_str()
            .and_then(|s| s.strip_prefix(&prefix))
            .and_then(|s| s.strip_suffix(".json"))
            .filter(|s| s.len() == 20)
            .and_then(|s| s.parse::<u64>().ok())
        else {
            continue;
        };
        if samples.len() >= MAX_RECORDS {
            return Err(io::Error::other(
                "history exceeds the supported limit; use a smaller private store",
            ));
        }
        if !entry.file_type()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "history sample is not a regular file",
            ));
        }
        let mut bytes = Vec::new();
        File::open(entry.path())?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "history sample is oversized",
            ));
        }
        let stored: StoredSample<Sample, String> = serde_json::from_slice(&bytes)?;
        if stored.sample.schema != SCHEMA || stored.sample.sampled_unix_ns != nanos {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "history schema or timestamp does not match",
            ));
        }
        if stored.scope_identity.as_ref().is_some_and(|stamp| {
            stamp.len() != 64 || !stamp.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "history scope identity is invalid",
            ));
        }
        samples.push(stored);
    }
    samples.sort_unstable_by_key(|s| s.sample.sampled_unix_ns);
    let mut previous: Option<GrowthBaseline> = None;
    Ok(samples
        .into_iter()
        .map(
            |StoredSample {
                 sample,
                 scope_identity,
             }| {
                let current = sample
                    .comparable()
                    .then_some(i128::from(sample.logical_bytes));
                let logical_change_bytes = current.zip(previous.take()).and_then(|(new, old)| {
                    (sample.excluded_store == old.excluded_store
                        && comparable_scope(
                            old.scope_identity.as_deref(),
                            scope_identity.as_deref(),
                        ))
                    .then_some(new - old.logical_bytes)
                });
                previous = current.map(|logical_bytes| GrowthBaseline {
                    logical_bytes,
                    excluded_store: sample.excluded_store.clone(),
                    scope_identity,
                });
                Point {
                    sample,
                    logical_change_bytes,
                }
            },
        )
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_private(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        #[cfg(not(unix))]
        let _ = path;
    }

    #[test]
    fn history_isolated_and_incomplete_breaks_growth_series() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        make_private(store.path());
        let stop = AtomicBool::new(false);
        let cancel = AtomicBool::new(true);
        let file = a.path().join("not-in-the-history.txt");
        fs::write(&file, b"one").unwrap();
        record(store.path(), a.path(), &stop).unwrap();
        fs::write(&file, b"three").unwrap();
        record(store.path(), a.path(), &stop).unwrap();
        record(store.path(), a.path(), &cancel).unwrap();
        record(store.path(), b.path(), &stop).unwrap();
        record(store.path(), a.path(), &stop).unwrap();
        let points = list(store.path(), a.path()).unwrap();
        assert_eq!(points.len(), 4);
        assert_eq!(points[1].logical_change_bytes, Some(2));
        assert!(points[2].sample.cancelled);
        assert_eq!(points[2].logical_change_bytes, None);
        assert_eq!(points[3].logical_change_bytes, None);
        assert_eq!(list(store.path(), b.path()).unwrap().len(), 1);
        for f in fs::read_dir(store.path()).unwrap() {
            let saved = fs::read_to_string(f.unwrap().path()).unwrap();
            assert!(!saved.contains("not-in-the-history"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn replacement_directory_does_not_count_as_growth() {
        let area = tempfile::tempdir().unwrap();
        let scope = area.path().join("workspace");
        let old = area.path().join("archived-workspace");
        let store = tempfile::tempdir().unwrap();
        make_private(store.path());
        fs::create_dir(&scope).unwrap();
        fs::write(scope.join("sample"), b"one").unwrap();

        let stop = AtomicBool::new(false);
        record(store.path(), &scope, &stop).unwrap();
        fs::rename(&scope, &old).unwrap();
        fs::create_dir(&scope).unwrap();
        fs::write(scope.join("other-sample"), b"replacement").unwrap();
        record(store.path(), &scope, &stop).unwrap();
        fs::write(scope.join("new-file"), b"next").unwrap();
        record(store.path(), &scope, &stop).unwrap();

        let points = list(store.path(), &scope).unwrap();
        assert_eq!(points.len(), 3);
        assert_eq!(points[0].sample.logical_bytes, 3);
        assert_eq!(points[1].sample.logical_bytes, 11);
        assert_eq!(points[1].logical_change_bytes, None);
        assert_eq!(points[2].logical_change_bytes, Some(4));
        assert_eq!(fs::read(old.join("sample")).unwrap(), b"one");
    }

    #[cfg(unix)]
    #[test]
    fn legacy_total_remains_visible_without_claiming_growth_or_exporting_a_scope_stamp() {
        let scope = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        make_private(store.path());
        let stop = AtomicBool::new(false);
        let source = scope.path().join("synthetic");
        fs::write(&source, b"old").unwrap();
        let old = record(store.path(), scope.path(), &stop).unwrap();
        let normalized_scope = scope.path().canonicalize().unwrap();
        let old_path = point_path(store.path(), &normalized_scope, &old);
        // Write the earlier flat schema (no scope identity).
        fs::write(old_path, serde_json::to_vec(&old).unwrap()).unwrap();
        fs::write(&source, b"newer").unwrap();
        let new = record(store.path(), scope.path(), &stop).unwrap();
        let private =
            fs::read_to_string(point_path(store.path(), &normalized_scope, &new)).unwrap();
        let private: serde_json::Value = serde_json::from_str(&private).unwrap();
        assert_eq!(private["scope_identity"].as_str().unwrap().len(), 64);
        assert!(!private.as_object().unwrap().contains_key("dev"));
        assert!(!private.as_object().unwrap().contains_key("ino"));
        assert!(
            !private
                .to_string()
                .contains(normalized_scope.to_str().unwrap())
        );
        let points = list(store.path(), scope.path()).unwrap();
        assert_eq!(points[0].sample.logical_bytes, 3);
        assert_eq!(points[1].sample.logical_bytes, 5);
        assert_eq!(points[1].logical_change_bytes, None);
        assert!(
            !serde_json::to_string(&points)
                .unwrap()
                .contains("scope_identity")
        );
    }

    #[test]
    fn store_inside_root_does_not_inflate_the_next_sample() {
        let area = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir_in(area.path()).unwrap();
        make_private(store.path());
        let cancel = AtomicBool::new(false);
        fs::write(area.path().join("sample"), b"123").unwrap();
        record(store.path(), area.path(), &cancel).unwrap();
        let next = record(store.path(), area.path(), &cancel).unwrap();
        assert_eq!((next.logical_bytes, next.files), (3, 1));
        assert_eq!(
            list(store.path(), area.path()).unwrap()[1].logical_change_bytes,
            Some(0)
        );
        assert!(record(store.path(), store.path(), &cancel).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_and_group_accessible_store() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let area = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let linked = area.path().join("linked");
        symlink(root.path(), &linked).unwrap();
        assert!(list(&linked, root.path()).is_err());
        fs::set_permissions(area.path(), fs::Permissions::from_mode(0o750)).unwrap();
        assert_eq!(
            list(area.path(), root.path()).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
