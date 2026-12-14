use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
/// Copy a regular file to a new path; never overwrite or delete the source.
/// Intended for explicitly chosen local destinations, not untrusted directory trees.
pub fn verified_copy(source: &Path, destination: &Path, cancel: &AtomicBool) -> io::Result<u64> {
    let m = fs::symlink_metadata(source)?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err(io::Error::other("source must be a regular file"));
    }
    if destination.try_exists()? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination exists",
        ));
    }
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut input = File::open(source)?;
    let opened = input.metadata()?;
    if opened.len() != m.len() || opened.modified().ok() != m.modified().ok() {
        return Err(io::Error::other("source changed"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (opened.dev(), opened.ino()) != (m.dev(), m.ino()) {
            return Err(io::Error::other("source identity changed"));
        }
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    let mut hash = blake3::Hasher::new();
    let mut buffer = [0u8; 65536];
    let mut copied = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        tmp.write_all(&buffer[..n])?;
        copied += n as u64;
    }
    let after = input.metadata()?;
    if copied != opened.len()
        || after.len() != opened.len()
        || after.modified().ok() != opened.modified().ok()
    {
        return Err(io::Error::other("source changed during copy"));
    }
    tmp.flush()?;
    tmp.as_file().sync_all()?;
    tmp.seek(SeekFrom::Start(0))?;
    let mut actual = blake3::Hasher::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = tmp.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        actual.update(&buffer[..n]);
    }
    if actual.finalize() != hash.finalize() {
        return Err(io::Error::other("copy verification failed"));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    tmp.persist_noclobber(destination).map_err(|e| e.error)?;
    Ok(copied)
}
