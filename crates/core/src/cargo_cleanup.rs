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
/// Inspect the same validated receipt used by restore, without moving either file.
pub fn inspect(root: &Path, receipt: &str) -> io::Result<Value> {
    #[cfg(target_os = "linux")]
    {
        linux::inspect(root, receipt)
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
        // Apply the same protected-scope policy as Cleanup suggestions to a
        // direct hold request, including replay of a previously reviewed token.
        // Existing receipts remain inspectable/restorable through their own checks.
        let root = std::path::absolute(root)?;
        if crate::plan::is_protected_cleanup_path(&root, false) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "cleanup holds are unavailable in protected folders",
            ));
        }
        let profile = profile(&root)?;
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
    fn open_receipt(root: &Path, receipt: &str) -> io::Result<(Profile, File, Plan)> {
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
        Ok((profile, slot, plan))
    }

    enum EntryState {
        Missing,
        ReviewedFile,
        Other,
    }

    fn entry_state(dir: &File, name: &str, expected: &Identity) -> io::Result<EntryState> {
        match metadata(dir, name) {
            Ok(meta) => Ok(if expected.same_payload(&Identity::from(meta)) {
                EntryState::ReviewedFile
            } else {
                EntryState::Other
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(EntryState::Missing),
            // Some kinds of conflicting entries (e.g. links) deliberately fail
            // validation. Only a genuine missing entry is safe to describe as absent.
            Err(error)
                if error.kind() == io::ErrorKind::InvalidInput
                    || error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) =>
            {
                Ok(EntryState::Other)
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn inspect(root: &Path, receipt: &str) -> io::Result<Value> {
        use EntryState::{Missing, Other, ReviewedFile};
        let (profile, slot, plan) = open_receipt(root, receipt)?;
        let original = entry_state(&profile.dir, &plan.name, &plan.identity)?;
        let payload = entry_state(&slot, PAYLOAD, &plan.identity)?;
        let state = match (original, payload) {
            (Missing, ReviewedFile) => "ready_to_restore",
            (Other | ReviewedFile, ReviewedFile) => "destination_occupied",
            (ReviewedFile, Missing) => "at_original_path",
            (_, Missing) => "payload_missing",
            (_, Other) => "payload_changed",
        };
        Ok(json!({
            "mode": "receipt_review",
            "receipt": receipt,
            "path": format!("target/debug/{}", plan.name),
            "state": state,
            "permanent_deletion": false
        }))
    }

    pub(super) fn restore(root: &Path, receipt: &str) -> io::Result<Value> {
        let (profile, slot, plan) = open_receipt(root, receipt)?;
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

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{fs as disk, os::unix::fs::symlink};

        #[test]
        fn receipt_inspection_does_not_move_files_and_never_advises_overwriting() {
            let temp = tempfile::tempdir().unwrap();
            let project = temp.path();
            let debug = project.join("target/debug");
            disk::create_dir_all(&debug).unwrap();
            disk::write(project.join("Cargo.toml"), b"# fixture").unwrap();
            disk::write(project.join("target/CACHEDIR.TAG"), CACHE_TAG).unwrap();
            disk::write(debug.join(".cargo-lock"), b"").unwrap();
            let name = "fixture.d";
            let original = debug.join(name);
            disk::write(&original, b"original bytes").unwrap();
            let preview = quarantine(project, name, None).unwrap();
            let receipt = preview["approval"].as_str().unwrap();
            assert!(inspect(project, receipt).is_err());
            quarantine(project, name, Some(receipt)).unwrap();
            let held = debug.join(QUARANTINE_DIR).join(receipt).join(PAYLOAD);
            let review = || {
                inspect(project, receipt).unwrap()["state"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            };
            assert_eq!(review(), "ready_to_restore");
            assert!(!original.exists());
            assert_eq!(disk::read(&held).unwrap(), b"original bytes");

            let unrelated = project.join("unrelated");
            disk::write(&unrelated, b"not the reviewed file").unwrap();
            symlink(&unrelated, &original).unwrap();
            assert_eq!(review(), "destination_occupied");
            assert!(restore(project, receipt).is_err());
            assert_eq!(disk::read(&unrelated).unwrap(), b"not the reviewed file");
            assert_eq!(disk::read(&held).unwrap(), b"original bytes");
            disk::remove_file(&original).unwrap();
            restore(project, receipt).unwrap();
            assert_eq!(review(), "at_original_path");
            assert_eq!(disk::read(&original).unwrap(), b"original bytes");
            assert!(!held.exists());

            let preview = quarantine(project, name, None).unwrap();
            let another = preview["approval"].as_str().unwrap();
            quarantine(project, name, Some(another)).unwrap();
            let held = debug.join(QUARANTINE_DIR).join(another).join(PAYLOAD);
            disk::write(&held, b"changed byte length").unwrap();
            assert_eq!(
                inspect(project, another).unwrap()["state"],
                "payload_changed"
            );
            assert!(restore(project, another).is_err());
            assert_eq!(disk::read(&held).unwrap(), b"changed byte length");
            assert!(!original.exists());
        }
    }
}
