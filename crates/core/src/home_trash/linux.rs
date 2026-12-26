pub(crate) mod permanent;
use super::{Outcome, Review};
use rustix::fs::{
    AtFlags, CWD, FlockOperation, Mode, OFlags, RenameFlags, ResolveFlags, flock, fstatfs, openat2,
    renameat_with, unlinkat,
};
use std::{
    env,
    ffi::OsStr,
    fs::{File, Metadata},
    io::{self, Write},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    process::Command,
};

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

pub(crate) fn home_trash() -> io::Result<PathBuf> {
    let root = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|path| path.join(".local/share"))
        })
        .ok_or_else(|| invalid("Home Trash location is unavailable"))?;
    Ok(root.join("Trash"))
}

fn absolute(path: &Path) -> io::Result<()> {
    if !path.is_absolute()
        || path.as_os_str() != path.components().collect::<PathBuf>().as_os_str()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
    {
        return Err(invalid("select an absolute path without traversal"));
    }
    Ok(())
}

fn euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    mode: u32,
    uid: u32,
    gid: u32,
    len: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}
impl Stamp {
    fn read(file: &File) -> io::Result<Self> {
        let m = file.metadata()?;
        if !m.is_file() || m.nlink() != 1 || m.uid() != euid() {
            return Err(invalid(
                "Trash requires one owned regular file without other hard links",
            ));
        }
        Ok(Self {
            dev: m.dev(),
            ino: m.ino(),
            mode: m.mode(),
            uid: m.uid(),
            gid: m.gid(),
            len: m.len(),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
        })
    }
    fn indexed_identity(&self) -> crate::scan::IndexedIdentity {
        crate::scan::IndexedIdentity {
            dev: self.dev,
            ino: self.ino,
            size: self.len,
            mode: self.mode,
            mtime: self.mtime,
            ctime: self.ctime,
        }
    }

    fn after_move(&self, mut moved: Self) -> bool {
        // Linux updates ctime on rename. All other reviewed fields must match.
        moved.ctime = self.ctime;
        *self == moved
    }
}

fn key(m: &Metadata) -> (u64, u64) {
    (m.dev(), m.ino())
}

struct Dir {
    fd: File,
    path: PathBuf,
    key: (u64, u64),
    private: bool,
}
impl Dir {
    fn open(path: &Path, private: bool) -> io::Result<Self> {
        absolute(path)?;
        let fd = File::from(openat2(
            CWD,
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )?);
        let m = fd.metadata()?;
        let prohibited = if private { 0o077 } else { 0o022 };
        if m.uid() != euid() || m.mode() & prohibited != 0 {
            return Err(invalid(
                "Trash requires safe owned folders not writable by others",
            ));
        }
        if !matches!(
            fstatfs(&fd)?.f_type as u32,
            0xef53 | 0x58465342 | 0x9123683e | 0x794c7630
        ) {
            return Err(invalid("Trash requires a supported local filesystem"));
        }
        Ok(Self {
            fd,
            path: path.to_owned(),
            key: key(&m),
            private,
        })
    }
    fn verify(&self) -> io::Result<()> {
        if Self::open(&self.path, self.private)?.key != self.key {
            return Err(invalid("A selected folder changed; review again"));
        }
        Ok(())
    }
    fn entry(&self, leaf: &OsStr) -> io::Result<File> {
        Ok(openat2(
            &self.fd,
            leaf,
            OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH
                | ResolveFlags::NO_SYMLINKS
                | ResolveFlags::NO_MAGICLINKS
                | ResolveFlags::NO_XDEV,
        )?
        .into())
    }
    fn missing(&self, leaf: &OsStr) -> io::Result<bool> {
        // Any file or symlink occupies the name; never follow it.
        match rustix::fs::statat(&self.fd, leaf, AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => Ok(true),
            Err(error) => Err(error.into()),
            Ok(_) => Ok(false),
        }
    }
}

