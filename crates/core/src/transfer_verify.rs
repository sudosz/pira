//! Read-only content verification of an explicit pair. Not a copy receipt.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
use super::open_source;
use super::{FileStamp, invalid, is_link, selected_path, validate_no_links};
use serde::Serialize;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct VerifyReport {
    pub matches: bool,
    pub left_bytes: u64,
    pub right_bytes: u64,
}

/// Compares file contents by length and BLAKE3 without writing. This checks
/// the bytes read, not permissions, metadata equivalence, or durability.
/// Intended for local files in trusted directories; not a filesystem snapshot.
pub fn verify_files(left: &Path, right: &Path, cancel: &AtomicBool) -> io::Result<VerifyReport> {
    verify_files_inner(left, right, cancel, || {})
}

fn verify_files_inner(
    left: &Path,
    right: &Path,
    cancel: &AtomicBool,
    mut on_chunk: impl FnMut(),
) -> io::Result<VerifyReport> {
    check_cancel(cancel)?;
    let mut left = Input::open(left)?;
    check_cancel(cancel)?;
    let mut right = Input::open(right)?;
    let left_bytes = left.stamp.length;
    let right_bytes = right.stamp.length;

    let matches = left_bytes == right_bytes
        && left.hash(cancel, &mut on_chunk)? == right.hash(cancel, &mut on_chunk)?;
    check_cancel(cancel)?;
    // Recheck both inputs only after the comparison. A stable first hash
    // alone would miss changes to the first path while reading the second.
    left.validate()?;
    right.validate()?;
    check_cancel(cancel)?;
    Ok(VerifyReport {
        matches,
        left_bytes,
        right_bytes,
    })
}

#[derive(Clone, Copy, Serialize)]
pub enum ChecksumAlgorithm {
    #[serde(rename = "sha256")]
    Sha256,
    #[serde(rename = "blake3")]
    Blake3,
}

#[derive(Serialize)]
pub struct ChecksumReport {
    pub algorithm: ChecksumAlgorithm,
    pub bytes: u64,
    pub digest: String,
    pub matches: Option<bool>,
}

/// Hash exactly one selected regular file without writing a report or sidecar.
/// A digest is not a signature, and this read is not a filesystem snapshot.
pub fn checksum_file(
    path: &Path,
    algorithm: ChecksumAlgorithm,
    expected: Option<&str>,
    cancel: &AtomicBool,
) -> io::Result<ChecksumReport> {
    use sha2::{Digest, Sha256};
    if expected.is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err(invalid("expected checksum must be 64 hexadecimal digits"));
    }
    check_cancel(cancel)?;
    let mut input = Input::open(path)?;
    let bytes = input.stamp.length;
    let digest = match algorithm {
        ChecksumAlgorithm::Sha256 => {
            let mut hash = Sha256::new();
            input.read_chunks(cancel, |chunk| hash.update(chunk))?;
            let digits = b"0123456789abcdef";
            let mut hex = String::with_capacity(64);
            for b in hash.finalize() {
                hex.push(char::from(digits[usize::from(b >> 4)]));
                hex.push(char::from(digits[usize::from(b & 0x0f)]));
            }
            hex
        }
        ChecksumAlgorithm::Blake3 => input.hash(cancel, &mut || {})?.to_hex().to_string(),
    };
    input.validate()?;
    check_cancel(cancel)?;
    Ok(ChecksumReport {
        algorithm,
        bytes,
        matches: expected.map(|s| digest.eq_ignore_ascii_case(s)),
        digest,
    })
}

struct Input {
    path: PathBuf,
    file: File,
    stamp: FileStamp,
    created_at: Option<std::time::SystemTime>,
}

impl Input {
    fn open(path: &Path) -> io::Result<Self> {
        #[cfg(windows)]
        require_local_disk_path(&std::path::absolute(path)?)?;
        let path = selected_path(path, false)?;
        let original = fs::symlink_metadata(&path)?;
        let stamp = file_stamp(&original)?;
        let created_at = original.created().ok();
        let file = open_for_verify(&path)?;
        let input = Self {
            path,
            file,
            stamp,
            created_at,
        };
        input.validate()?;
        Ok(input)
    }

    fn validate(&self) -> io::Result<()> {
        validate_no_links(&self.path)?;
        let current = fs::symlink_metadata(&self.path)?;
        let opened = self.file.metadata()?;
        if file_stamp(&opened)? != self.stamp
            || file_stamp(&current)? != self.stamp
            || opened.created().ok() != self.created_at
            || current.created().ok() != self.created_at
        {
            return Err(changed());
        }
        Ok(())
    }

    fn hash(
        &mut self,
        cancel: &AtomicBool,
        on_chunk: &mut impl FnMut(),
    ) -> io::Result<blake3::Hash> {
        let mut hash = blake3::Hasher::new();
        self.read_chunks(cancel, |chunk| {
            hash.update(chunk);
            on_chunk();
        })?;
        Ok(hash.finalize())
    }

