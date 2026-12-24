//! On-demand filesystem capacity. This does not query hardware health.
use serde::Serialize;
use std::{io, path::Path};

pub const SUPPORTED: bool = cfg!(any(target_os = "linux", target_os = "macos", windows));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Capacity {
    /// Filesystem capacity, which can be scoped to the caller by Windows quotas.
    pub total_bytes: u64,
    /// All free space reported by the filesystem, including reserved space if reported.
    pub free_bytes: u64,
    /// Free space available to the caller according to the filesystem.
    pub available_bytes: u64,
    /// File-entry accounting reported by the filesystem, when meaningful.
    /// It is not a count of files in the selected folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inodes: Option<Inodes>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Inodes {
    pub total: u64,
    pub free: u64,
    pub available: u64,
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn from_inodes(total: u64, free: u64, available: u64) -> Option<Inodes> {
    // Filesystems without bounded inode accounting may report zero or an
    // all-ones sentinel. Never turn unavailable/inconsistent data into a warning.
    (total > 0 && total != u64::MAX && available <= free && free <= total).then_some(Inodes {
        total,
        free,
        available,
    })
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn from_blocks(unit: u64, total: u64, free: u64, available: u64) -> Capacity {
    Capacity {
        total_bytes: total.saturating_mul(unit),
        free_bytes: free.saturating_mul(unit),
        available_bytes: available.saturating_mul(unit),
        inodes: None,
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn capacity(path: &Path) -> io::Result<Capacity> {
    let stat = rustix::fs::statvfs(path)?;
    let mut result = from_blocks(stat.f_frsize, stat.f_blocks, stat.f_bfree, stat.f_bavail);
    result.inodes = from_inodes(stat.f_files, stat.f_ffree, stat.f_favail);
    Ok(result)
}

#[cfg(windows)]
fn require_local_drive(path: &Path) -> io::Result<()> {
    use std::path::{Component, Prefix};

    if path.is_absolute()
        && matches!(
            path.components().next(),
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        )
    {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Windows capacity requires an absolute local drive path; network shares are unsupported",
        ))
    }
}

#[cfg(windows)]
pub fn capacity(path: &Path) -> io::Result<Capacity> {
    require_local_drive(path)?;
    let resolved = path.canonicalize()?;
    require_local_drive(&resolved)?;
    // fs4 safely resolves the containing volume, then reads its byte counts.
    // Canonicalizing rejects missing paths before Win32 can use a parent drive.
    let stats = fs4::statvfs(resolved)?;
    Ok(Capacity {
        total_bytes: stats.total_space(),
        free_bytes: stats.free_space(),
        available_bytes: stats.available_space(),
        inodes: None,
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn capacity(_path: &Path) -> io::Result<Capacity> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "this platform has no filesystem capacity provider yet",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_reported_free_and_user_available_separately() {
        assert_eq!(
            from_blocks(4096, 100, 12, 8),
            Capacity {
                total_bytes: 409600,
                free_bytes: 49152,
                available_bytes: 32768,
                inodes: None,
            },
        );
        assert_eq!(from_blocks(4096, u64::MAX, 0, 0).total_bytes, u64::MAX);
    }

    #[test]
    fn inode_counts_are_reported_only_when_consistent() {
        assert_eq!(
            from_inodes(100, 10, 8),
            Some(Inodes {
                total: 100,
                free: 10,
                available: 8
            })
        );
        assert_eq!(from_inodes(100, 0, 0).unwrap().available, 0);
        for counts in [
            (0, 0, 0),
            (u64::MAX, 0, 0),
            (100, 101, 0),
            (100, 4, 5),
            (100, 8, u64::MAX),
        ] {
            assert_eq!(from_inodes(counts.0, counts.1, counts.2), None);
        }
        let json = serde_json::to_value(from_blocks(1, 100, 10, 8)).unwrap();
        assert!(json.get("inodes").is_none());
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn reads_a_real_mount_without_modifying_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let selected = dir.path().join("capacity-اندازه");
        std::fs::create_dir(&selected).unwrap();
        let marker = selected.join("fixture");
        std::fs::write(&marker, b"fixture").unwrap();
        let sample = capacity(&selected).unwrap();
        assert!(sample.total_bytes > 0);
        assert_eq!(std::fs::read(&marker).unwrap(), b"fixture");
        assert_eq!(
            capacity(&selected.join("missing")).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_nonlocal_names_are_rejected_before_access() {
        for path in [
            r"\\server\share\folder",
            r"\\?\UNC\server\share\folder",
            r"C:relative",
        ] {
            assert_eq!(
                capacity(Path::new(path)).unwrap_err().kind(),
                io::ErrorKind::Unsupported
            );
        }
        assert!(require_local_drive(Path::new(r"C:\folder")).is_ok());
        assert!(require_local_drive(Path::new(r"\\?\C:\capacity-اندازه")).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn reads_a_long_unicode_local_path() {
        use std::os::windows::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let mut path = dir.path().canonicalize().unwrap();
        let name = "اندازه".repeat(10);
        while path.as_os_str().encode_wide().count() < 300 {
            path.push(&name);
            std::fs::create_dir(&path).unwrap();
        }
        let capacity = capacity(&path).unwrap();
        assert!(capacity.total_bytes > 0);
        assert!(capacity.available_bytes <= capacity.free_bytes);
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    #[test]
    fn does_not_fabricate_capacity_on_unsupported_platforms() {
        assert_eq!(
            capacity(Path::new(".")).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }
}