struct Checked {
    source: Dir,
    trash: Dir,
    files: Dir,
    info: Dir,
    stamp: Stamp,
    review: Review,
}

fn checked(path: &Path, trash: &Path) -> io::Result<Checked> {
    absolute(path)?;
    let leaf = path
        .file_name()
        .ok_or_else(|| invalid("select a regular file"))?;
    if path.starts_with(trash)
        || path.components().any(|p| {
            let name = p.as_os_str();
            name == crate::organize::RECOVERY_DIR
                || name == crate::cargo_cleanup::QUARANTINE_DIR
                || crate::transfer::is_move_receipt_component(name)
        })
    {
        return Err(invalid(
            "Trash cannot move files already in Trash or private recovery folders",
        ));
    }
    let source = Dir::open(
        path.parent()
            .ok_or_else(|| invalid("select a source folder"))?,
        false,
    )?;
    let stamp = Stamp::read(&source.entry(leaf)?)?;
    if stamp.mode & 0o022 != 0 {
        return Err(invalid("Trash refuses files writable by others"));
    }
    let trash = Dir::open(trash, true)?;
    let files = Dir::open(&trash.path.join("files"), true)?;
    let info = Dir::open(&trash.path.join("info"), true)?;
    if [source.key.0, trash.key.0, files.key.0, info.key.0]
        .into_iter()
        .any(|dev| dev != stamp.dev)
        || source.key == files.key
        || source.key == info.key
        || source.key == trash.key
        || trash.key == files.key
        || trash.key == info.key
        || files.key == info.key
    {
        return Err(invalid(
            "Only an existing same-filesystem Home Trash is supported",
        ));
    }
    let mut hash = blake3::Hasher::new();
    hash.update(b"Pira Home Trash confirmation v1");
    let identities = format!(
        "{:?}{:?}{:?}{:?}{stamp:?}",
        source.key, trash.key, files.key, info.key
    );
    for field in [
        path.as_os_str().as_bytes(),
        trash.path.as_os_str().as_bytes(),
        identities.as_bytes(),
    ] {
        hash.update(&(field.len() as u64).to_le_bytes());
        hash.update(field);
    }
    let review = Review {
        path: path.to_owned(),
        logical_bytes: stamp.len,
        token: hash.finalize().to_hex().to_string(),
    };
    Ok(Checked {
        source,
        trash,
        files,
        info,
        stamp,
        review,
    })
}

pub(super) fn review(path: &Path) -> io::Result<Review> {
    review_in(path, &home_trash()?)
}

pub(crate) fn review_in(path: &Path, trash: &Path) -> io::Result<Review> {
    Ok(checked(path, trash)?.review)
}

pub(super) fn review_indexed(entry: &crate::scan::Entry) -> io::Result<Review> {
    review_indexed_in(entry, &home_trash()?)
}

fn review_indexed_in(entry: &crate::scan::Entry, trash: &Path) -> io::Result<Review> {
    let checked = checked(&entry.path, trash)?;
    entry.require_indexed_identity(checked.stamp.indexed_identity())?;
    Ok(checked.review)
}

fn local_date() -> io::Result<String> {
    // Use the fixed system date executable, no PATH lookup, shell, or input paths.
    let output = Command::new("/usr/bin/date")
        .env("LC_ALL", "C")
        .arg("+%Y-%m-%dT%H:%M:%S")
        .output()?;
    let value = std::str::from_utf8(&output.stdout)
        .map_err(|_| invalid("Local timestamp unavailable"))?
        .trim();
    if !output.status.success()
        || value.len() != 19
        || !value.bytes().enumerate().all(|(idx, byte)| match idx {
            4 | 7 => byte == b'-',
            10 => byte == b'T',
            13 | 16 => byte == b':',
            _ => byte.is_ascii_digit(),
        })
    {
        return Err(invalid("Local timestamp unavailable"));
    }
    Ok(value.to_owned())
}

