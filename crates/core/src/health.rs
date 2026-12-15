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
fn windows_directory_name(path: &Path) -> Vec<u16> {
    use std::{os::windows::ffi::OsStrExt, path::Prefix};

    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if matches!(
        path.components().next(),
        Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    ) && !wide.ends_with(&[u16::from(b'\\')])
    {
        // GetDiskFreeSpaceExW requires a trailing backslash for UNC paths.
        wide.push(u16::from(b'\\'));
    }
    wide.push(0);
    wide
}

#[cfg(windows)]
pub fn capacity(path: &Path) -> io::Result<Capacity> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    // Canonicalize the selected existing path so long and Unicode names reach
    // the Win32 API unchanged, including extended-length and UNC prefixes.
    let directory = windows_directory_name(&path.canonicalize()?);
    let mut sample = Capacity {
        total_bytes: 0,
        free_bytes: 0,
        available_bytes: 0,
    };
    // SAFETY: canonicalize rejects interior NUL. The UTF-16 buffer is NUL-terminated
    // and lives through the call, and the three mutable u64 outputs do not alias.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            directory.as_ptr(),
            &mut sample.available_bytes,
            &mut sample.total_bytes,
            &mut sample.free_bytes,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(sample)
    }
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
    fn windows_directory_names_preserve_unicode_and_complete_unc_paths() {
        for (input, expected) in [
            (r"C:\Users\capacity-اندازه", r"C:\Users\capacity-اندازه"),
            (r"\\server\share", r"\\server\share\"),
            (r"\\?\UNC\server\share", r"\\?\UNC\server\share\"),
            (r"\\?\UNC\server\share\", r"\\?\UNC\server\share\"),
        ] {
            let wide = windows_directory_name(Path::new(input));
            assert_eq!(wide, expected.encode_utf16().chain([0]).collect::<Vec<_>>());
        }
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
