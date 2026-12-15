//! Reversible, opt-in quarantine of one Cargo debug dep-info file on Linux.
use serde_json::Value;
use std::{io, path::Path};

pub(crate) const QUARANTINE_DIR: &str = ".pira-quarantine";

pub fn quarantine(root: &Path, name: &str, approval: Option<&str>) -> io::Result<Value> {
    #[cfg(target_os = "linux")]
    {
        linux::quarantine(root, name, approval)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (root, name, approval);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Cargo quarantine currently requires Linux",
        ))
    }
}
pub fn restore(root: &Path, receipt: &str) -> io::Result<Value> {
    #[cfg(target_os = "linux")]
    {
        linux::restore(root, receipt)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (root, receipt);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Cargo quarantine currently requires Linux",
        ))
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use rustix::fs::{self, CWD, FlockOperation, Mode, OFlags, RenameFlags, ResolveFlags};
    use serde::{Deserialize, Serialize};
    use serde_json::{Value, json};
    use std::{
        fs::{File, Metadata},
        io::{self, Read, Write},
        os::{fd::AsRawFd, unix::fs::MetadataExt},
        path::{Component, Path, PathBuf},
    };

    use super::QUARANTINE_DIR;
    const JOURNAL: &str = "receipt.json";
    const PAYLOAD: &str = "payload";
    const CACHE_TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55";

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Identity {
        device: u64,
        inode: u64,
        size: u64,
        mtime: (i64, i64),
        ctime: (i64, i64),
    }
    impl From<Metadata> for Identity {
        fn from(m: Metadata) -> Self {
            Self {
                device: m.dev(),
                inode: m.ino(),
                size: m.len(),
                mtime: (m.mtime(), m.mtime_nsec()),
                ctime: (m.ctime(), m.ctime_nsec()),
            }
        }
    }
    impl Identity {
        fn same_payload(&self, other: &Self) -> bool {
            self.device == other.device
                && self.inode == other.inode
                && self.size == other.size
                && self.mtime == other.mtime
        }
    }

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Plan {
        schema: u32,
        project: PathBuf,
        profile: (u64, u64),
        name: String,
        identity: Identity,
    }

    struct Profile {
        path: PathBuf,
        dir: File,
        _lock: File,
    }

    fn invalid(message: &str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, message)
    }
    fn entry(dir: &File, name: &str, flags: OFlags) -> io::Result<File> {
        Ok(File::from(fs::openat2(
            dir,
            name,
            flags | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH
                | ResolveFlags::NO_SYMLINKS
                | ResolveFlags::NO_MAGICLINKS
                | ResolveFlags::NO_XDEV,
        )?))
    }
    fn metadata(dir: &File, name: &str) -> io::Result<Metadata> {
        let m = entry(dir, name, OFlags::PATH)?.metadata()?;
        if !m.is_file() || m.uid() != rustix::process::geteuid().as_raw() || m.nlink() != 1 {
            return Err(invalid(
                "expected an owned regular file with no additional hard links",
            ));
        }
        Ok(m)
    }
    fn read_small(dir: &File, name: &str, limit: u64) -> io::Result<Vec<u8>> {
        let file = entry(dir, name, OFlags::PATH)?;
        let m = file.metadata()?;
        if !m.is_file() || m.len() > limit {
            return Err(invalid("metadata file is not a small regular file"));
        }
        let mut data = Vec::new();
        File::open(format!("/proc/self/fd/{}", file.as_raw_fd()))?
            .take(limit + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 > limit {
            return Err(invalid("metadata file exceeded size limit"));
        }
        Ok(data)
    }
    fn owned_directory(dir: &File, private: bool) -> io::Result<Metadata> {
        let m = dir.metadata()?;
        let forbidden = if private { 0o077 } else { 0o022 };
        if !m.is_dir()
            || m.uid() != rustix::process::geteuid().as_raw()
            || m.mode() & forbidden != 0
        {
            return Err(invalid(
                "directory must be owned by you and not shared for writing",
            ));
        }
        Ok(m)
    }
    fn profile(root: &Path) -> io::Result<Profile> {
        let path = std::path::absolute(root)?;
        if path == Path::new("/") || path.components().any(|c| c == Component::ParentDir) {
            return Err(invalid(
                "select a Cargo project folder without parent traversal",
            ));
        }
        let project = File::from(fs::openat2(
            CWD,
            &path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )?);
        owned_directory(&project, false)?;
        if !entry(&project, "Cargo.toml", OFlags::PATH)?
            .metadata()?
            .is_file()
        {
            return Err(invalid("the folder lacks a regular Cargo.toml"));
        }
        let target = entry(&project, "target", OFlags::RDONLY | OFlags::DIRECTORY)?;
        owned_directory(&target, false)?;
        if !read_small(&target, "CACHEDIR.TAG", 4096)?.starts_with(CACHE_TAG.as_bytes()) {
            return Err(invalid(
                "target is missing the standard cache-directory marker",
            ));
        }
        let dir = entry(&target, "debug", OFlags::RDONLY | OFlags::DIRECTORY)?;
        owned_directory(&dir, false)?;
        let lock_handle = entry(&dir, ".cargo-lock", OFlags::PATH)?;
        let lock_meta = lock_handle.metadata()?;
        if !lock_meta.is_file()
            || lock_meta.nlink() != 1
            || lock_meta.uid() != rustix::process::geteuid().as_raw()
        {
            return Err(invalid("unsupported Cargo lock file"));
        }
        let lock = File::open(format!("/proc/self/fd/{}", lock_handle.as_raw_fd()))?;
        fs::flock(&lock, FlockOperation::NonBlockingLockExclusive).map_err(|e| {
            io::Error::other(format!("Cargo build lock unavailable; nothing moved ({e})"))
        })?;
        Ok(Profile {
            path,
            dir,
            _lock: lock,
        })
    }
    fn profile_id(p: &Profile) -> io::Result<(u64, u64)> {
        let m = p.dir.metadata()?;
        Ok((m.dev(), m.ino()))
    }
    fn validate_name(name: &str) -> io::Result<()> {
        if name.len() < 3
            || name.len() > 180
            || name.starts_with('.')
            || !name.ends_with(".d")
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        {
            return Err(invalid(
                "select one top-level Cargo debug .d filename, without a path",
            ));
        }
        Ok(())
    }
    fn token(plan: &Plan) -> io::Result<String> {
        Ok(
            blake3::hash(&serde_json::to_vec(plan).map_err(io::Error::other)?)
                .to_hex()
                .to_string(),
        )
    }
    fn safe_dir(parent: &File, name: &str) -> io::Result<File> {
        let dir = entry(parent, name, OFlags::RDONLY | OFlags::DIRECTORY)?;
        owned_directory(&dir, true)?;
        Ok(dir)
    }
    fn move_no_replace(from: &File, old: &str, to: &File, new: &str) -> io::Result<()> {
        fs::renameat_with(from, old, to, new, RenameFlags::NOREPLACE)?;
        Ok(())
    }
    pub(super) fn quarantine(root: &Path, name: &str, approval: Option<&str>) -> io::Result<Value> {
        validate_name(name)?;
        let profile = profile(root)?;
        let plan = Plan {
            schema: 1,
            project: profile.path.clone(),
            profile: profile_id(&profile)?,
            name: name.into(),
            identity: metadata(&profile.dir, name)?.into(),
        };
        let id = token(&plan)?;
        let Some(approval) = approval else {
            return Ok(
                json!({"mode":"preview", "approval":id, "path": format!("target/debug/{name}"),
                "logical_bytes":plan.identity.size, "permanent_deletion":false, "reclaimed_bytes":0}),
            );
        };
        if approval != id {
            return Err(invalid(
                "the preview is stale or does not match; review a fresh plan",
            ));
        }
        match fs::mkdirat(&profile.dir, QUARANTINE_DIR, Mode::RWXU) {
            Ok(()) => profile.dir.sync_all()?,
            Err(e) if e == rustix::io::Errno::EXIST => {}
            Err(e) => return Err(e.into()),
        }
        let container = safe_dir(&profile.dir, QUARANTINE_DIR)?;
        fs::mkdirat(&container, id.as_str(), Mode::RWXU)?;
        let slot = safe_dir(&container, &id)?;
        let mut journal = File::from(fs::openat2(
            &slot,
            JOURNAL,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
        )?);
        journal.write_all(&serde_json::to_vec(&plan).map_err(io::Error::other)?)?;
        journal.sync_all()?;
        slot.sync_all()?;
        container.sync_all()?;
        if Identity::from(metadata(&profile.dir, name)?) != plan.identity {
            return Err(invalid("source changed before quarantine"));
        }
        move_no_replace(&profile.dir, name, &slot, PAYLOAD)?;
        let matches = metadata(&slot, PAYLOAD)
            .map(Identity::from)
            .is_ok_and(|m| plan.identity.same_payload(&m));
        if !matches {
            let rollback = move_no_replace(&slot, PAYLOAD, &profile.dir, name);
            return Err(io::Error::other(format!(
                "source changed during quarantine; rollback: {rollback:?}; receipt: {id}"
            )));
        }
        slot.sync_all()
            .and_then(|_| profile.dir.sync_all())
            .map_err(|e| {
                io::Error::other(format!(
                    "quarantined but durability uncertain ({e}); receipt: {id}"
                ))
            })?;
        Ok(
            json!({"mode":"quarantined", "receipt":id, "reclaimed_bytes":0, "permanent_deletion":false}),
        )
    }
    pub(super) fn restore(root: &Path, receipt: &str) -> io::Result<Value> {
        if receipt.len() != 64
            || !receipt
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(invalid(
                "expected a lowercase 64-character quarantine receipt",
            ));
        }
        let profile = profile(root)?;
        let container = safe_dir(&profile.dir, QUARANTINE_DIR)?;
        let slot = safe_dir(&container, receipt)?;
        let plan: Plan =
            serde_json::from_slice(&read_small(&slot, JOURNAL, 8192)?).map_err(io::Error::other)?;
        validate_name(&plan.name)?;
        if plan.schema != 1
            || plan.project != profile.path
            || plan.profile != profile_id(&profile)?
            || token(&plan)? != receipt
        {
            return Err(invalid("receipt is not valid for this profile"));
        }
        if !plan
            .identity
            .same_payload(&Identity::from(metadata(&slot, PAYLOAD)?))
        {
            return Err(invalid("quarantined file changed"));
        }
        move_no_replace(&slot, PAYLOAD, &profile.dir, &plan.name)?;
        let matches = metadata(&profile.dir, &plan.name)
            .map(Identity::from)
            .is_ok_and(|m| plan.identity.same_payload(&m));
        if !matches {
            let rollback = move_no_replace(&profile.dir, &plan.name, &slot, PAYLOAD);
            return Err(io::Error::other(format!(
                "payload changed during restore; rollback: {rollback:?}; receipt: {receipt}"
            )));
        }
        slot.sync_all()
            .and_then(|_| profile.dir.sync_all())
            .map_err(|e| {
                io::Error::other(format!(
                    "restored but durability uncertain ({e}); receipt: {receipt}"
                ))
            })?;
        Ok(json!({"mode":"restored", "path": format!("target/debug/{}",plan.name)}))
    }
}
