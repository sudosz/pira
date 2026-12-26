//! Keep the reviewed destination parent and exclusively created target open
//! for the entire restore. Restic receives a procfs descriptor path, never a
//! mutable user pathname; a replaced name cannot redirect its writes.
use super::{BackupFailure, invalid};
use rustix::fs::{
    AtFlags, CWD, Mode, OFlags, RenameFlags, ResolveFlags, openat2, renameat_with, statat,
};
use std::{
    fs::{self, File, Metadata},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, PermissionsExt},
    },
    path::{Component, Path, PathBuf},
};

fn directory(path: &Path) -> io::Result<File> {
    Ok(File::from(openat2(
        CWD,
        path,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
    )?))
}

fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

fn proc_path(file: &File) -> PathBuf {
    PathBuf::from(format!(
        "/proc/{}/fd/{}",
        std::process::id(),
        file.as_raw_fd()
    ))
}

fn owned_parent(path: &Path) -> io::Result<File> {
    let owner = rustix::process::geteuid().as_raw();
    let parent = directory(path)?;
    let metadata = parent.metadata()?;
    if metadata.uid() != owner || metadata.mode() & 0o022 != 0 {
        return Err(invalid(
            "restore requires an owned parent folder not writable by others",
        ));
    }
    // Root-owned sticky system temporary directories are acceptable as
    // ancestors, but arbitrary third-party owned or shared directories are not.
    for ancestor in path.ancestors().skip(1) {
        let metadata = directory(ancestor)?.metadata()?;
        if (metadata.uid() != 0 && metadata.uid() != owner)
            || (metadata.mode() & 0o022 != 0 && metadata.mode() & 0o1000 == 0)
        {
            return Err(invalid(
                "restore refuses a linked or untrusted destination ancestor",
            ));
        }
    }
    Ok(parent)
}

pub(super) struct Destination {
    target: PathBuf,
    parent: File,
}

impl Destination {
    pub(super) fn review(path: &Path) -> io::Result<Self> {
        if path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
        {
            return Err(invalid(
                "restore requires a destination without parent traversal",
            ));
        }
        let target = std::path::absolute(path)?;
        if target.file_name().is_none() {
            return Err(invalid("invalid restore destination"));
        }
        let parent = owned_parent(
            target
                .parent()
                .ok_or_else(|| invalid("invalid destination"))?,
        )?;
        let review = Self { target, parent };
        review.require_missing()?;
        Ok(review)
    }

    pub(super) fn path(&self) -> &Path {
        &self.target
    }

    fn leaf(&self) -> &std::ffi::OsStr {
        self.target
            .file_name()
            .expect("reviewed destination has a filename")
    }

    fn verify_parent(&self) -> io::Result<()> {
        let current = owned_parent(self.target.parent().expect("reviewed parent"))?;
        if identity(&current.metadata()?) != identity(&self.parent.metadata()?) {
            return Err(invalid("reviewed restore parent changed; review again"));
        }
        Ok(())
    }

    fn require_missing(&self) -> io::Result<()> {
        match statat(&self.parent, self.leaf(), AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => Ok(()),
            Err(error) => Err(error.into()),
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "restore destination must not already exist",
            )),
        }
    }

    fn open_child(&self, name: &std::ffi::OsStr) -> io::Result<File> {
        Ok(File::from(openat2(
            &self.parent,
            name,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH
                | ResolveFlags::NO_SYMLINKS
                | ResolveFlags::NO_MAGICLINKS
                | ResolveFlags::NO_XDEV,
        )?))
    }

    pub(super) fn create(self) -> io::Result<CreatedDestination> {
        self.verify_parent()?;
        self.require_missing()?;
        // Create a private unpredictable sibling and pin it *before* publishing
        // the reviewed name. There is no open-by-final-name gap after mkdir.
        // On any later failure retain the empty staging directory instead of
        // recursively removing a name that another process might have changed.
        let staging = tempfile::Builder::new()
            .prefix(".pira-restore-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(proc_path(&self.parent))?
            .keep();
        let result = (|| {
            let name = staging
                .file_name()
                .ok_or_else(|| invalid("invalid staging name"))?;
            let directory = self.open_child(name)?;
            let metadata = directory.metadata()?;
            if metadata.uid() != rustix::process::geteuid().as_raw()
                || metadata.mode() & 0o077 != 0
                || fs::read_dir(proc_path(&directory))?.next().is_some()
            {
                return Err(invalid("the newly created restore target changed"));
            }
            self.verify_parent()?;
            if identity(&self.open_child(name)?.metadata()?) != identity(&metadata) {
                return Err(invalid("restore staging folder changed"));
            }
            renameat_with(
                &self.parent,
                name,
                &self.parent,
                self.leaf(),
                RenameFlags::NOREPLACE,
            )?;
            let created = CreatedDestination {
                review: self,
                directory,
            };
            created.verify()?;
            Ok(created)
        })();
        result.map_err(|error: io::Error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                error
            } else {
                io::Error::other(BackupFailure::UnverifiedRestore)
            }
        })
    }
}