fn trashinfo(path: &Path, date: &str) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::new();
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            write!(&mut encoded, "%{byte:02X}").expect("writing to a String cannot fail");
        }
    }
    format!("[Trash Info]\nPath={encoded}\nDeletionDate={date}\n")
}

pub(super) fn apply(review: &Review, confirmation: &str) -> io::Result<Outcome> {
    apply_in(review, confirmation, &home_trash()?)
}

fn apply_in(review: &Review, confirmation: &str, trash: &Path) -> io::Result<Outcome> {
    apply_guarded_in(review, confirmation, trash, || Ok(()), || {})
}

pub(crate) fn apply_guarded_in(
    review: &Review,
    confirmation: &str,
    trash: &Path,
    guard: impl Fn() -> io::Result<()>,
    before_rename: impl Fn(),
) -> io::Result<Outcome> {
    if confirmation != review.confirmation_token() {
        return Err(invalid("Trash confirmation does not match the review"));
    }
    let current = checked(review.path(), trash)?;
    if current.review.token != review.token {
        return Err(invalid("The file or Trash changed; review again"));
    }
    for dir in [&current.source, &current.trash] {
        flock(&dir.fd, FlockOperation::NonBlockingLockExclusive).map_err(|_| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                "The selected folder or Trash is busy",
            )
        })?;
    }
    let leaf = review
        .path
        .file_name()
        .ok_or_else(|| invalid("No file was selected"))?;
    let date = local_date()?;
    let contents = trashinfo(review.path(), &date);
    for index in 0..128_u32 {
        let id = format!("pira-{}-{index}", &review.token[..24]);
        let meta = format!("{id}.trashinfo");
        let meta = OsStr::new(&meta);
        let target = OsStr::new(&id);
        if !current.files.missing(target)? {
            continue;
        }
        let mut metadata = match openat2(
            &current.info.fd,
            meta,
            OFlags::CLOEXEC | OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL,
            Mode::RUSR | Mode::WUSR,
            ResolveFlags::BENEATH
                | ResolveFlags::NO_SYMLINKS
                | ResolveFlags::NO_MAGICLINKS
                | ResolveFlags::NO_XDEV,
        ) {
            Ok(fd) => File::from(fd),
            Err(rustix::io::Errno::EXIST) => continue,
            Err(error) => return Err(error.into()),
        };
        let mut operation = || -> io::Result<Stamp> {
            metadata.write_all(contents.as_bytes())?;
            metadata.sync_all()?;
            current.info.fd.sync_all()?;
            let metadata_stamp = Stamp::read(&metadata)?;
            // For duplicate actions, revalidate live keeper bytes and identity
            // under the Trash transaction locks, before the final source check.
            guard()?;
            for dir in [
                &current.source,
                &current.trash,
                &current.files,
                &current.info,
            ] {
                dir.verify()?;
            }
            if Stamp::read(&current.source.entry(leaf)?)? != current.stamp
                || Stamp::read(&current.info.entry(meta)?)? != metadata_stamp
            {
                return Err(invalid("The file or Trash metadata changed; review again"));
            }
            before_rename();
            renameat_with(
                &current.source.fd,
                leaf,
                &current.files.fd,
                target,
                RenameFlags::NOREPLACE,
            )?;
            Ok(metadata_stamp)
        };
        let item = current.files.path.join(target);
        let metadata_stamp = match operation() {
            Ok(stamp) => stamp,
            Err(error) => {
                // Only undo our private reservation; do not touch the source or a destination payload.
                let same_reservation = current
                    .info
                    .entry(meta)
                    .and_then(|file| Ok(key(&file.metadata()?) == key(&metadata.metadata()?)))
                    .unwrap_or(false);
                if !same_reservation
                    || unlinkat(&current.info.fd, meta, AtFlags::empty()).is_err()
                    || current.info.fd.sync_all().is_err()
                {
                    return Ok(Outcome::NeedsAttention {
                        item,
                        reason: "Could not confirm cleanup of a Trash metadata reservation; the source was not moved",
                    });
                }
                return Err(error);
            }
        };
        // Linux has no compare-by-inode-and-rename. Detect last-instant races
        // and preserve both payload and metadata rather than moving them again.
        let identity = current
            .files
            .entry(target)
            .and_then(|file| Stamp::read(&file))
            .is_ok_and(|stamp| current.stamp.after_move(stamp));
        let original_absent = current.source.missing(leaf).unwrap_or(false);
        let metadata_valid = current
            .info
            .entry(meta)
            .and_then(|file| Stamp::read(&file))
            .is_ok_and(|stamp| stamp == metadata_stamp);
        let dirs_stable = [
            &current.source,
            &current.trash,
            &current.files,
            &current.info,
        ]
        .iter()
        .all(|dir| dir.verify().is_ok());
        // Try both syncs even if one fails.
        let source_synced = current.source.fd.sync_all().is_ok();
        let trash_synced = current.files.fd.sync_all().is_ok();
        if !(identity
            && original_absent
            && metadata_valid
            && dirs_stable
            && source_synced
            && trash_synced)
        {
            return Ok(Outcome::NeedsAttention {
                item,
                reason: if !identity {
                    "The Trash item does not match the reviewed file; do not retry or restore it automatically"
                } else {
                    "The rename succeeded but the Trash result could not be fully verified"
                },
            });
        }
        return Ok(Outcome::Trashed { item });
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "No unused Trash item name was available",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::Read,
        os::unix::{ffi::OsStringExt, fs::PermissionsExt},
    };

    struct Fixture {
        _area: tempfile::TempDir,
        source: PathBuf,
        trash: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            // The checkout volume supports rename; system /tmp may be tmpfs.
            let area = tempfile::tempdir_in(env::current_dir().unwrap()).unwrap();
            let source = area.path().join("source");
            let trash = area.path().join("Trash");
            for dir in [&source, &trash, &trash.join("files"), &trash.join("info")] {
                fs::create_dir(dir).unwrap();
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
            }
            Self {
                _area: area,
                source,
                trash,
            }
        }
        fn review(&self, file: &Path) -> Review {
            checked(file, &self.trash).unwrap().review
        }
        fn apply(&self, review: &Review) -> io::Result<Outcome> {
            apply_in(review, review.confirmation_token(), &self.trash)
        }
    }

    #[test]
    fn indexed_trash_refuses_replaced_or_rewritten_file_before_review() {
        let fixture = Fixture::new();
        let path = fixture.source.join("file");
        crate::scan::assert_indexed_review_guard(&path, |entry| {
            review_indexed_in(entry, &fixture.trash)
        });
        assert_eq!(
            fs::read_dir(fixture.trash.join("files")).unwrap().count(),
            0
        );
        assert_eq!(fs::read_dir(fixture.trash.join("info")).unwrap().count(), 0);
    }

    #[test]
    fn moves_large_sparse_file_and_writes_desktop_restorable_metadata() {
        let fixture = Fixture::new();
        let name = std::ffi::OsString::from_vec(b"large %\nslot\xff.bin".to_vec());
        let path = fixture.source.join(name);
        let file = File::create(&path).unwrap();
        let bytes = 640 * 1024 * 1024;
        file.set_len(bytes).unwrap();
        (&file).write_all(b"fixture").unwrap();
        let inode = file.metadata().unwrap().ino();
        let review = fixture.review(&path);
        assert_eq!(review.logical_bytes(), bytes);
        assert_eq!(fs::read_dir(fixture.trash.join("info")).unwrap().count(), 0);
        assert!(apply_in(&review, "wrong", &fixture.trash).is_err());
        let Outcome::Trashed { item } = fixture.apply(&review).unwrap() else {
            panic!("expected Trash success")
        };
        assert!(!path.exists());
        let mut saved = File::open(&item).unwrap();
        assert_eq!(saved.metadata().unwrap().len(), bytes);
        assert_eq!(saved.metadata().unwrap().ino(), inode);
        let mut first = [0; 7];
        saved.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"fixture");
        let info = fixture.trash.join("info").join(format!(
            "{}.trashinfo",
            item.file_name().unwrap().to_str().unwrap()
        ));
        let metadata = fs::read_to_string(info).unwrap();
        assert!(metadata.starts_with("[Trash Info]\nPath=/"));
        assert!(metadata.contains("/large%20%25%0Aslot%FF.bin\nDeletionDate="));
        assert_eq!(
            metadata.lines().nth(2).unwrap().len(),
            "DeletionDate=".len() + 19
        );
    }

    #[test]
    fn rejects_link_changed_source_and_changed_trash() {
        let fixture = Fixture::new();
        let path = fixture.source.join("file");
        fs::write(&path, b"old").unwrap();
        let link = fixture.source.join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(checked(&link, &fixture.trash).is_err());
        let hard = fixture.source.join("hard");
        fs::hard_link(&path, &hard).unwrap();
        assert!(checked(&path, &fixture.trash).is_err());
        fs::remove_file(hard).unwrap();
        let review = fixture.review(&path);
        let replacement = fixture.source.join("replacement");
        fs::write(&replacement, b"new").unwrap();
        fs::rename(&replacement, &path).unwrap();
        assert!(fixture.apply(&review).is_err());
        let review = fixture.review(&path);
        fs::rename(fixture.trash.join("info"), fixture.trash.join("old-info")).unwrap();
        let info = fixture.trash.join("info");
        fs::create_dir(&info).unwrap();
        fs::set_permissions(&info, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(fixture.apply(&review).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::read_dir(info).unwrap().count(), 0);
    }

    #[test]
    fn respects_source_folder_locks_and_never_replaces_existing_trash_items() {
        let fixture = Fixture::new();
        let path = fixture.source.join("file");
        fs::write(&path, b"payload").unwrap();
        let review = fixture.review(&path);
        let source = Dir::open(&fixture.source, false).unwrap();
        flock(&source.fd, FlockOperation::NonBlockingLockExclusive).unwrap();
        assert_eq!(
            fixture.apply(&review).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        drop(source);
        let id = format!("pira-{}-0", &review.token[..24]);
        let occupied = fixture.trash.join("files").join(&id);
        fs::write(&occupied, b"existing bytes").unwrap();
        let reserved = fixture
            .trash
            .join("info")
            .join(format!("pira-{}-1.trashinfo", &review.token[..24]));
        fs::write(&reserved, b"existing receipt").unwrap();
        let Outcome::Trashed { item } = fixture.apply(&review).unwrap() else {
            panic!("expected Trash success")
        };
        assert_ne!(item, occupied);
        assert!(item.ends_with(format!("pira-{}-2", &review.token[..24])));
        assert_eq!(fs::read(&occupied).unwrap(), b"existing bytes");
        assert_eq!(fs::read(&reserved).unwrap(), b"existing receipt");
        assert_eq!(fs::read(&item).unwrap(), b"payload");
    }

    #[test]
    fn a_last_instant_source_replacement_is_never_reported_as_success() {
        let fixture = Fixture::new();
        let path = fixture.source.join("file");
        let parked = fixture.source.join("parked-original");
        fs::write(&path, b"original").unwrap();
        let review = fixture.review(&path);
        let result = apply_guarded_in(
            &review,
            review.confirmation_token(),
            &fixture.trash,
            || Ok(()),
            || {
                fs::rename(&path, &parked).unwrap();
                fs::write(&path, b"replaced").unwrap();
            },
        )
        .unwrap();
        let Outcome::NeedsAttention { item, .. } = result else {
            panic!("must flag unverified rename")
        };
        assert_eq!(fs::read(&parked).unwrap(), b"original");
        assert_eq!(fs::read(&item).unwrap(), b"replaced");
        assert_eq!(fs::read_dir(fixture.trash.join("info")).unwrap().count(), 1);
    }
}
