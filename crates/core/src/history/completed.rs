//! Linux reviewed persistence of complete default-scan aggregates already in memory.
use super::{Sample, sample_from_scan, sampled_time, save_sample, scope_identity};
use crate::scan::{self, Scan, ScanOptions, ScanProgress};
use rustix::fs::{self as nix, CWD, Mode, OFlags, ResolveFlags};
use std::{
    fs::{self, File},
    io,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

struct Anchor {
    path: PathBuf,
    handle: File,
    id: (u64, u64),
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

impl Anchor {
    fn open(path: &Path, private: bool) -> io::Result<Self> {
        let path = std::path::absolute(path)?;
        let handle = File::from(nix::openat2(
            CWD,
            &path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )?);
        let info = handle.metadata()?;
        if private
            && (info.uid() != rustix::process::geteuid().as_raw() || info.mode() & 0o077 != 0)
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "choose a history store owned by you with no group or other access",
            ));
        }
        let physical = fs::canonicalize(&path)?;
        let physical_info = fs::symlink_metadata(&physical)?;
        if (physical_info.dev(), physical_info.ino()) != (info.dev(), info.ino()) {
            return Err(invalid(
                "the selected directory changed while preparing the selection",
            ));
        }
        Ok(Self {
            path: physical,
            id: (info.dev(), info.ino()),
            handle,
        })
    }
}

/// The only constructor measures an ordinary default scan. A partial scan,
/// inaccessible anchor, or uncertain clock remains viewable but is not capturable.
pub struct CompleteCapture {
    scope: Anchor,
    sample: Sample,
    scope_identity: String,
}

pub fn scan_for_history(
    root: &Path,
    cancel: &AtomicBool,
) -> io::Result<(Scan, Option<CompleteCapture>)> {
    scan_for_history_with_progress(root, cancel, |_| {})
}

/// Keeps the history capture checks identical to an ordinary desktop scan.
pub fn scan_for_history_with_progress(
    root: &Path,
    cancel: &AtomicBool,
    observe: impl FnMut(ScanProgress),
) -> io::Result<(Scan, Option<CompleteCapture>)> {
    let pinned = Anchor::open(root, false).ok();
    let scan = scan::scan_with_progress(root, &ScanOptions::default(), cancel, observe)?;
    let capture = pinned.and_then(|scope| {
        let current = Anchor::open(&scan.root, false).ok()?;
        let sample = sample_from_scan(&scan, sampled_time().ok()?, None);
        let scope_identity = scope_identity(&scope.path, &scope.handle.metadata().ok()?);
        (scope.path == scan.root
            && scope.id == current.id
            && sample.comparable()
            && scan.excluded_directories == 0)
            .then_some(CompleteCapture {
                scope,
                sample,
                scope_identity,
            })
    });
    Ok((scan, capture))
}

impl CompleteCapture {
    pub fn sample(&self) -> &Sample {
        &self.sample
    }

    pub fn root(&self) -> &Path {
        &self.scope.path
    }

    pub fn prepare(&self, scope: &Path, store: &Path) -> io::Result<RecordReview> {
        let scope = Anchor::open(scope, false)?;
        if scope.id != self.scope.id || scope.path != self.scope.path {
            return Err(invalid(
                "the selected scope is not the directory captured by the completed scan",
            ));
        }
        let store = Anchor::open(store, true)?;
        if store.id == scope.id || store.path.starts_with(&scope.path) {
            return Err(invalid(
                "a store for an already completed scan must be outside the scanned folder",
            ));
        }
        Ok(RecordReview {
            scope,
            store,
            sampled_unix_ns: self.sample.sampled_unix_ns,
        })
    }

    /// Save the captured aggregate at its original time. No scan is started.
    /// A stale review, collision, or moved directory is never overwritten.
    pub fn save(&self, review: RecordReview) -> io::Result<&Sample> {
        if review.scope.id != self.scope.id
            || review.scope.path != self.scope.path
            || review.sampled_unix_ns != self.sample.sampled_unix_ns
        {
            return Err(invalid("saved review was prepared for a different scan"));
        }
        if Anchor::open(&review.scope.path, false)?.id != review.scope.id
            || Anchor::open(&review.store.path, true)?.id != review.store.id
        {
            return Err(invalid(
                "the reviewed location was replaced; review the record again",
            ));
        }
        // Pin both tempfile creation and the final no-clobber publication to the
        // reviewed directory, even if its lexical path changes at this point.
        let anchored_store =
            PathBuf::from(format!("/proc/self/fd/{}", review.store.handle.as_raw_fd()));
        save_sample(
            &anchored_store,
            &review.scope.path,
            &self.sample,
            Some(&self.scope_identity),
        )?;
        Ok(&self.sample)
    }
}

