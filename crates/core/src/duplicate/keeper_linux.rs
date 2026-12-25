//! Explicit, bounded byte review of live regular-file descriptors below one root.
use super::KeeperReview;
use rustix::fs::{self as nix, CWD, Mode, OFlags, ResolveFlags};
use std::{
    collections::{BTreeSet, HashSet},
    fs::{File, Metadata},
    io::{self, Read},
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const BLOCK: usize = 64 * 1024;
const MAX_FILES: usize = 8;
const MAX_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    bytes: u64,
    mode: u32,
    uid: u32,
    links: u64,
    changed: (i64, i64),
    modified: (i64, i64),
}

impl From<Metadata> for Stamp {
    fn from(meta: Metadata) -> Self {
        Self {
            dev: meta.dev(),
            ino: meta.ino(),
            bytes: meta.len(),
            mode: meta.mode(),
            uid: meta.uid(),
            links: meta.nlink(),
            changed: (meta.ctime(), meta.ctime_nsec()),
            modified: (meta.mtime(), meta.mtime_nsec()),
        }
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn changed(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn checkpoint(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "keeper review cancelled",
        ))
    } else {
        Ok(())
    }
}

fn open_root(root: &Path) -> io::Result<File> {
    Ok(File::from(nix::openat2(
        CWD,
        root,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
    )?))
}

fn open_name(root: &File, name: &Path) -> io::Result<File> {
    Ok(File::from(nix::openat2(
        root,
        name,
        OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH
            | ResolveFlags::NO_SYMLINKS
            | ResolveFlags::NO_MAGICLINKS
            | ResolveFlags::NO_XDEV,
    )?))
}

struct Opened<'a> {
    name: &'a Path,
    file: File,
    stamp: Stamp,
}

fn open_file<'a>(root: &File, name: &'a Path) -> io::Result<Opened<'a>> {
    // O_PATH never opens a device or blocks on a FIFO. Pin and verify the
    // inode before acquiring any readable handle, without reopening its name.
    let anchored = open_name(root, name)?;
    let metadata = anchored.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(invalid("choose only regular, singly linked files"));
    }
    if metadata.len() == 0 || metadata.len() > MAX_BYTES {
        return Err(invalid(
            "choose non-empty files no larger than 128 MiB each",
        ));
    }
    let stamp = Stamp::from(metadata);
    let proc_fd = PathBuf::from(format!("/proc/self/fd/{}", anchored.as_raw_fd()));
    let file = File::from(
        nix::open(
            proc_fd,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOATIME,
            Mode::empty(),
        )
        .map_err(|error| {
            if error == rustix::io::Errno::PERM {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "cannot read without updating access time; use files you own",
                )
            } else {
                error.into()
            }
        })?,
    );
    if Stamp::from(file.metadata()?) != stamp {
        return Err(changed("file identity or metadata changed while opening"));
    }
    Ok(Opened { name, file, stamp })
}

fn check_root(path: &Path, expected: (u64, u64)) -> io::Result<()> {
    let meta = open_root(path)?.metadata()?;
    if (meta.dev(), meta.ino()) != expected {
        return Err(changed("the selected root changed during keeper review"));
    }
    Ok(())
}

pub(super) fn review(
    root: &Path,
    keeper: &Path,
    candidates: &[PathBuf],
    expected_hash: &str,
    cancel: &AtomicBool,
) -> io::Result<KeeperReview> {
    review_with(root, keeper, candidates, expected_hash, cancel, || ())
}

fn review_with(
    root: &Path,
    keeper: &Path,
    candidates: &[PathBuf],
    expected_hash: &str,
    cancel: &AtomicBool,
    after_chunk: impl FnMut(),
) -> io::Result<KeeperReview> {
    review_with_identity(root, keeper, candidates, expected_hash, cancel, after_chunk)
        .map(|(report, _)| report)
}

