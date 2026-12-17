//! Reviewed same-filesystem move of one regular file. Never copy-then-delete.
use std::{io, path::Path};

#[cfg(target_os = "linux")]
mod linux {
    use super::super::{FileStamp, invalid, is_move_receipt_component, selected_path};
    use rustix::fs::{
        CWD, FlockOperation, Mode, OFlags, RenameFlags, ResolveFlags, flock, fstatfs, openat2,
        renameat_with,
    };
    use serde_json::{Value, json};
    use std::{
        ffi::OsStr,
        fs::File,
        io,
        os::unix::fs::MetadataExt,
        path::{Path, PathBuf},
    };

    struct Parent {
        path: PathBuf,
        dir: File,
        key: (u64, u64),
    }

    impl Parent {
        fn reopen(path: &Path) -> io::Result<File> {
            Ok(openat2(
                CWD,
                path,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
                ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
            )?
            .into())
        }

        fn open(path: &Path) -> io::Result<Self> {
            let path = selected_path(path, true)?;
            reject_recovery_namespace(&path)?;
            let dir = Self::reopen(&path)?;
            let m = dir.metadata()?;
            if m.uid() != rustix::process::geteuid().as_raw() || m.mode() & 0o077 != 0 {
                return Err(invalid(
                    "move requires owner-only source and destination folders",
                ));
            }
            if !matches!(
                fstatfs(&dir)?.f_type as u32,
                0xef53 | 0x58465342 | 0x9123683e | 0x794c7630
            ) {
                return Err(invalid("move requires a supported local filesystem"));
            }
            Ok(Self {
                path,
                dir,
                key: (m.dev(), m.ino()),
            })
        }

        fn verify_name(&self) -> io::Result<()> {
            let m = Self::reopen(&self.path)?.metadata()?;
            if (m.dev(), m.ino()) != self.key
                || m.uid() != rustix::process::geteuid().as_raw()
                || m.mode() & 0o077 != 0
            {
                return Err(invalid("a selected folder changed; review again"));
            }
            Ok(())
        }

        fn entry(&self, name: &OsStr) -> io::Result<File> {
            Ok(openat2(
                &self.dir,
                name,
                OFlags::PATH | OFlags::CLOEXEC,
                Mode::empty(),
                ResolveFlags::BENEATH
                    | ResolveFlags::NO_SYMLINKS
                    | ResolveFlags::NO_MAGICLINKS
                    | ResolveFlags::NO_XDEV,
            )?
            .into())
        }

        fn require_missing(&self, name: &OsStr) -> io::Result<()> {
            match self.entry(name) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
                Ok(_) => Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "destination is occupied",
                )),
            }
        }
    }

    fn stamp(file: &File) -> io::Result<FileStamp> {
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.uid() != rustix::process::geteuid().as_raw() {
            return Err(invalid("move requires an owned regular file"));
        }
        FileStamp::read(&metadata)
    }

    fn reject_recovery_namespace(path: &Path) -> io::Result<()> {
        if path
            .components()
            .any(|part| is_move_receipt_component(part.as_os_str()))
        {
            return Err(invalid("move cannot use a private recovery directory"));
        }
        Ok(())
    }

    pub(super) fn run(
        source: &Path,
        destination: &Path,
        approve: Option<&str>,
    ) -> io::Result<Value> {
        let source = selected_path(source, true)?;
        reject_recovery_namespace(&source)?;
        let name = source
            .file_name()
            .ok_or_else(|| invalid("select one regular file"))?;
        let from = Parent::open(
            source
                .parent()
                .ok_or_else(|| invalid("select a source folder"))?,
        )?;
        let to = Parent::open(destination)?;
        if from.key == to.key {
            return Err(invalid("select a different destination folder"));
        }
        if from.key.0 != to.key.0 {
            return Err(invalid(
                "cross-filesystem move is unavailable; use verified Copy",
            ));
        }
        let target = to.path.join(name);
        let reviewed = stamp(&from.entry(name)?)?;
        to.require_missing(name)?;
        let mut hash = blake3::Hasher::new();
        hash.update(b"Pira explicit same-filesystem move v1");
        let identity = format!("{:?}{:?}{:?}", from.key, to.key, reviewed);
        for part in [
            source.as_os_str().as_encoded_bytes(),
            target.as_os_str().as_encoded_bytes(),
            identity.as_bytes(),
        ] {
            hash.update(&(part.len() as u64).to_le_bytes());
            hash.update(part);
        }
        let expected = hash.finalize().to_hex().to_string();
        let Some(approval) = approve else {
            return Ok(json!({
                "operation": "move", "state": "review", "source": source,
                "destination": target, "bytes": reviewed.length, "approval": expected
            }));
        };
        if approval != expected {
            return Err(invalid("move approval does not match the current review"));
        }

        // Serialize Pira operations on either directory; do not block indefinitely.
        for parent in [&from, &to] {
            flock(&parent.dir, FlockOperation::NonBlockingLockExclusive)
                .map_err(|_| invalid("a selected folder is busy; review again"))?;
            parent.verify_name()?;
        }
        if stamp(&from.entry(name)?)? != reviewed {
            return Err(invalid("source changed; review again"));
        }
        to.require_missing(name)?;
        // Linux refuses even a last-moment destination collision. A failed
        // rename never falls back to a different method.
        renameat_with(&from.dir, name, &to.dir, name, RenameFlags::NOREPLACE)?;
        let identity_confirmed = to
            .entry(name)
            .and_then(|file| stamp(&file))
            .is_ok_and(|after| {
                (after.device, after.inode, after.length, after.modified)
                    == (
                        reviewed.device,
                        reviewed.inode,
                        reviewed.length,
                        reviewed.modified,
                    )
            });
        let source_synced = from.dir.sync_all().is_ok();
        let destination_synced = to.dir.sync_all().is_ok();
        Ok(json!({
            "operation": "move", "state": "renamed", "source": source, "destination": target,
            "same_file_identity_confirmed": identity_confirmed,
            "both_directories_synced": source_synced && destination_synced,
        }))
    }
}

/// Refuses unsupported targets rather than quietly copying and deleting input.
pub fn move_file(
    source: &Path,
    destination: &Path,
    approval: Option<&str>,
) -> io::Result<serde_json::Value> {
    #[cfg(target_os = "linux")]
    {
        linux::run(source, destination, approval)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (source, destination, approval);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "reviewed same-filesystem move is currently available on Linux only",
        ))
    }
}

/// With explicit approval, persist an intent and move one bounded local file.
pub fn move_file_recorded(
    source: &Path,
    destination: &Path,
    approval: Option<&str>,
) -> io::Result<serde_json::Value> {
    #[cfg(target_os = "linux")]
    {
        crate::organize::move_receipt::review_or_move(source, destination, approval)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (source, destination, approval);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "recorded moves require Linux",
        ))
    }
}

/// Inspect a receipt without changing it; undo only with a fresh token.
pub fn move_receipt(
    from: &Path,
    to: &Path,
    receipt: &str,
    undo: Option<&str>,
) -> io::Result<serde_json::Value> {
    #[cfg(target_os = "linux")]
    {
        crate::organize::move_receipt::inspect(from, to, receipt, undo)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (from, to, receipt, undo);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "recorded moves require Linux",
        ))
    }
}