    fn read_chunks(
        &mut self,
        cancel: &AtomicBool,
        mut accept: impl FnMut(&[u8]),
    ) -> io::Result<()> {
        let mut buffer = [0u8; 64 * 1024];
        let mut left = self.stamp.length;
        while left > 0 {
            check_cancel(cancel)?;
            let capacity = left.min(buffer.len() as u64) as usize;
            let n = self.file.read(&mut buffer[..capacity])?;
            if n == 0 {
                return Err(changed());
            }
            accept(&buffer[..n]);
            left -= n as u64;
        }
        check_cancel(cancel)?;
        if self.file.read(&mut buffer[..1])? != 0 {
            return Err(changed());
        }
        Ok(())
    }
}

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "verification cancelled",
        ))
    } else {
        Ok(())
    }
}

fn changed() -> io::Error {
    io::Error::other("an input changed during verification; compare it again")
}

fn file_stamp(metadata: &fs::Metadata) -> io::Result<FileStamp> {
    if !metadata.is_file() || is_link(metadata) {
        return Err(invalid(
            "verification accepts only regular files, not links or special files",
        ));
    }
    FileStamp::read(metadata)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn open_for_verify(path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open, openat};
    use std::path::Component;

    let mut parts = path.components().peekable();
    if parts.next() != Some(Component::RootDir) {
        return Err(invalid("verification requires an absolute file path"));
    }
    let dir_mode = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut directory = open("/", dir_mode, Mode::empty())?;
    while let Some(Component::Normal(part)) = parts.next() {
        if parts.peek().is_none() {
            return Ok(openat(
                &directory,
                part,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )?
            .into());
        }
        directory = openat(&directory, part, dir_mode, Mode::empty())?;
    }
    Err(invalid("verification requires a regular file path"))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn open_for_verify(path: &Path) -> io::Result<File> {
    open_source(path, true)
}

#[cfg(windows)]
fn require_local_disk_path(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Prefix};
    let mut components = path.components();
    let drive = matches!(
        components.next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    );
    if !drive || components.any(|part| matches!(part, Component::Normal(s) if s.encode_wide().any(|c| c == u16::from(b':')))) {
        return Err(invalid("select a local drive file, not a network path or alternate data stream"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        (temp, root.join("left.dat"), root.join("right.dat"))
    }

    #[test]
    fn equal_empty_and_equal_nonempty_files_match() {
        let (_temp, left, right) = pair();
        let cancel = AtomicBool::new(false);
        for bytes in [Vec::new(), vec![17; 140_000]] {
            fs::write(&left, &bytes).unwrap();
            fs::write(&right, &bytes).unwrap();
            assert_eq!(
                verify_files(&left, &right, &cancel).unwrap(),
                VerifyReport {
                    matches: true,
                    left_bytes: bytes.len() as u64,
                    right_bytes: bytes.len() as u64,
                }
            );
            assert_eq!(fs::read(&left).unwrap(), bytes);
            assert_eq!(fs::read(&right).unwrap(), bytes);
        }
    }

    #[test]
    fn same_length_content_differences_are_detected() {
        let (_temp, left, right) = pair();
        let cancel = AtomicBool::new(false);
        fs::write(&left, b"one").unwrap();
        fs::write(&right, b"two").unwrap();
        assert!(!verify_files(&left, &right, &cancel).unwrap().matches);
        fs::write(&right, b"more bytes").unwrap();
        assert!(!verify_files(&left, &right, &cancel).unwrap().matches);
    }

    #[test]
    fn cancellations_and_changed_inputs_produce_no_verdict() {
        let (_temp, left, right) = pair();
        fs::write(&left, vec![0; 140_000]).unwrap();
        fs::write(&right, vec![0; 140_000]).unwrap();
        let cancel = AtomicBool::new(false);
        let result = verify_files_inner(&left, &right, &cancel, || {
            cancel.store(true, Ordering::Relaxed);
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        cancel.store(false, Ordering::Relaxed);
        let mut chunks = 0;
        let result = verify_files_inner(&left, &right, &cancel, || {
            chunks += 1;
            if chunks == 4 {
                // The first input has finished hashing by this point.
                fs::write(&left, b"changed").unwrap();
            }
        });
        assert!(result.unwrap_err().to_string().contains("changed"));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_links_instead_of_reading_their_targets() {
        use std::os::unix::fs::symlink;
        let (temp, left, right) = pair();
        fs::write(&left, b"left").unwrap();
        symlink(&left, &right).unwrap();
        let alias = left.with_file_name("parent-alias");
        symlink(temp.path(), &alias).unwrap();
        let cancel = AtomicBool::new(false);
        assert!(verify_files(&left, &right, &cancel).is_err());
        assert!(verify_files(&left, &alias.join("left.dat"), &cancel).is_err());
        assert!(verify_files(&left, left.parent().unwrap(), &cancel).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn refuses_fifo_without_waiting_for_a_writer() {
        let (_temp, left, right) = pair();
        fs::write(&left, b"left").unwrap();
        rustix::fs::mkfifoat(rustix::fs::CWD, &right, rustix::fs::Mode::RUSR).unwrap();
        assert!(verify_files(&left, &right, &AtomicBool::new(false)).is_err());
    }
}
