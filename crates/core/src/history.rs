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
    let scan = scan::scan(root, &options, cancel)?;
    let sample = sample_from_scan(
        &scan,
        sampled_time()?,
        excluded.map(|path| {
            blake3::hash(path.as_os_str().as_encoded_bytes())
                .to_hex()
                .to_string()
        }),
    );
    save_sample(store, &scan.root, &sample)?;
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

fn save_sample(store: &Path, root: &Path, sample: &Sample) -> io::Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(store)?;
    serde_json::to_writer(&mut temp, sample)?;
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
pub use completed::{CompleteCapture, RecordReview, scan_for_history};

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
        let sample: Sample = serde_json::from_slice(&bytes)?;
        if sample.schema != SCHEMA || sample.sampled_unix_ns != nanos {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "history schema or timestamp does not match",
            ));
        }
        samples.push(sample);
    }
    samples.sort_unstable_by_key(|s| s.sampled_unix_ns);
    let mut previous = None;
    Ok(samples
        .into_iter()
        .map(|sample| {
            let current = sample
                .comparable()
                .then_some(i128::from(sample.logical_bytes));
            let logical_change_bytes =
                current
                    .zip(previous.take())
                    .and_then(|(new, (old, previous_exclusion))| {
                        (sample.excluded_store == previous_exclusion).then_some(new - old)
                    });
            previous = current.map(|bytes| (bytes, sample.excluded_store.clone()));
            Point {
                sample,
                logical_change_bytes,
            }
        })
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