pub(super) fn review_with_identity(
    root: &Path,
    keeper: &Path,
    candidates: &[PathBuf],
    expected_hash: &str,
    cancel: &AtomicBool,
    mut after_chunk: impl FnMut(),
) -> io::Result<(KeeperReview, String)> {
    checkpoint(cancel)?;
    if candidates.is_empty() || candidates.len() >= MAX_FILES {
        return Err(invalid("choose one keeper and 1–7 candidate files"));
    }
    if expected_hash.len() != 64
        || !expected_hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(invalid(
            "use the group's lowercase 64-character BLAKE3 hash",
        ));
    }
    let path = std::path::absolute(root)?;
    if path.to_str().is_none() || path.components().any(|c| c == Component::ParentDir) {
        return Err(invalid("use an exact UTF-8 root without parent traversal"));
    }
    let root = open_root(&path)?;
    // Only supported local filesystems; files below this root cannot cross
    // onto another mount, including a bind mount within the same volume.
    if !matches!(
        nix::fstatfs(&root)?.f_type as u32,
        0xef53 | 0x58465342 | 0x9123683e | 0x794c7630 | 0x01021994
    ) {
        return Err(invalid(
            "keeper review requires a supported local Linux filesystem",
        ));
    }
    let root_stamp = root.metadata()?;
    let root_id = (root_stamp.dev(), root_stamp.ino());
    let mut names = BTreeSet::new();
    let mut identities = HashSet::new();
    let mut files = Vec::with_capacity(candidates.len() + 1);
    for name in std::iter::once(keeper).chain(candidates.iter().map(PathBuf::as_path)) {
        checkpoint(cancel)?;
        if name.as_os_str().is_empty()
            || name.to_str().is_none()
            || !name.components().all(|c| matches!(c, Component::Normal(_)))
            || !names.insert(name)
        {
            return Err(invalid(
                "choose distinct exact relative UTF-8 file paths without traversal",
            ));
        }
        let entry = open_file(&root, name)?;
        if !identities.insert((entry.stamp.dev, entry.stamp.ino)) {
            return Err(invalid("multiple selected names refer to the same file"));
        }
        if files
            .first()
            .is_some_and(|f: &Opened<'_>| f.stamp.bytes != entry.stamp.bytes)
        {
            return Err(changed(
                "a selected file has a different length; no keeper review was verified",
            ));
        }
        files.push(entry);
    }

    let (keep, copies) = files.split_first_mut().expect("keeper is always present");
    let bytes = keep.stamp.bytes;
    let mut remaining = bytes;
    let mut reference = vec![0; BLOCK];
    let mut comparison = vec![0; BLOCK];
    let mut hash = blake3::Hasher::new();
    while remaining > 0 {
        checkpoint(cancel)?;
        let chunk = remaining.min(BLOCK as u64) as usize;
        keep.file.read_exact(&mut reference[..chunk])?;
        hash.update(&reference[..chunk]);
        for copy in &mut *copies {
            checkpoint(cancel)?;
            copy.file.read_exact(&mut comparison[..chunk])?;
            if reference[..chunk] != comparison[..chunk] {
                return Err(changed(
                    "a selected file has different bytes; no keeper review was verified",
                ));
            }
        }
        remaining -= chunk as u64;
        after_chunk();
    }
    checkpoint(cancel)?;
    if hash.finalize().to_hex().as_str() != expected_hash {
        return Err(changed(
            "the current bytes do not match the original candidate-group hash",
        ));
    }

    check_root(&path, root_id)?;
    for file in &mut files {
        checkpoint(cancel)?;
        // Even matching bytes are not published if a file became longer or
        // its live path or inode metadata changed while being examined.
        if file.file.read(&mut comparison[..1])? != 0
            || Stamp::from(open_name(&root, file.name)?.metadata()?) != file.stamp
            || Stamp::from(file.file.metadata()?) != file.stamp
        {
            return Err(changed(
                "a selected name or file changed during keeper review",
            ));
        }
    }
    check_root(&path, root_id)?;
    // Check all still-open descriptors after checking the live namespace.
    for file in &files {
        if Stamp::from(file.file.metadata()?) != file.stamp {
            return Err(changed(
                "a selected file changed during final keeper review",
            ));
        }
    }
    checkpoint(cancel)?;
    // Bind the exact root and the metadata of every still-verified live inode.
    // A byte-identical replacement is not the same reviewed file.
    let identity = format!(
        "{root_id:?}{:?}",
        files.iter().map(|f| &f.stamp).collect::<Vec<_>>()
    );
    let identity = blake3::hash(identity.as_bytes()).to_hex().to_string();
    Ok((
        KeeperReview {
            state: "review_only",
            root: path,
            keeper: keeper.to_owned(),
            byte_equal_to_keeper: candidates.to_vec(),
            bytes_per_file: bytes,
            candidate_group_hash: expected_hash.to_owned(),
            removal_authorized: false,
        },
        identity,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::{self, FileTimes, OpenOptions},
        os::unix::fs::symlink,
        time::{Duration, SystemTime},
    };

    fn fixture(bytes: &[u8]) -> tempfile::TempDir {
        let fixture = tempfile::tempdir().unwrap();
        fs::create_dir(fixture.path().join("sub")).unwrap();
        fs::write(fixture.path().join("قرار.txt"), bytes).unwrap();
        fs::write(fixture.path().join("sub/duplicate.txt"), bytes).unwrap();
        fixture
    }

    fn keeper() -> &'static Path {
        Path::new("قرار.txt")
    }
    fn candidates() -> [PathBuf; 1] {
        [PathBuf::from("sub/duplicate.txt")]
    }
    fn hash(bytes: &[u8]) -> String {
        blake3::hash(bytes).to_hex().to_string()
    }

    #[test]
    fn exact_stream_review_writes_no_files_or_atime() {
        let bytes = vec![0xf8; 2 * BLOCK + 17];
        let area = fixture(&bytes);
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let paths = [
            area.path().join(keeper()),
            area.path().join(&candidates()[0]),
        ];
        for file in &paths {
            OpenOptions::new()
                .write(true)
                .open(file)
                .unwrap()
                .set_times(FileTimes::new().set_accessed(time).set_modified(time))
                .unwrap();
        }
        let stamps = paths
            .each_ref()
            .map(|p| Stamp::from(fs::metadata(p).unwrap()));
        let report = review(
            area.path(),
            keeper(),
            &candidates(),
            &hash(&bytes),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(report.state, "review_only");
        assert_eq!(report.keeper, keeper());
        assert_eq!(report.byte_equal_to_keeper, candidates());
        assert_eq!(report.bytes_per_file, bytes.len() as u64);
        assert!(!report.removal_authorized);
        for (file, before) in paths.iter().zip(stamps) {
            let meta = fs::metadata(file).unwrap();
            assert_eq!(meta.accessed().unwrap(), time);
            assert_eq!(Stamp::from(meta), before);
            assert_eq!(fs::read(file).unwrap(), bytes);
        }
        assert_eq!(fs::read_dir(area.path()).unwrap().count(), 2);

        // Verification describes only the live checked moment, not future state.
        fs::write(&paths[1], vec![0; bytes.len()]).unwrap();
        assert!(
            review(
                area.path(),
                keeper(),
                &candidates(),
                &hash(&bytes),
                &AtomicBool::new(false)
            )
            .is_err()
        );
    }

    #[test]
    fn distinct_bytes_even_at_end_of_equal_length_and_stale_group_are_refused() {
        let mut bytes = vec![0; 2 * BLOCK + 1];
        let original_hash = hash(&bytes);
        let area = fixture(&bytes);
        *bytes.last_mut().unwrap() = 1;
        fs::write(area.path().join(&candidates()[0]), &bytes).unwrap();
        let run = || {
            review(
                area.path(),
                keeper(),
                &candidates(),
                &original_hash,
                &AtomicBool::new(false),
            )
        };
        assert!(run().unwrap_err().to_string().contains("different bytes"));
        fs::write(area.path().join(keeper()), &bytes).unwrap();
        assert!(
            run()
                .unwrap_err()
                .to_string()
                .contains("original candidate-group hash")
        );
    }

    #[test]
    fn symlinks_fifo_linked_files_outside_and_size_bounds_are_refused() {
        let area = fixture(b"abc");
        let root = area.path();
        let outside = tempfile::NamedTempFile::new().unwrap();
        symlink(outside.path(), root.join("link")).unwrap();
        symlink(root.join("sub"), root.join("alias")).unwrap();
        nix::mkfifoat(CWD, root.join("fifo"), Mode::RUSR).unwrap();
        fs::hard_link(root.join(&candidates()[0]), root.join("hard")).unwrap();
        File::create(root.join("huge"))
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        let flag = AtomicBool::new(false);
        let expected = hash(b"abc");
        for name in [
            "link",
            "alias/duplicate.txt",
            "fifo",
            "hard",
            "huge",
            "../outside",
            "/dev/null",
            "قرار.txt",
        ] {
            assert!(
                review(root, keeper(), &[PathBuf::from(name)], &expected, &flag).is_err(),
                "{name}"
            );
        }
        assert!(
            review(
                root,
                keeper(),
                &vec![PathBuf::from("unused"); 8],
                &expected,
                &flag
            )
            .is_err()
        );
        let parent = tempfile::tempdir().unwrap();
        let link = parent.path().join("alias");
        symlink(root, &link).unwrap();
        assert!(review(&link, keeper(), &candidates(), &expected, &flag).is_err());
    }

    #[test]
    fn interrupted_stream_and_late_identity_replacement_publish_no_result() {
        let bytes = vec![3; BLOCK + 41];
        let expected = hash(&bytes);
        let area = fixture(&bytes);
        let path = area.path();
        let flag = AtomicBool::new(false);
        let error = review_with(path, keeper(), &candidates(), &expected, &flag, || {
            flag.store(true, Ordering::Relaxed);
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        flag.store(false, Ordering::Relaxed);
        let mut chunks = 0;
        let error = review_with(path, keeper(), &candidates(), &expected, &flag, || {
            chunks += 1;
            if chunks == 2 {
                let copy = path.join(&candidates()[0]);
                fs::rename(&copy, path.join("old-copy")).unwrap();
                fs::write(copy, &bytes).unwrap();
            }
        })
        .unwrap_err();
        assert!(error.to_string().contains("changed during keeper review"));
    }

    #[test]
    fn metadata_only_change_after_read_is_not_a_verified_result() {
        let area = fixture(b"exact-content");
        let root = area.path();
        let file = root.join(&candidates()[0]);
        let err = review_with(
            root,
            keeper(),
            &candidates(),
            &hash(b"exact-content"),
            &AtomicBool::new(false),
            || {
                let future = SystemTime::UNIX_EPOCH + Duration::from_secs(123);
                OpenOptions::new()
                    .write(true)
                    .open(&file)
                    .unwrap()
                    .set_times(FileTimes::new().set_modified(future))
                    .unwrap();
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("changed during keeper review"));
    }
}
