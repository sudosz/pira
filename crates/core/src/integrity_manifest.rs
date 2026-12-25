//! Versioned, bounded checksums for an explicitly selected set of local files.
//! Manifests are inert data. Review never opens member files; verification
//! needs the exact reviewed manifest plus root identity. No file is written.
use caseless::Caseless;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    io::{self, Read},
    path::Path,
    sync::atomic::AtomicBool,
};
use unicode_normalization::UnicodeNormalization;

const MAX_ITEMS: usize = 64;
const MAX_PATH_BYTES: usize = 1024;
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const MAX_TOTAL_BYTES: u64 = 8 * 1024 * 1024 * 1024;
pub const MAX_INDEXED_CHECKSUM_BYTES: u64 = MAX_TOTAL_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Algorithm {
    Sha256,
    Blake3,
}

/// Digest of bytes explicitly read from one indexed file, not a signature,
/// preserved snapshot, durability check, or proof of historic file contents.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct IndexedChecksum {
    pub algorithm: Algorithm,
    pub bytes: u64,
    pub digest: String,
}

pub fn indexed_checksum_available(entry: &crate::scan::Entry) -> bool {
    #[cfg(target_os = "linux")]
    {
        entry.path.is_absolute()
            && entry.path.to_str().is_some_and(safe_display)
            && entry.path.file_name().is_some()
            && entry.bytes <= MAX_INDEXED_CHECKSUM_BYTES
            && entry.preview_stamp.is_some()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = entry;
        false
    }
}

pub fn checksum_indexed(
    entry: &crate::scan::Entry,
    algorithm: Algorithm,
    cancel: &AtomicBool,
) -> io::Result<IndexedChecksum> {
    checksum_indexed_with_progress(entry, algorithm, cancel, |_| {})
}

/// Observe actual bytes hashed from the pinned, read-only descriptor. The
/// last byte count is not completion: stamp/path checks still must succeed.
pub fn checksum_indexed_with_progress(
    entry: &crate::scan::Entry,
    algorithm: Algorithm,
    cancel: &AtomicBool,
    observe: impl FnMut(u64),
) -> io::Result<IndexedChecksum> {
    if !indexed_checksum_available(entry) {
        return Err(invalid("a fresh eligible Linux file scan is required"));
    }
    #[cfg(target_os = "linux")]
    {
        linux::checksum_indexed(entry, algorithm, cancel, observe)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (algorithm, cancel, observe);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "indexed checksum is Linux only",
        ))
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub path: String,
    pub bytes: u64,
    pub digest: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u8,
    pub algorithm: Algorithm,
    pub files: Vec<Member>,
}

#[derive(Debug, Serialize)]
pub struct Review {
    pub root: String,
    pub manifest: Manifest,
    pub maximum_read_bytes: u64,
    pub approval: String,
    pub member_content_read: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Match,
    DigestMismatch,
    SizeMismatch,
    Missing,
    Unavailable,
}

#[derive(Debug, Serialize)]
pub struct Checked {
    pub path: String,
    pub status: Status,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub matches: bool,
    pub files: Vec<Checked>,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[cfg(target_os = "linux")]
fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "checksum manifest cancelled")
}

fn safe_display(text: &str) -> bool {
    !text.chars().any(|ch| {
        ch.is_control()
            || matches!(ch, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}')
    })
}

fn safe_component(part: &str) -> bool {
    let base = part
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    !part.is_empty()
        && !matches!(part, "." | "..")
        && !part.ends_with([' ', '.'])
        && !part.contains(['/', '\\', ':', '*', '?', '<', '>', '|', '"'])
        && safe_display(part)
        && !matches!(
            base.as_str(),
            "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
        )
        && !((base.starts_with("com") || base.starts_with("lpt"))
            && base.len() == 4
            && matches!(base.as_bytes()[3], b'1'..=b'9'))
}

