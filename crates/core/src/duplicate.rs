use crate::scan::Scan;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Serialize)]
pub struct Group {
    pub bytes_per_file: u64,
    pub hash: String,
    pub paths: Vec<PathBuf>,
}
#[derive(Debug, Default, Serialize)]
pub struct Duplicates {
    pub groups: Vec<Group>,
    pub errors: Vec<String>,
    pub cancelled: bool,
}

fn fingerprint(path: &Path, expected: u64, cancel: &AtomicBool) -> io::Result<String> {
    let before = fs::symlink_metadata(path)?;
    if !before.is_file() || before.file_type().is_symlink() || before.len() != expected {
        return Err(io::Error::other("file changed since scan"));
    }
    let mut file = File::open(path)?;
    let opened = file.metadata()?;
    if opened.len() != before.len() || opened.modified().ok() != before.modified().ok() {
        return Err(io::Error::other("file changed while opening"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (opened.dev(), opened.ino()) != (before.dev(), before.ino()) {
            return Err(io::Error::other("file identity changed"));
        }
    }
    let mut h = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let after = file.metadata()?;
    if after.len() != opened.len() || after.modified().ok() != opened.modified().ok() {
        return Err(io::Error::other("file changed during hash"));
    }
    Ok(h.finalize().to_hex().to_string())
}

/// Hash-equal candidates, not authorization to remove a file.
pub fn find_duplicates(scan: &Scan, cancel: &AtomicBool) -> Duplicates {
    let mut result = Duplicates::default();
    let mut by_size = BTreeMap::<u64, Vec<&Path>>::new();
    for entry in &scan.files {
        if entry.bytes > 0 {
            by_size.entry(entry.bytes).or_default().push(&entry.path);
        }
    }
    for (bytes, paths) in by_size {
        if cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            break;
        }
        if paths.len() < 2 {
            continue;
        }
        let mut hashes = BTreeMap::<String, Vec<PathBuf>>::new();
        #[cfg(unix)]
        let mut inodes = std::collections::HashSet::new();
        for p in paths {
            if cancel.load(Ordering::Relaxed) {
                result.cancelled = true;
                break;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if let Ok(m) = fs::symlink_metadata(p)
                    && !inodes.insert((m.dev(), m.ino()))
                {
                    continue;
                }
            }
            match fingerprint(p, bytes, cancel) {
                Ok(hash) => hashes.entry(hash).or_default().push(p.to_path_buf()),
                Err(err) => result.errors.push(format!("{}: {err}", p.display())),
            }
        }
        for (hash, paths) in hashes {
            if paths.len() > 1 {
                result.groups.push(Group {
                    bytes_per_file: bytes,
                    hash,
                    paths,
                });
            }
        }
    }
    result.groups.sort_by_key(|g| {
        std::cmp::Reverse(g.bytes_per_file.saturating_mul(g.paths.len() as u64 - 1))
    });
    result
}
