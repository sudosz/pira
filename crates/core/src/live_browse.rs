//! An explicitly selected Linux directory, enumerated one level at a time.
use rustix::fs::{self, CWD, Dir, FileType, Mode, OFlags, ResolveFlags};
use std::{
    ffi::OsString,
    io,
    os::{fd::OwnedFd, unix::ffi::OsStringExt},
    path::{Component, Path, PathBuf},
};

pub const ROW_LIMIT: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Folder,
    File,
    Link,
    Other,
}

#[derive(Debug)]
pub struct Item {
    pub name: OsString,
    pub kind: Kind,
}

#[derive(Debug)]
pub struct Listing {
    pub items: Vec<Item>,
    pub limited: bool,
    // Only one continuation exists; dropping the listing closes its directory.
    pub continuation: Option<Cursor>,
}

#[derive(Debug)]
pub struct Cursor {
    relative: PathBuf,
    dir: Dir,
    stamp: fs::Stat,
    first: Item,
}

fn same_directory(a: &fs::Stat, b: &fs::Stat) -> bool {
    (
        a.st_dev,
        a.st_ino,
        a.st_mtime,
        a.st_mtime_nsec,
        a.st_ctime,
        a.st_ctime_nsec,
    ) == (
        b.st_dev,
        b.st_ino,
        b.st_mtime,
        b.st_mtime_nsec,
        b.st_ctime,
        b.st_ctime_nsec,
    )
}

fn next_item(dir: &mut Dir) -> io::Result<Option<Item>> {
    loop {
        let Some(entry) = dir.read() else {
            return Ok(None);
        };
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if name == b"." || name == b".." {
            continue;
        }
        return Ok(Some(Item {
            name: OsString::from_vec(name.to_vec()),
            kind: match entry.file_type() {
                FileType::Directory => Kind::Folder,
                FileType::RegularFile => Kind::File,
                FileType::Symlink => Kind::Link,
                _ => Kind::Other,
            },
        }));
    }
}

pub struct Root {
    handle: OwnedFd,
    path: PathBuf,
}

impl Root {
    pub fn open(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        Ok(Self {
            handle: open_root(path)?,
            path: path.to_owned(),
        })
    }