fn portable_key(path: &str) -> Option<String> {
    if path.len() > MAX_PATH_BYTES {
        return None;
    }
    let mut key = String::new();
    for part in path.split('/') {
        if !safe_component(part) {
            return None;
        }
        // Check a conservative portable comparison key, never use this
        // normalized form for I/O or rewrite the manifest's exact pathname.
        let folded: String = part.nfkc().default_case_fold().nfkc().collect();
        if !safe_component(&folded) {
            return None;
        }
        if !key.is_empty() {
            key.push('/');
        }
        key.push_str(&folded);
        if key.len() > MAX_PATH_BYTES * 4 {
            return None;
        }
    }
    (!key.is_empty()).then_some(key)
}

fn validate_names<'a>(names: impl IntoIterator<Item = &'a str>) -> io::Result<()> {
    let mut seen = BTreeSet::new();
    let mut count = 0;
    for path in names {
        count += 1;
        let key = portable_key(path)
            .ok_or_else(|| invalid("manifest requires exact portable relative paths"))?;
        if count > MAX_ITEMS || !seen.insert(key) {
            return Err(invalid(
                "manifest needs unique portable relative paths (1–64 files)",
            ));
        }
    }
    if count == 0 {
        return Err(invalid("select at least one file"));
    }
    // A file cannot also be the parent of another file. Check every normalized
    // prefix rather than relying on neighboring sort order.
    for path in &seen {
        if path
            .match_indices('/')
            .any(|(idx, _)| seen.contains(&path[..idx]))
        {
            return Err(invalid("a manifest file cannot also be a parent folder"));
        }
    }
    Ok(())
}

impl Manifest {
    pub fn inspect(reader: impl Read) -> io::Result<Self> {
        let mut bytes = Vec::new();
        reader
            .take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(invalid("manifest exceeds 256 KiB"));
        }
        let mut manifest: Self = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        manifest.validate()?;
        for file in &mut manifest.files {
            file.digest.make_ascii_lowercase();
        }
        Ok(manifest)
    }

    fn validate(&self) -> io::Result<u64> {
        if self.version != 1 {
            return Err(invalid("unsupported checksum manifest version"));
        }
        validate_names(self.files.iter().map(|f| f.path.as_str()))?;
        let mut bytes = 0u64;
        for file in &self.files {
            if file.digest.len() != 64 || !file.digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid(
                    "manifest digests must be 64 hexadecimal characters",
                ));
            }
            bytes = bytes
                .checked_add(file.bytes)
                .filter(|n| *n <= MAX_TOTAL_BYTES)
                .ok_or_else(|| invalid("manifest logical bytes exceed the 8 GiB review limit"))?;
        }
        Ok(bytes)
    }
}

pub fn create(
    root: &Path,
    files: &[String],
    algorithm: Algorithm,
    cancel: &AtomicBool,
) -> io::Result<Manifest> {
    validate_names(files.iter().map(String::as_str))?;
    #[cfg(target_os = "linux")]
    return linux::create(root, files, algorithm, cancel);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (root, algorithm, cancel);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "scoped manifest hashing is currently supported on Linux",
        ))
    }
}

pub fn review(root: &Path, manifest: Manifest) -> io::Result<Review> {
    let bytes = manifest.validate()?;
    #[cfg(target_os = "linux")]
    return linux::review(root, manifest, bytes);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (root, manifest, bytes);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "scoped manifest hashing is currently supported on Linux",
        ))
    }
}