pub struct RecordReview {
    sampled_unix_ns: u64,
    scope: Anchor,
    store: Anchor,
}

impl RecordReview {
    pub fn scope(&self) -> &Path {
        &self.scope.path
    }
    pub fn store(&self) -> &Path {
        &self.store.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn private(path: &Path) {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn stores_original_aggregate_once_without_scanning_current_contents() {
        let root = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        private(store.path());
        let source = root.path().join("not-in-saved-history.txt");
        fs::write(&source, b"old").unwrap();
        let (_, capture) = scan_for_history(root.path(), &AtomicBool::new(false)).unwrap();
        let capture = capture.unwrap();
        let plan = capture.prepare(root.path(), store.path()).unwrap();
        assert_eq!(fs::read_dir(store.path()).unwrap().count(), 0);
        fs::write(&source, b"a different and longer live file").unwrap();
        let saved = capture.save(plan).unwrap();
        assert_eq!(saved.logical_bytes, 3);
        assert_eq!(saved.sampled_unix_ns, capture.sample().sampled_unix_ns);
        assert_eq!(
            super::super::list(store.path(), root.path()).unwrap().len(),
            1
        );
        let path = fs::read_dir(store.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(
            !fs::read_to_string(&path)
                .unwrap()
                .contains("not-in-saved-history")
        );
        assert_eq!(
            capture
                .save(capture.prepare(root.path(), store.path()).unwrap())
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_dir(store.path()).unwrap().count(), 1);
        assert_eq!(
            fs::read(&source).unwrap(),
            b"a different and longer live file"
        );
    }

    #[test]
    fn completed_capture_and_normal_record_share_only_the_original_scope_identity() {
        let area = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        private(store.path());
        let scope = area.path().join("common-location");
        fs::create_dir(&scope).unwrap();
        fs::write(scope.join("a"), b"old").unwrap();
        let stop = AtomicBool::new(false);
        let (_, capture) = scan_for_history(&scope, &stop).unwrap();
        let capture = capture.unwrap();
        capture
            .save(capture.prepare(&scope, store.path()).unwrap())
            .unwrap();

        fs::write(scope.join("b"), b"xx").unwrap();
        super::super::record(store.path(), &scope, &stop).unwrap();
        fs::rename(&scope, area.path().join("previous-location")).unwrap();
        fs::create_dir(&scope).unwrap();
        fs::write(scope.join("c"), b"a different workspace").unwrap();
        let (_, replacement) = scan_for_history(&scope, &stop).unwrap();
        let replacement = replacement.unwrap();
        replacement
            .save(replacement.prepare(&scope, store.path()).unwrap())
            .unwrap();
        let points = super::super::list(store.path(), &scope).unwrap();

        assert_eq!(points.len(), 3);
        assert_eq!(points[1].logical_change_bytes, Some(2));
        assert_eq!(points[2].logical_change_bytes, None);
    }

    #[test]
    fn refuses_partial_or_changed_scope_and_store_and_does_not_follow_links() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("scan");
        let store = root.path().join("store");
        let moved = root.path().join("moved-store");
        let unrelated = root.path().join("unrelated");
        let nested = source.join("nested-store");
        fs::create_dir_all(&nested).unwrap();
        for folder in [&store, &unrelated] {
            fs::create_dir(folder).unwrap();
            private(folder);
        }
        private(&nested);
        let (_, partial) = scan_for_history(&source, &AtomicBool::new(true)).unwrap();
        assert!(partial.is_none());
        let (_, a) = scan_for_history(&source, &AtomicBool::new(false)).unwrap();
        let a = a.unwrap();
        assert!(a.prepare(&unrelated, &store).is_err());
        assert!(a.prepare(&source, &nested).is_err());
        let plan = a.prepare(&source, &store).unwrap();
        let (_, b) = scan_for_history(&source, &AtomicBool::new(false)).unwrap();
        assert!(b.unwrap().save(plan).is_err());
        let plan = a.prepare(&source, &store).unwrap();
        fs::rename(&store, &moved).unwrap();
        symlink(&unrelated, &store).unwrap();
        assert!(a.save(plan).is_err());
        let moved_source = root.path().join("source-original");
        fs::rename(&source, &moved_source).unwrap();
        fs::create_dir(&source).unwrap();
        assert!(a.prepare(&source, &moved).is_err());
        assert_eq!(fs::read_dir(&unrelated).unwrap().count(), 0);
        assert_eq!(fs::read_dir(&moved).unwrap().count(), 0);
    }
}