    fn recheck(&self) -> io::Result<()> {
        let current = fs::fstat(open_root(&self.path)?)?;
        let chosen = fs::fstat(&self.handle)?;
        if (current.st_dev, current.st_ino) != (chosen.st_dev, chosen.st_ino) {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        Ok(())
    }

    fn open_folder(&self, relative: &Path, flags: OFlags) -> io::Result<OwnedFd> {
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let target = if relative.as_os_str().is_empty() {
            Path::new(".")
        } else {
            relative
        };
        self.recheck()?;
        Ok(fs::openat2(
            &self.handle,
            target,
            flags | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH
                | ResolveFlags::NO_SYMLINKS
                | ResolveFlags::NO_MAGICLINKS
                | ResolveFlags::NO_XDEV,
        )?)
    }

    pub fn list(&self, relative: &Path) -> io::Result<Listing> {
        let folder = self.open_folder(
            relative,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOATIME,
        )?;
        let stamp = fs::fstat(&folder)?;
        self.page(relative.to_owned(), Dir::new(folder)?, stamp, None)
    }

    pub fn next_page(&self, cursor: Cursor) -> io::Result<Listing> {
        self.page(
            cursor.relative,
            cursor.dir,
            cursor.stamp,
            Some(cursor.first),
        )
    }

    fn check_page(&self, relative: &Path, dir: &Dir, stamp: &fs::Stat) -> io::Result<()> {
        let current = fs::fstat(self.open_folder(relative, OFlags::PATH)?)?;
        let held = fs::fstat(dir.fd()?)?;
        if !same_directory(stamp, &current) || !same_directory(stamp, &held) {
            // Reject observed directory changes rather than reusing a stale cursor.
            // This is not a snapshot of a concurrently changing filesystem.
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        Ok(())
    }

    fn page(
        &self,
        relative: PathBuf,
        mut dir: Dir,
        stamp: fs::Stat,
        first: Option<Item>,
    ) -> io::Result<Listing> {
        self.check_page(&relative, &dir, &stamp)?;
        let mut items = Vec::with_capacity(ROW_LIMIT);
        if let Some(item) = first {
            items.push(item);
        }
        while items.len() < ROW_LIMIT {
            let Some(item) = next_item(&mut dir)? else {
                break;
            };
            items.push(item);
        }
        // At most one additional name, retained on this exact open stream for
        // the next explicitly requested page; no cross-open seek cookies.
        let next = if items.len() == ROW_LIMIT {
            next_item(&mut dir)?
        } else {
            None
        };
        items.sort_unstable_by(|a, b| {
            (a.kind != Kind::Folder)
                .cmp(&(b.kind != Kind::Folder))
                .then_with(|| a.name.cmp(&b.name))
        });
        self.check_page(&relative, &dir, &stamp)?;
        let limited = next.is_some();
        let continuation = next.map(|first| Cursor {
            relative,
            dir,
            stamp,
            first,
        });
        Ok(Listing {
            items,
            limited,
            continuation,
        })
    }
}

fn open_root(path: &Path) -> io::Result<OwnedFd> {
    Ok(fs::openat2(
        CWD,
        path,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn immediate_listing_includes_empty_directories_and_never_follows_links() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        fs::create_dir(path.join("empty")).unwrap();
        fs::create_dir(path.join("inner")).unwrap();
        fs::write(path.join("inner/deep.txt"), b"fixture").unwrap();
        fs::write(path.join("کوییز.txt"), b"fixture").unwrap();
        symlink("inner", path.join("link")).unwrap();
        let root = Root::open(path).unwrap();
        let listing = root.list(Path::new("")).unwrap();
        assert_eq!(
            listing
                .items
                .iter()
                .map(|item| item.kind)
                .collect::<Vec<_>>(),
            [Kind::Folder, Kind::Folder, Kind::Link, Kind::File]
        );
        assert!(listing.items.iter().any(|item| item.name == "کوییز.txt"));
        assert!(!listing.limited);
        assert!(root.list(Path::new("empty")).unwrap().items.is_empty());
        assert_eq!(
            root.list(Path::new("inner")).unwrap().items[0].name,
            "deep.txt"
        );
        assert!(root.list(Path::new("link")).is_err());
        assert!(root.list(Path::new("../")).is_err());
        assert!(Root::open(&path.join("link")).is_err());
    }

    #[test]
    fn live_listing_sees_rename_without_rewriting_the_indexed_scan() {
        use crate::scan::{ScanOptions, scan};
        use std::sync::atomic::AtomicBool;

        let fixture = tempfile::tempdir().unwrap();
        let before = fixture.path().join("before.txt");
        let after = fixture.path().join("after.txt");
        let bytes = b"fixture";
        fs::write(&before, bytes).unwrap();

        let cancel = AtomicBool::new(false);
        let snapshot = scan(fixture.path(), &ScanOptions::default(), &cancel).unwrap();
        let root = Root::open(fixture.path()).unwrap();
        assert_eq!(
            root.list(Path::new("")).unwrap().items[0].name,
            "before.txt"
        );

        fs::rename(&before, &after).unwrap();
        let listed = root.list(Path::new("")).unwrap();
        assert_eq!(listed.items.len(), 1);
        assert_eq!(listed.items[0].name, "after.txt");
        assert_eq!(snapshot.files.len(), 1);
        assert!(snapshot.files[0].path.ends_with("before.txt"));

        let rescan = scan(fixture.path(), &ScanOptions::default(), &cancel).unwrap();
        assert_eq!(rescan.files.len(), 1);
        assert!(rescan.files[0].path.ends_with("after.txt"));
        assert_eq!(fs::read(after).unwrap(), bytes);
    }

    #[test]
    fn listing_is_bounded_and_anchored_to_the_chosen_directory() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("selected");
        fs::create_dir(&path).unwrap();
        for index in 0..=ROW_LIMIT {
            fs::write(path.join(index.to_string()), []).unwrap();
        }
        let root = Root::open(&path).unwrap();
        let atime = fs::metadata(&path).unwrap().accessed().unwrap();
        let mut listing = root.list(Path::new("")).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().accessed().unwrap(), atime);
        assert!(listing.limited);
        assert_eq!(listing.items.len(), ROW_LIMIT);
        let mut names = listing
            .items
            .into_iter()
            .map(|item| item.name)
            .collect::<std::collections::BTreeSet<_>>();
        let next = root
            .next_page(listing.continuation.take().unwrap())
            .unwrap();
        assert_eq!(next.items.len(), 1);
        assert!(!next.limited && next.continuation.is_none());
        assert!(names.insert(next.items.into_iter().next().unwrap().name));
        assert_eq!(names.len(), ROW_LIMIT + 1);
        assert_eq!(fs::metadata(&path).unwrap().accessed().unwrap(), atime);
        let cursor = root.list(Path::new("")).unwrap().continuation.unwrap();
        fs::write(path.join("new entry"), []).unwrap();
        assert!(root.next_page(cursor).is_err());
        let cursor = root.list(Path::new("")).unwrap().continuation.unwrap();
        fs::rename(&path, temp.path().join("original")).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("replacement"), []).unwrap();
        assert!(root.list(Path::new("")).is_err());
        assert!(root.next_page(cursor).is_err());
    }

    #[test]
    fn next_page_rejects_replaced_child_directory() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("child");
        fs::create_dir(&path).unwrap();
        for index in 0..=ROW_LIMIT {
            fs::write(path.join(index.to_string()), []).unwrap();
        }
        let root = Root::open(temp.path()).unwrap();
        let cursor = root.list(Path::new("child")).unwrap().continuation.unwrap();
        fs::rename(&path, temp.path().join("old")).unwrap();
        fs::create_dir(path).unwrap();
        assert!(root.next_page(cursor).is_err());
    }
}
