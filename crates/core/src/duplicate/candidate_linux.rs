//! Confine duplicate discovery to ordinary files inside the selected Linux root.
//! A candidate is still not proof of equality or authorization to remove.
use rustix::fs::{self as nix, CWD, Mode, OFlags, ResolveFlags};
use std::{
    collections::HashSet,
    fs::{File, Metadata},
    io,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Component, Path, PathBuf},
    sync::atomic::AtomicBool,
};

type Identity = (u64, u64);
type Stamp = (Identity, u32, u64, (i64, i64), (i64, i64));

fn stamp(meta: &Metadata) -> Stamp {
    (
        (meta.dev(), meta.ino()),
        meta.mode(),
        meta.len(),
        (meta.ctime(), meta.ctime_nsec()),
        (meta.mtime(), meta.mtime_nsec()),
    )
}

fn open_root(path: &Path) -> io::Result<File> {
    Ok(nix::openat2(
        CWD,
        path,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
    )?
    .into())
}

pub(super) struct Scope {
    path: PathBuf,
    root: File,
    identity: Identity,
    seen: HashSet<Identity>,
}

impl Scope {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let path = std::path::absolute(path)?;
        if path.components().any(|part| part == Component::ParentDir) {
            return Err(io::Error::other(
                "duplicate scan needs an exact root without parent traversal",
            ));
        }
        let root = open_root(&path)?;
        // Restrict content reads to known regular local filesystems.
        if !matches!(
            nix::fstatfs(&root)?.f_type as u32,
            0xef53 | 0x58465342 | 0x9123683e | 0x794c7630 | 0x01021994 | 0xf2f52010
        ) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "duplicate content discovery needs a supported local Linux filesystem",
            ));
        }
        let identity = stamp(&root.metadata()?).0;
        Ok(Self {
            path,
            root,
            identity,
            seen: HashSet::new(),
        })
    }

    pub(super) fn check_root(&self) -> io::Result<()> {
        if stamp(&open_root(&self.path)?.metadata()?).0 != self.identity {
            return Err(io::Error::other(
                "the duplicate scan root no longer matches",
            ));
        }
        Ok(())
    }

    fn name(&self, relative: &Path) -> io::Result<File> {
        Ok(nix::openat2(
            &self.root,
            relative,
            OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH
                | ResolveFlags::NO_SYMLINKS
                | ResolveFlags::NO_MAGICLINKS
                | ResolveFlags::NO_XDEV,
        )?
        .into())
    }

    pub(super) fn hash(
        &mut self,
        path: &Path,
        expected: u64,
        cancel: &AtomicBool,
    ) -> io::Result<Option<String>> {
        let absolute = std::path::absolute(path)?;
        let relative = absolute
            .strip_prefix(&self.path)
            .map_err(|_| io::Error::other("file is outside the duplicate scan root"))?;
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(io::Error::other(
                "file is not an exact duplicate scan entry",
            ));
        }
        let handle = self.name(relative)?;
        let metadata = handle.metadata()?;
        if !metadata.is_file() || metadata.len() != expected {
            return Err(io::Error::other(
                "file no longer matches the scan size or type",
            ));
        }
        let before = stamp(&metadata);
        if self.seen.contains(&before.0) {
            // A second name of the same inode is not a second file.
            return Ok(None);
        }
        let mut file = File::from(nix::open(
            format!("/proc/self/fd/{}", handle.as_raw_fd()).as_str(),
            OFlags::RDONLY | OFlags::NOATIME | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        if stamp(&file.metadata()?) != before {
            return Err(io::Error::other("file changed before duplicate hashing"));
        }
        let hash = super::hash_contents(&mut file, expected, cancel)?;
        if stamp(&file.metadata()?) != before || stamp(&self.name(relative)?.metadata()?) != before
        {
            return Err(io::Error::other("file changed during duplicate hashing"));
        }
        self.seen.insert(before.0);
        Ok(Some(hash))
    }
}