pub fn verify(
    root: &Path,
    manifest: Manifest,
    approval: &str,
    cancel: &AtomicBool,
) -> io::Result<Report> {
    let bytes = manifest.validate()?;
    #[cfg(target_os = "linux")]
    return linux::verify(root, manifest, bytes, approval, cancel);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (root, manifest, bytes, approval, cancel);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "scoped manifest hashing is currently supported on Linux",
        ))
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use rustix::fs::{self as nix, CWD, Mode, OFlags, ResolveFlags};
    use sha2::{Digest, Sha256};
    use std::{
        fs::{File, Metadata},
        os::{fd::AsRawFd, unix::fs::MetadataExt},
        path::{Component, PathBuf},
        sync::atomic::Ordering,
    };

    const BLOCK: usize = 64 * 1024;
    const FLAGS: ResolveFlags = ResolveFlags::NO_SYMLINKS.union(ResolveFlags::NO_MAGICLINKS);
    const MEMBER_FLAGS: ResolveFlags = FLAGS
        .union(ResolveFlags::BENEATH)
        .union(ResolveFlags::NO_XDEV);

    fn check(cancel: &AtomicBool) -> io::Result<()> {
        if cancel.load(Ordering::Relaxed) {
            Err(cancelled())
        } else {
            Ok(())
        }
    }

    fn changed() -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "selected filesystem identity changed; review again",
        )
    }

    struct Root {
        path: PathBuf,
        file: File,
        identity: (u64, u64, i64, i64),
    }

    impl Root {
        fn open(path: &Path) -> io::Result<Self> {
            let path = std::path::absolute(path)?;
            if path.to_str().is_none_or(|text| !safe_display(text))
                || path
                    .components()
                    .any(|part| matches!(part, Component::ParentDir))
            {
                return Err(invalid("choose an exact UTF-8 local folder path"));
            }
            let file = open_root(&path)?;
            let filesystem = nix::fstatfs(&file)?.f_type as u32;
            // Narrow local filesystems only; no proc/sysfs/network or
            // unsupported virtual filesystems. Member opens cannot cross mounts.
            if ![
                0xef53,
                0x9123_683e,
                0x5846_5342,
                0xf2f5_2010,
                0x0102_1994,
                0x794c_7630,
            ]
            .contains(&filesystem)
            {
                return Err(invalid(
                    "checksum manifests require a supported local filesystem",
                ));
            }
            let meta = file.metadata()?;
            Ok(Self {
                path,
                file,
                identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
            })
        }

        fn validate(&self) -> io::Result<()> {
            let metadata = open_root(&self.path)?.metadata()?;
            if (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            ) != self.identity
            {
                return Err(changed());
            }
            Ok(())
        }

        fn member(&self, name: &str) -> io::Result<File> {
            self.validate()?;
            Ok(nix::openat2(
                &self.file,
                name,
                OFlags::PATH | OFlags::CLOEXEC,
                Mode::empty(),
                MEMBER_FLAGS,
            )?
            .into())
        }

        fn approval(&self, manifest: &Manifest) -> io::Result<String> {
            let mut hash = blake3::Hasher::new();
            hash.update(b"pira-checksum-manifest-review-v1\0");
            let root = self
                .path
                .to_str()
                .ok_or_else(|| invalid("root must be UTF-8"))?;
            hash.update(&(root.len() as u64).to_le_bytes());
            hash.update(root.as_bytes());
            hash.update(&self.identity.0.to_le_bytes());
            hash.update(&self.identity.1.to_le_bytes());
            hash.update(&self.identity.2.to_le_bytes());
            hash.update(&self.identity.3.to_le_bytes());
            hash.update(&serde_json::to_vec(manifest).map_err(io::Error::other)?);
            Ok(hash.finalize().to_hex().to_string())
        }
    }

    fn open_root(path: &Path) -> io::Result<File> {
        Ok(nix::openat2(
            CWD,
            path,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            FLAGS,
        )?
        .into())
    }

    #[derive(PartialEq, Eq)]
    struct Stamp {
        dev: u64,
        ino: u64,
        bytes: u64,
        links: u64,
        mode: u32,
        modified: (i64, i64),
        changed: (i64, i64),
    }

    impl Stamp {
        fn read(meta: Metadata) -> io::Result<Self> {
            if !meta.is_file() || meta.nlink() != 1 {
                return Err(invalid("manifest accepts only singly linked regular files"));
            }
            Ok(Self {
                dev: meta.dev(),
                ino: meta.ino(),
                bytes: meta.len(),
                links: meta.nlink(),
                mode: meta.mode(),
                modified: (meta.mtime(), meta.mtime_nsec()),
                changed: (meta.ctime(), meta.ctime_nsec()),
            })
        }
    }

    struct Input {
        anchored: File,
        stamp: Stamp,
    }

    impl Input {
        fn open(root: &Root, name: &str) -> io::Result<Self> {
            let anchored = root.member(name)?;
            let stamp = Stamp::read(anchored.metadata()?)?;
            Ok(Self { anchored, stamp })
        }

        fn validate(&self, root: &Root, name: &str) -> io::Result<()> {
            if Stamp::read(self.anchored.metadata()?)? != self.stamp
                || Stamp::read(root.member(name)?.metadata()?)? != self.stamp
            {
                return Err(changed());
            }
            Ok(())
        }

        fn digest(
            &self,
            algorithm: Algorithm,
            cancel: &AtomicBool,
            mut observe: impl FnMut(u64),
        ) -> io::Result<String> {
            check(cancel)?;
            if Stamp::read(self.anchored.metadata()?)? != self.stamp {
                return Err(changed());
            }
            // O_PATH proved regular type before acquiring a readable handle.
            // Access time is never changed; refusal is safer than fallback.
            let fds = nix::open(
                "/proc/self/fd",
                OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            if nix::fstatfs(&fds)?.f_type != nix::PROC_SUPER_MAGIC {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "cannot acquire a pinned regular-file descriptor",
                ));
            }
            let mut data: File = nix::openat(
                &fds,
                self.anchored.as_raw_fd().to_string(),
                OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOATIME,
                Mode::empty(),
            )?
            .into();
            if Stamp::read(data.metadata()?)? != self.stamp {
                return Err(changed());
            }
            let mut sha = Sha256::new();
            let mut b3 = blake3::Hasher::new();
            let mut left = self.stamp.bytes;
            let mut block = [0u8; BLOCK];
            while left > 0 {
                check(cancel)?;
                let capacity = left.min(BLOCK as u64) as usize;
                let read = data.read(&mut block[..capacity])?;
                if read == 0 {
                    return Err(changed());
                }
                match algorithm {
                    Algorithm::Sha256 => sha.update(&block[..read]),
                    Algorithm::Blake3 => {
                        b3.update(&block[..read]);
                    }
                }
                left -= read as u64;
                observe(self.stamp.bytes - left);
            }
            check(cancel)?;
            if data.read(&mut block[..1])? != 0 || Stamp::read(data.metadata()?)? != self.stamp {
                return Err(changed());
            }
            Ok(match algorithm {
                Algorithm::Sha256 => {
                    const HEX: &[u8] = b"0123456789abcdef";
                    let mut out = String::with_capacity(64);
                    for byte in sha.finalize() {
                        out.push(char::from(HEX[(byte >> 4) as usize]));
                        out.push(char::from(HEX[(byte & 15) as usize]));
                    }
                    out
                }
                Algorithm::Blake3 => b3.finalize().to_hex().to_string(),
            })
        }
    }

    pub(super) fn checksum_indexed(
        entry: &crate::scan::Entry,
        algorithm: Algorithm,
        cancel: &AtomicBool,
        observe: impl FnMut(u64),
    ) -> io::Result<IndexedChecksum> {
        check(cancel)?;
        let parent = entry
            .path
            .parent()
            .ok_or_else(|| invalid("choose an indexed regular file"))?;
        let name = entry
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("choose an exact UTF-8 indexed file name"))?;
        let root = Root::open(parent)?;
        let input = Input::open(&root, name)?;
        // Before issuing a readable descriptor or opening file contents, match
        // the ephemeral metadata stamp on the exact pinned O_PATH handle.
        // A stamp is not a historical content identity or cryptographic proof.
        if input.stamp.bytes != entry.bytes
            || !crate::file_preview::matches_scan_stamp(entry, &input.anchored.metadata()?)
        {
            return Err(invalid("current file metadata differs from the live scan"));
        }
        input.validate(&root, name)?;
        check(cancel)?;
        let digest = input.digest(algorithm, cancel, observe)?;
        input.validate(&root, name)?;
        if !crate::file_preview::matches_scan_stamp(entry, &input.anchored.metadata()?) {
            return Err(changed());
        }
        check(cancel)?;
        Ok(IndexedChecksum {
            algorithm,
            bytes: input.stamp.bytes,
            digest,
        })
    }

    pub(super) fn create(
        path: &Path,
        names: &[String],
        algorithm: Algorithm,
        cancel: &AtomicBool,
    ) -> io::Result<Manifest> {
        check(cancel)?;
        let root = Root::open(path)?;
        let mut size = 0u64;
        let mut inputs = Vec::with_capacity(names.len());
        for name in names {
            check(cancel)?;
            let file = Input::open(&root, name)?;
            size = size
                .checked_add(file.stamp.bytes)
                .filter(|n| *n <= MAX_TOTAL_BYTES)
                .ok_or_else(|| invalid("selected files exceed the 8 GiB checksum limit"))?;
            inputs.push(file);
        }
        let mut files = Vec::with_capacity(names.len());
        for (name, input) in names.iter().zip(&inputs) {
            input.validate(&root, name)?;
            files.push(Member {
                path: name.clone(),
                bytes: input.stamp.bytes,
                digest: input.digest(algorithm, cancel, |_| {})?,
            });
        }
        for (name, input) in names.iter().zip(&inputs) {
            check(cancel)?;
            input.validate(&root, name)?;
        }
        root.validate()?;
        check(cancel)?;
        Ok(Manifest {
            version: 1,
            algorithm,
            files,
        })
    }

    pub(super) fn review(path: &Path, manifest: Manifest, bytes: u64) -> io::Result<Review> {
        let root = Root::open(path)?;
        let approval = root.approval(&manifest)?;
        root.validate()?;
        Ok(Review {
            root: root.path.to_string_lossy().into_owned(),
            manifest,
            maximum_read_bytes: bytes,
            approval,
            member_content_read: false,
        })
    }

    pub(super) fn verify(
        path: &Path,
        manifest: Manifest,
        _bytes: u64,
        approval: &str,
        cancel: &AtomicBool,
    ) -> io::Result<Report> {
        check(cancel)?;
        let root = Root::open(path)?;
        if root.approval(&manifest)? != approval {
            return Err(invalid(
                "checksum manifest approval changed; review the exact document and root again",
            ));
        }
        let mut opened = Vec::with_capacity(manifest.files.len());
        let mut files = Vec::with_capacity(manifest.files.len());
        for member in &manifest.files {
            check(cancel)?;
            let input = match Input::open(&root, &member.path) {
                Ok(input) => input,
                Err(error) => {
                    // Do not silently attribute the root replacement to a file.
                    root.validate()?;
                    files.push(Checked {
                        path: member.path.clone(),
                        status: if error.kind() == io::ErrorKind::NotFound {
                            Status::Missing
                        } else {
                            Status::Unavailable
                        },
                    });
                    opened.push(None);
                    continue;
                }
            };
            let status = if input.stamp.bytes != member.bytes {
                Status::SizeMismatch
            } else {
                input.validate(&root, &member.path)?;
                match input.digest(manifest.algorithm, cancel, |_| {}) {
                    Ok(digest) if digest.eq_ignore_ascii_case(&member.digest) => Status::Match,
                    Ok(_) => Status::DigestMismatch,
                    Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                        Status::Unavailable
                    }
                    Err(error) => return Err(error),
                }
            };
            files.push(Checked {
                path: member.path.clone(),
                status,
            });
            opened.push(Some(input));
        }
        for (member, input) in manifest.files.iter().zip(&opened) {
            check(cancel)?;
            if let Some(input) = input {
                input.validate(&root, &member.path)?;
            }
        }
        root.validate()?;
        check(cancel)?;
        Ok(Report {
            matches: files.iter().all(|f| f.status == Status::Match),
            files,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn manifest(paths: &[&str]) -> Manifest {
        Manifest {
            version: 1,
            algorithm: Algorithm::Sha256,
            files: paths
                .iter()
                .map(|path| Member {
                    path: (*path).into(),
                    bytes: 3,
                    digest: "A".repeat(64),
                })
                .collect(),
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn indexed_checksum_exact_both_algorithms_without_atime_or_persistent_guard() {
        use std::{fs, os::unix::fs::MetadataExt, sync::atomic::Ordering, time::UNIX_EPOCH};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("گزارش.bin");
        fs::write(&file, b"abc").unwrap();
        let handle = fs::File::open(&file).unwrap();
        handle
            .set_times(fs::FileTimes::new().set_accessed(UNIX_EPOCH))
            .unwrap();
        let identity = |m: fs::Metadata| {
            (
                m.dev(),
                m.ino(),
                m.mode(),
                m.nlink(),
                m.len(),
                m.atime(),
                m.atime_nsec(),
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec(),
            )
        };
        let before = identity(handle.metadata().unwrap());
        let cancel = AtomicBool::new(false);
        let scan =
            crate::scan::scan(dir.path(), &crate::scan::ScanOptions::default(), &cancel).unwrap();
        let entry = scan.files.iter().find(|e| e.path == file).unwrap();
        assert!(indexed_checksum_available(entry));
        for (algorithm, digest) in [
            (
                Algorithm::Sha256,
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_owned(),
            ),
            (Algorithm::Blake3, blake3::hash(b"abc").to_hex().to_string()),
        ] {
            let mut observed = Vec::new();
            let result = checksum_indexed_with_progress(entry, algorithm, &cancel, |bytes| {
                observed.push(bytes)
            })
            .unwrap();
            assert_eq!(observed, vec![3]);
            assert_eq!(
                result,
                IndexedChecksum {
                    algorithm,
                    bytes: 3,
                    digest
                }
            );
            assert_eq!(identity(handle.metadata().unwrap()), before);
        }
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            checksum_indexed(entry, Algorithm::Sha256, &cancel)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        cancel.store(false, Ordering::Relaxed);
        let persisted: crate::scan::Entry =
            serde_json::from_value(serde_json::to_value(entry).unwrap()).unwrap();
        assert!(!indexed_checksum_available(&persisted));
        assert!(checksum_indexed(&persisted, Algorithm::Sha256, &cancel).is_err());
        let mut oversize = entry.clone();
        oversize.bytes = MAX_INDEXED_CHECKSUM_BYTES + 1;
        assert!(!indexed_checksum_available(&oversize));
        assert!(checksum_indexed(&oversize, Algorithm::Sha256, &cancel).is_err());
        assert_eq!(identity(handle.metadata().unwrap()), before);
        assert_eq!(fs::read(&file).unwrap(), b"abc");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn indexed_checksum_reports_monotone_bytes_and_stops_without_digest() {
        use std::{fs, sync::atomic::Ordering};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("large.bin");
        let payload = vec![0x5a; 1024 * 1024];
        fs::write(&file, &payload).unwrap();
        let cancel = AtomicBool::new(false);
        let scan =
            crate::scan::scan(dir.path(), &crate::scan::ScanOptions::default(), &cancel).unwrap();
        let entry = scan.files.iter().find(|e| e.path == file).unwrap();
        let mut counts = Vec::new();
        let report = checksum_indexed_with_progress(entry, Algorithm::Blake3, &cancel, |bytes| {
            counts.push(bytes)
        })
        .unwrap();
        assert!(!counts.is_empty());
        assert_eq!(counts.last(), Some(&entry.bytes));
        assert!(counts.iter().all(|b| *b > 0 && *b <= entry.bytes));
        assert!(counts.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(report.digest, blake3::hash(&payload).to_hex().to_string());

        let mut cancelled_counts = Vec::new();
        let error = checksum_indexed_with_progress(entry, Algorithm::Sha256, &cancel, |bytes| {
            cancelled_counts.push(bytes);
            cancel.store(true, Ordering::Relaxed);
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(cancelled_counts.len(), 1);
        assert!(cancelled_counts[0] <= entry.bytes);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn indexed_checksum_rejects_same_size_replacement_links_and_special_files() {
        use std::{fs, os::unix::fs::symlink, time::UNIX_EPOCH};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sample.bin");
        fs::write(&file, b"abc").unwrap();
        let cancel = AtomicBool::new(false);
        let scan =
            crate::scan::scan(dir.path(), &crate::scan::ScanOptions::default(), &cancel).unwrap();
        let entry = scan.files.iter().find(|e| e.path == file).unwrap();
        let modified = fs::metadata(&file).unwrap().modified().unwrap();
        let replacement = dir.path().join("replacement");
        fs::write(&replacement, b"xyz").unwrap();
        fs::File::open(&replacement)
            .unwrap()
            .set_times(
                fs::FileTimes::new()
                    .set_modified(modified)
                    .set_accessed(UNIX_EPOCH),
            )
            .unwrap();
        fs::rename(&replacement, &file).unwrap();
        assert_eq!(
            checksum_indexed(entry, Algorithm::Sha256, &cancel)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(fs::metadata(&file).unwrap().accessed().unwrap(), UNIX_EPOCH);
        let new_scan =
            crate::scan::scan(dir.path(), &crate::scan::ScanOptions::default(), &cancel).unwrap();
        let new_entry = new_scan.files.iter().find(|e| e.path == file).unwrap();
        let hard = dir.path().join("hard.bin");
        fs::hard_link(&file, &hard).unwrap();
        assert!(checksum_indexed(new_entry, Algorithm::Sha256, &cancel).is_err());
        fs::remove_file(&hard).unwrap();
        fs::remove_file(&file).unwrap();
        let outside = dir.path().join("outside");
        fs::write(&outside, b"abc").unwrap();
        symlink(&outside, &file).unwrap();
        assert!(checksum_indexed(new_entry, Algorithm::Sha256, &cancel).is_err());
        fs::remove_file(&file).unwrap();
        rustix::fs::mkfifoat(rustix::fs::CWD, &file, rustix::fs::Mode::RUSR).unwrap();
        assert!(checksum_indexed(new_entry, Algorithm::Sha256, &cancel).is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"abc");
    }

    #[test]
    fn manifest_format_rejects_unsafe_or_ambiguous_paths_before_io() {
        for path in [
            "",
            "/",
            "../secret",
            "a/../b",
            "a//b",
            "a/.",
            "./a",
            "a\\b",
            "C:secret",
            "a:stream",
            "a\n",
            "a\u{202e}.txt",
            "con.txt",
            "a./b",
            "a /b",
            "a?b",
            "COM¹.txt",
            "a／b",
        ] {
            let data = serde_json::to_vec(&manifest(&[path])).unwrap();
            assert!(Manifest::inspect(Cursor::new(data)).is_err(), "{path:?}");
        }
        for paths in [
            &["A", "a"][..],
            &["a", "a/b"][..],
            &["x", "x"][..],
            &["é.txt", "e\u{0301}.txt"][..],
            &[][..],
        ] {
            assert!(manifest(paths).validate().is_err());
        }
        let mut doc = manifest(&["نمونه/گزارش%۲۰۲۶.txt", "empty.txt"]);
        let valid = Manifest::inspect(Cursor::new(serde_json::to_vec(&doc).unwrap())).unwrap();
        assert_eq!(valid.files[0].path, doc.files[0].path);
        assert_eq!(valid.files[0].digest, "a".repeat(64));
        doc.files[1].bytes = MAX_TOTAL_BYTES;
        assert!(doc.validate().is_err());
        doc.files[1].bytes = 0;
        doc.files[1].digest = "not a digest".into();
        assert!(doc.validate().is_err());
        assert!(Manifest::inspect(std::io::repeat(b' ')).is_err());
        let mut invalid = serde_json::to_value(manifest(&["file"])).unwrap();
        invalid["command"] = "run something".into();
        assert!(Manifest::inspect(Cursor::new(serde_json::to_vec(&invalid).unwrap())).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn generation_and_reviewed_verification_preserve_source_and_access_time() {
        use std::{
            fs,
            fs::FileTimes,
            os::unix::fs::MetadataExt,
            time::{Duration, UNIX_EPOCH},
        };
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir(root.join("nested")).unwrap();
        let names = ["nested/گزارش.txt".to_owned(), "empty.txt".to_owned()];
        fs::write(root.join(&names[0]), b"abc").unwrap();
        fs::write(root.join(&names[1]), b"").unwrap();
        let old = UNIX_EPOCH + Duration::from_secs(978307200);
        for name in &names {
            fs::File::open(root.join(name))
                .unwrap()
                .set_times(FileTimes::new().set_accessed(old))
                .unwrap();
        }
        let metadata = |name: &String| {
            let m = fs::metadata(root.join(name)).unwrap();
            (
                m.dev(),
                m.ino(),
                m.mode(),
                m.size(),
                m.atime(),
                m.atime_nsec(),
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec(),
            )
        };
        let before: Vec<_> = names.iter().map(metadata).collect();
        let cancel = AtomicBool::new(false);
        for algo in [Algorithm::Sha256, Algorithm::Blake3] {
            let doc = create(&root, &names, algo, &cancel).unwrap();
            assert_eq!(doc.files[0].bytes, 3);
            assert_eq!(doc.files[1].bytes, 0);
            let expected = match algo {
                Algorithm::Sha256 => {
                    "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_owned()
                }
                Algorithm::Blake3 => blake3::hash(b"abc").to_hex().to_string(),
            };
            assert_eq!(doc.files[0].digest, expected);
            let review = review(&root, doc).unwrap();
            assert!(!review.member_content_read);
            assert_eq!(review.maximum_read_bytes, 3);
            let token = review.approval;
            let report = verify(&root, review.manifest, &token, &cancel).unwrap();
            assert!(report.matches);
            assert!(report.files.iter().all(|f| f.status == Status::Match));
        }
        assert_eq!(names.iter().map(metadata).collect::<Vec<_>>(), before);
        assert_eq!(fs::read(root.join(&names[0])).unwrap(), b"abc");
        assert_eq!(fs::read(root.join(&names[1])).unwrap(), b"");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mismatch_missing_link_fifo_and_stale_approval_are_distinct() {
        use rustix::fs::{self as nix, CWD, Mode};
        use std::{fs, os::unix::fs::symlink, sync::atomic::Ordering};
        let area = tempfile::tempdir().unwrap();
        let root = area.path().join("root");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("same-size.txt"), b"abc").unwrap();
        fs::write(root.join("changed-length.txt"), b"four").unwrap();
        fs::write(area.path().join("outside.txt"), b"abc").unwrap();
        symlink(area.path().join("outside.txt"), root.join("linked.txt")).unwrap();
        fs::hard_link(area.path().join("outside.txt"), root.join("hard.txt")).unwrap();
        nix::mkfifoat(CWD, root.join("fifo"), Mode::RUSR).unwrap();
        let cancel = AtomicBool::new(false);
        let misleading = area.path().join("path-\u{202e}");
        fs::create_dir(&misleading).unwrap();
        assert!(review(&misleading, manifest(&["file.txt"])).is_err());
        let names = [
            "same-size.txt",
            "changed-length.txt",
            "missing.txt",
            "linked.txt",
            "hard.txt",
            "fifo",
        ];
        let doc = manifest(&names);
        assert!(verify(&root, doc, "wrong", &cancel).is_err());
        let checked = review(&root, manifest(&names)).unwrap();
        let token = checked.approval;
        let result = verify(&root, checked.manifest, &token, &cancel).unwrap();
        assert!(!result.matches);
        assert_eq!(
            result
                .files
                .into_iter()
                .map(|f| f.status)
                .collect::<Vec<_>>(),
            vec![
                Status::DigestMismatch,
                Status::SizeMismatch,
                Status::Missing,
                Status::Unavailable,
                Status::Unavailable,
                Status::Unavailable,
            ]
        );
        for blocked in ["linked.txt", "hard.txt", "fifo", "missing.txt"] {
            assert!(create(&root, &[blocked.into()], Algorithm::Sha256, &cancel).is_err());
        }
        let doc = manifest(&["same-size.txt"]);
        let token = review(&root, manifest(&["same-size.txt"]))
            .unwrap()
            .approval;
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            verify(&root, doc, &token, &cancel).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        cancel.store(false, Ordering::Relaxed);
        // A new member changes the reviewed top-level directory identity stamp.
        fs::write(root.join("new.txt"), b"new").unwrap();
        assert!(verify(&root, manifest(&["same-size.txt"]), &token, &cancel).is_err());
        assert_eq!(fs::read(area.path().join("outside.txt")).unwrap(), b"abc");
    }
}
