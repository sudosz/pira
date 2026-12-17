//! Metadata-only probes. No disk enumeration, elevation, or file payload reads.
use pira_core::health::{self, Capacity};
use std::{
    fs::{self, Metadata},
    path::{Component, Path},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug)]
pub(crate) struct Facts {
    pub created: Option<u64>,
    pub modified: Option<u64>,
    pub accessed: Option<u64>,
    pub permissions: Permissions,
    pub volume: Option<Capacity>,
}

#[derive(Debug)]
pub(crate) enum Permissions {
    #[cfg(unix)]
    Unix { mode: u32, uid: u32, gid: u32 },
    #[cfg(not(unix))]
    ReadOnlyAttribute(bool),
}

fn timestamp(time: std::io::Result<SystemTime>) -> Option<u64> {
    time.ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|value| value.as_secs())
}

fn local_absolute(path: &Path) -> bool {
    if !path.is_absolute() || path.components().any(|p| matches!(p, Component::ParentDir)) {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        matches!(path.components().next(),
            Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    }
    #[cfg(not(windows))]
    true
}

fn is_link(info: &Metadata) -> bool {
    if info.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        // Also reject junctions/reparse objects that are not symlinks.
        info.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    false
}

fn direct_metadata(path: &Path, folder: bool) -> Option<Metadata> {
    if !local_absolute(path) {
        return None;
    }
    // Check each component before probing below it. The OS calls are metadata
    // only; they do not acquire a stable directory handle for adversarial races.
    const MAX_PARENTS: usize = 128;
    let parents: Vec<_> = path.ancestors().skip(1).take(MAX_PARENTS + 1).collect();
    if parents.len() > MAX_PARENTS {
        return None;
    }
    for parent in parents
        .into_iter()
        .rev()
        .filter(|parent| parent.is_absolute())
    {
        let info = fs::symlink_metadata(parent).ok()?;
        if is_link(&info) || !info.is_dir() {
            return None;
        }
    }
    let info = fs::symlink_metadata(path).ok()?;
    (!is_link(&info)
        && if folder {
            info.is_dir()
        } else {
            info.is_file()
        })
    .then_some(info)
}

fn same_observation(before: &Metadata, after: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        (
            before.dev(),
            before.ino(),
            before.ctime(),
            before.ctime_nsec(),
        ) == (after.dev(), after.ino(), after.ctime(), after.ctime_nsec())
    }
    #[cfg(not(unix))]
    {
        before.len() == after.len()
            && before.created().ok() == after.created().ok()
            && before.modified().ok() == after.modified().ok()
            && before.permissions() == after.permissions()
    }
}

pub(super) fn read(path: &Path, folder: bool) -> Option<Facts> {
    let before = direct_metadata(path, folder)?;
    let volume = if folder && health::SUPPORTED {
        health::capacity(path).ok().filter(|cap| {
            cap.total_bytes > 0
                && cap.free_bytes <= cap.total_bytes
                && cap.available_bytes <= cap.free_bytes
        })
    } else {
        None
    };
    let info = direct_metadata(path, folder)?;
    if !same_observation(&before, &info) {
        return None;
    }
    #[cfg(unix)]
    let permissions = {
        use std::os::unix::fs::MetadataExt as _;
        Permissions::Unix {
            mode: info.mode() & 0o7777,
            uid: info.uid(),
            gid: info.gid(),
        }
    };
    #[cfg(not(unix))]
    let permissions = Permissions::ReadOnlyAttribute(info.permissions().readonly());
    Some(Facts {
        created: timestamp(info.created()),
        modified: timestamp(info.modified()),
        accessed: timestamp(info.accessed()),
        permissions,
        volume,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn observes_folder_and_file_metadata_without_reading_payload() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let file = root.join("آزمون.txt");
        fs::write(&file, b"sample").unwrap();
        let started = fs::metadata(&file).unwrap().accessed().ok();
        assert!(read(&root, true).is_some());
        let result = read(&file, false).unwrap();
        assert!(result.modified.is_some());
        assert!(result.volume.is_none());
        assert_eq!(fs::metadata(&file).unwrap().accessed().ok(), started);
        assert!(read(&file, true).is_none());
        assert!(read(&root.join("missing"), true).is_none());
        assert!(read(Path::new("."), true).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn permission_bits_are_observed_and_symlink_components_rejected() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let direct = root.join("direct");
        fs::create_dir(&direct).unwrap();
        fs::set_permissions(&direct, fs::Permissions::from_mode(0o750)).unwrap();
        fs::write(direct.join("a.txt"), b"hello").unwrap();
        let Permissions::Unix { mode, .. } = read(&direct, true).unwrap().permissions;
        assert_eq!(mode, 0o750);
        let link = root.join("link");
        symlink(&direct, &link).unwrap();
        assert!(read(&link, true).is_none());
        assert!(read(&link.join("a.txt"), false).is_none());
        assert!(read(&direct.join("../direct"), true).is_none());
    }
}