pub(super) struct CreatedDestination {
    review: Destination,
    directory: File,
}

impl CreatedDestination {
    pub(super) fn process_path(&self) -> PathBuf {
        // Restic's directory check uses Lstat, including in v0.17.3.
        // The bare procfs FD path is a symlink; the terminal "/." resolves
        // the pinned directory without dereferencing to a mutable pathname.
        proc_path(&self.directory).join(".")
    }

    pub(super) fn path(&self) -> &Path {
        self.review.path()
    }

    pub(super) fn verify(&self) -> io::Result<()> {
        self.review.verify_parent()?;
        if identity(&self.review.open_child(self.review.leaf())?.metadata()?)
            != identity(&self.directory.metadata()?)
        {
            return Err(invalid("the restore destination changed"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn refuses_linked_ancestor_and_parent_replacement_before_creation() {
        let area = tempfile::tempdir().unwrap();
        let root = area.path().canonicalize().unwrap();
        let ancestor = root.join("ancestor");
        let parent = ancestor.join("parent");
        fs::create_dir_all(&parent).unwrap();
        let outside = root.join("outside");
        fs::create_dir_all(outside.join("parent")).unwrap();
        let reviewed = Destination::review(&parent.join("restored")).unwrap();
        fs::rename(&ancestor, root.join("displaced")).unwrap();
        symlink(&outside, &ancestor).unwrap();
        assert!(Destination::review(&parent.join("restored")).is_err());
        assert!(reviewed.create().is_err());
        assert!(!outside.join("parent/restored").exists());
        assert!(!root.join("displaced/parent/restored").exists());

        fs::remove_file(&ancestor).unwrap();
        fs::create_dir_all(&parent).unwrap();
        let reviewed = Destination::review(&parent.join("restored")).unwrap();
        fs::rename(&parent, ancestor.join("old-parent")).unwrap();
        fs::create_dir(&parent).unwrap();
        assert!(reviewed.create().is_err());
        assert!(!parent.join("restored").exists());
        assert!(!ancestor.join("old-parent/restored").exists());
    }

    #[test]
    fn destination_is_exclusive_and_pinned_after_creation() {
        let area = tempfile::tempdir().unwrap();
        let root = area.path().canonicalize().unwrap();
        let target = root.join("restored");
        let reviewed = Destination::review(&target).unwrap();
        fs::write(&target, b"existing").unwrap();
        assert_eq!(
            reviewed.create().err().unwrap().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&target).unwrap(), b"existing");

        fs::remove_file(&target).unwrap();
        let created = Destination::review(&target).unwrap().create().unwrap();
        let process_path = created.process_path();
        // Preserve the actual terminal component: pathname equality alone
        // normalizes "." away and would miss the Restic Lstat regression.
        use std::os::unix::ffi::OsStrExt;
        assert!(process_path.as_os_str().as_bytes().ends_with(b"/."));
        assert!(
            fs::symlink_metadata(proc_path(&created.directory))
                .unwrap()
                .is_symlink()
        );
        let provider_metadata = fs::symlink_metadata(&process_path).unwrap();
        assert!(provider_metadata.is_dir());
        assert_eq!(
            identity(&provider_metadata),
            identity(&created.directory.metadata().unwrap())
        );
        let displaced = root.join("displaced");
        fs::rename(&target, &displaced).unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(target.join("keep"), b"existing").unwrap();
        fs::write(created.process_path().join("synthetic"), b"pinned").unwrap();
        assert_eq!(fs::read(displaced.join("synthetic")).unwrap(), b"pinned");
        assert!(!target.join("synthetic").exists());
        assert_eq!(fs::read(target.join("keep")).unwrap(), b"existing");
        assert!(created.verify().is_err());
    }
}
