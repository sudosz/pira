//! On-demand filesystem capacity. This does not query hardware health.
use serde::Serialize;
use std::{io, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Capacity {
    pub total_bytes: u64,
    /// All free blocks, including blocks that may be reserved.
    pub free_bytes: u64,
    /// Bytes available to an ordinary process as reported by the filesystem.
    pub available_bytes: u64,
}

#[cfg(any(target_os = "linux", test))]
fn from_blocks(unit: u64, total: u64, free: u64, available: u64) -> Capacity {
    Capacity {
        total_bytes: total.saturating_mul(unit),
        free_bytes: free.saturating_mul(unit),
        available_bytes: available.saturating_mul(unit),
    }
}

#[cfg(target_os = "linux")]
pub fn capacity(path: &Path) -> io::Result<Capacity> {
    let stat = rustix::fs::statvfs(path)?;
    Ok(from_blocks(
        stat.f_frsize,
        stat.f_blocks,
        stat.f_bfree,
        stat.f_bavail,
    ))
}

#[cfg(not(target_os = "linux"))]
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

    #[cfg(target_os = "linux")]
    #[test]
    fn reads_a_real_mount_without_modifying_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("fixture");
        std::fs::write(&marker, b"fixture").unwrap();
        let sample = capacity(dir.path()).unwrap();
        assert!(sample.total_bytes > 0);
        assert_eq!(std::fs::read(&marker).unwrap(), b"fixture");
        assert_eq!(
            capacity(&dir.path().join("missing")).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn does_not_fabricate_capacity_on_unsupported_platforms() {
        assert_eq!(
            capacity(Path::new(".")).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }
}
