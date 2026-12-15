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
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn from_blocks(unit: u64, total: u64, free: u64, available: u64) -> Capacity {
    Capacity {
        total_bytes: total.saturating_mul(unit),
        free_bytes: free.saturating_mul(unit),
        available_bytes: available.saturating_mul(unit),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn capacity(path: &Path) -> io::Result<Capacity> {
    let stat = rustix::fs::statvfs(path)?;
    Ok(from_blocks(
        stat.f_frsize,
        stat.f_blocks,
        stat.f_bfree,
        stat.f_bavail,
    ))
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
                available_bytes: 32768
            },
        );
        assert_eq!(from_blocks(4096, u64::MAX, 0, 0).total_bytes, u64::MAX);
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
