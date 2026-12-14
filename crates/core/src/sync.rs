//! Linux alpha: a reviewed, one-way copy of missing top-level regular files.
use serde_json::Value;
use std::{io, path::Path};

pub fn run(source: &Path, destination: &Path, approval: Option<&str>) -> io::Result<(Value, bool)> {
    #[cfg(target_os = "linux")]
    {
        linux::run(source, destination, approval)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (source, destination, approval);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this sync mode requires Linux",
        ))
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use rustix::fs::{self, AtFlags, CWD, Mode, OFlags, ResolveFlags};
    use serde::Serialize;
    use serde_json::{self, Value, json};
    use std::{
        fs::{File, Metadata, read_dir},
        io::{self, Read, Seek, SeekFrom, Write},
        os::{fd::AsRawFd, unix::fs::MetadataExt},
        path::{Component, Path, PathBuf},
    };

    const LIMIT: usize = 10_000;
    const SCOPE: &str = "missing top-level regular files only; no overwrite or deletion";

    #[derive(Debug, PartialEq, Eq, Serialize)]
    struct Identity {
        device: u64,
        inode: u64,
        bytes: u64,
        modified: (i64, i64),
        changed: (i64, i64),
    }
    impl From<Metadata> for Identity {
        fn from(m: Metadata) -> Self {
            Self {
                device: m.dev(),
                inode: m.ino(),
                bytes: m.len(),
                modified: (m.mtime(), m.mtime_nsec()),
                changed: (m.ctime(), m.ctime_nsec()),
            }
        }
    }
    #[derive(Serialize)]
    struct Entry {
        name: String,
        identity: Identity,
    }
    #[derive(Serialize)]
    struct Plan {
        schema: u32,
        scope: &'static str,
        source: PathBuf,
        destination: PathBuf,
        source_identity: (u64, u64),
        destination_identity: (u64, u64),
        bytes: u64,
        skipped: usize,
        existing: Vec<String>,
        copy: Vec<Entry>,
    }
    fn invalid(message: &str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, message)
    }
    fn fd_path(file: &File) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
    }
    fn root(path: &Path) -> io::Result<(PathBuf, File, (u64, u64))> {
        let path = std::path::absolute(path)?;
        if path == Path::new("/") || path.components().any(|c| c == Component::ParentDir) {
            return Err(invalid("select a bounded folder without parent traversal"));
        }
        let fd = fs::openat2(
            CWD,
            &path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )?;
        let dir = File::from(fd);
        let m = dir.metadata()?;
        Ok((path, dir, (m.dev(), m.ino())))
    }
    fn entry_handle(root: &File, name: &str) -> io::Result<File> {
        Ok(File::from(fs::openat2(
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
    fn prepare(src: &Path, dst: &Path) -> io::Result<(Plan, File, File)> {
        let (source, src, source_identity) = root(src)?;
        let (destination, dst, destination_identity) = root(dst)?;
        if source_identity == destination_identity
            || source.starts_with(&destination)
            || destination.starts_with(&source)
        {
            return Err(invalid("source and destination must be separate folders"));
        }
        let mut plan = Plan {
            schema: 1,
            scope: SCOPE,
            source,
            destination,
            source_identity,
            destination_identity,
            bytes: 0,
            skipped: 0,
            existing: Vec::new(),
            copy: Vec::new(),
        };
        for (index, dirent) in read_dir(fd_path(&src))?.enumerate() {
            if index >= LIMIT {
                return Err(invalid("folder exceeds the 10000-entry alpha safety limit"));
            }
            let dirent = dirent?;
            let Ok(name) = dirent.file_name().into_string() else {
                plan.skipped += 1;
                continue;
            };
            if name.starts_with('.') || !dirent.file_type()?.is_file() {
                plan.skipped += 1;
                continue;
            }
            let m = entry_handle(&src, &name)?.metadata()?;
            if !m.is_file() {
                return Err(invalid("source changed during planning"));
            }
            match fs::statat(&dst, name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
                Ok(_) => plan.existing.push(name),
                Err(e) if e == rustix::io::Errno::NOENT => {
                    let identity = Identity::from(m);
                    plan.bytes = plan
                        .bytes
                        .checked_add(identity.bytes)
                        .ok_or_else(|| invalid("size overflow"))?;
                    plan.copy.push(Entry { name, identity });
                }
                Err(e) => return Err(e.into()),
            }
        }
        plan.copy.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        plan.existing.sort_unstable();
        Ok((plan, src, dst))
    }

    fn copy_new(src: &File, dst: &File, entry: &Entry) -> io::Result<()> {
        let file = entry_handle(src, &entry.name)?;
        let m = file.metadata()?;
        if !m.is_file() || Identity::from(m) != entry.identity {
            return Err(invalid("source changed after review"));
        }
        // Opening the proc descriptor opens the already inspected inode, not a new path lookup.
        let mut source = File::open(fd_path(&file))?;
        let mut target = File::from(fs::openat(
            dst,
            ".",
            OFlags::TMPFILE | OFlags::RDWR | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?);
        let mut buffer = [0; 65536];
        let mut expected = blake3::Hasher::new();
        let mut bytes = 0u64;
        loop {
            let n = source.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            bytes += n as u64;
            if bytes > entry.identity.bytes {
                return Err(invalid("source grew during copy"));
            }
            expected.update(&buffer[..n]);
            target.write_all(&buffer[..n])?;
        }
        target.sync_all()?;
        target.seek(SeekFrom::Start(0))?;
        let mut actual = blake3::Hasher::new();
        loop {
            let n = target.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            actual.update(&buffer[..n]);
        }
        if bytes != entry.identity.bytes
            || expected.finalize() != actual.finalize()
            || Identity::from(source.metadata()?) != entry.identity
            || Identity::from(entry_handle(src, &entry.name)?.metadata()?) != entry.identity
        {
            return Err(invalid(
                "copy verification failed or source changed; nothing published",
            ));
        }
        // The destination link is created atomically; if any entry exists, it is untouched.
        fs::linkat(
            CWD,
            fd_path(&target),
            dst,
            entry.name.as_str(),
            AtFlags::SYMLINK_FOLLOW,
        )?;
        Ok(())
    }

    pub(super) fn run(
        source: &Path,
        destination: &Path,
        approval: Option<&str>,
    ) -> io::Result<(Value, bool)> {
        let (plan, src, dst) = prepare(source, destination)?;
        let token = blake3::hash(&serde_json::to_vec(&plan).map_err(io::Error::other)?)
            .to_hex()
            .to_string();
        let Some(approval) = approval else {
            return Ok((
                json!({"mode":"preview", "approval": token, "plan":plan}),
                true,
            ));
        };
        if approval != token {
            return Err(invalid(
                "the preview changed or does not match; review a fresh plan",
            ));
        }
        let mut copied = Vec::new();
        let mut failure = None;
        for entry in &plan.copy {
            if let Err(error) = copy_new(&src, &dst, entry) {
                failure = Some(
                    json!({"name": entry.name, "error":error.to_string(), "published": false}),
                );
                break;
            }
            copied.push(&entry.name);
            if let Err(error) = dst.sync_all() {
                failure =
                    Some(json!({"name": entry.name, "error":error.to_string(), "published": true}));
                break;
            }
        }
        let complete = failure.is_none();
        Ok((
            json!({
                "mode":"copy_new", "complete":complete, "copied":copied,
                "existing_untouched":plan.existing, "skipped":plan.skipped,
                "unprocessed":plan.copy.len()-copied.len(), "failure":failure
            }),
            complete,
        ))
    }
}
