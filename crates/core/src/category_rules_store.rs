//! Explicit Linux per-user Organizer rules, kept separate from scan/index hints.
use crate::classify::ExtensionRules;
use rustix::fs::{CWD, FlockOperation, Mode, OFlags, ResolveFlags, flock, mkdirat, openat2};
use std::{
    fs::{File, Metadata},
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd},
        unix::fs::MetadataExt,
    },
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 16 * 1024;
const RULES_FILE: &str = "rules.json";
const LINKS: ResolveFlags = ResolveFlags::NO_SYMLINKS.union(ResolveFlags::NO_MAGICLINKS);

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid or unsafe saved category rules",
    )
}

fn pinned(fd: &impl AsFd) -> PathBuf {
    // Access the same held directory/file rather than reopening a mutable path.
    PathBuf::from(format!("/proc/self/fd/{}", fd.as_fd().as_raw_fd()))
}

fn owned_directory(file: &File, private: bool) -> io::Result<()> {
    let info = file.metadata()?;
    if !info.is_dir()
        || info.uid() != rustix::process::geteuid().as_raw()
        || info.mode() & (if private { 0o077 } else { 0o022 }) != 0
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Choose owned, non-linked private rule storage",
        ));
    }
    Ok(())
}

fn root(config: &Path) -> io::Result<File> {
    if !config.is_absolute()
        || config == Path::new("/")
        || config
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(invalid());
    }
    let file = File::from(openat2(
        CWD,
        config,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        LINKS,
    )?);
    owned_directory(&file, false)?;
    Ok(file)
}

fn subdirectory(parent: &File, leaf: &str, create: bool, private: bool) -> io::Result<File> {
    if create {
        match mkdirat(parent, leaf, Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let file = File::from(openat2(
        parent,
        leaf,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        LINKS | ResolveFlags::NO_XDEV,
    )?);
    owned_directory(&file, private)?;
    Ok(file)
}

fn storage(config: &Path, create: bool) -> io::Result<Option<File>> {
    let missing = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
    let root = match root(config) {
        Ok(root) => root,
        Err(error) if !create && missing(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    let app = match subdirectory(&root, "pira", create, false) {
        Ok(app) => app,
        Err(error) if !create && missing(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    let directory = match subdirectory(&app, "category-rules", create, true) {
        Ok(directory) => directory,
        Err(error) if !create && missing(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    // This bounded preference store needs reliable local locking/rename.
    let kind = rustix::fs::fstatfs(&directory)?.f_type as u32;
    if !matches!(
        kind,
        0xef53 | 0x9123_683e | 0x5846_5342 | 0xf2f5_2010 | 0x0102_1994 | 0x794c_7630
    ) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Saved rule storage requires a supported local filesystem",
        ));
    }
    Ok(Some(directory))
}

fn same(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev()
        && a.ino() == b.ino()
        && a.len() == b.len()
        && a.ctime() == b.ctime()
        && a.ctime_nsec() == b.ctime_nsec()
        && a.mtime() == b.mtime()
        && a.mtime_nsec() == b.mtime_nsec()
}

fn handle(directory: &File) -> io::Result<File> {
    Ok(File::from(openat2(
        directory,
        RULES_FILE,
        OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        LINKS | ResolveFlags::NO_XDEV,
    )?))
}

fn read(directory: &File) -> io::Result<Option<ExtensionRules>> {
    let original = match handle(directory) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let info = original.metadata()?;
    if !info.is_file()
        || info.uid() != rustix::process::geteuid().as_raw()
        || info.nlink() != 1
        || info.mode() & 0o077 != 0
        || info.len() > MAX_BYTES as u64
    {
        return Err(invalid());
    }
    let mut source = File::open(pinned(&original))?;
    let mut bytes = Vec::new();
    (&mut source)
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES
        || !same(&info, &source.metadata()?)
        || !same(&info, &handle(directory)?.metadata()?)
    {
        return Err(invalid());
    }
    ExtensionRules::from_json(&bytes)
        .map(Some)
        .map_err(|_| invalid())
}

/// Load only the bounded rule config; absent config uses built-in defaults.
pub fn load(config: &Path) -> io::Result<ExtensionRules> {
    let Some(directory) = storage(config, false)? else {
        return Ok(ExtensionRules::default());
    };
    flock(&directory, FlockOperation::NonBlockingLockShared)?;
    Ok(read(&directory)?.unwrap_or_default())
}

/// Persist an explicit reviewed change. Serialize concurrent Pira instances
/// and refuse stale or corrupt existing config rather than overwriting it.
pub fn save(
    config: &Path,
    expected: &ExtensionRules,
    replacement: &ExtensionRules,
) -> io::Result<()> {
    if expected == replacement {
        return Err(invalid());
    }
    let directory = storage(config, expected.rules().is_empty())?.ok_or_else(invalid)?;
    flock(&directory, FlockOperation::NonBlockingLockExclusive)?;
    let existing = read(&directory)?;
    if existing.as_ref().unwrap_or(&ExtensionRules::default()) != expected {
        return Err(io::Error::other("Saved rules changed; reload and review"));
    }
    let bytes = replacement.to_json().map_err(io::Error::other)?;
    if bytes.len() > MAX_BYTES {
        return Err(invalid());
    }
    let path = pinned(&directory);
    let mut temporary = tempfile::NamedTempFile::new_in(&path)?;
    temporary.write_all(&bytes)?;
    temporary.as_file().sync_all()?;
    if temporary.as_file().metadata()?.mode() & 0o077 != 0 {
        return Err(invalid());
    }
    if existing.is_some() {
        temporary
            .persist(path.join(RULES_FILE))
            .map_err(|error| error.error)?;
    } else {
        temporary
            .persist_noclobber(path.join(RULES_FILE))
            .map_err(|error| error.error)?;
    }
    directory.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::{Category, ExtensionRule, classify};
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn save_load_apply_replace_remove_and_refuse_stale_review() {
        let dir = tempfile::tempdir().unwrap();
        let empty = load(dir.path()).unwrap();
        assert!(empty.rules().is_empty());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        let one = empty
            .with_rule(ExtensionRule::new(".CSV", Category::Source).unwrap())
            .unwrap();
        save(dir.path(), &empty, &one).unwrap();
        assert_eq!(load(dir.path()).unwrap(), one);
        let two = one
            .with_rule(ExtensionRule::new("jpg", Category::Archive).unwrap())
            .unwrap();
        save(dir.path(), &one, &two).unwrap();
        assert!(save(dir.path(), &empty, &one).is_err());
        let name = Path::new("گزارش.CSV");
        assert_eq!(classify(name), Category::Document);
        assert_eq!(
            load(dir.path()).unwrap().hint(name).proposed,
            Category::Source
        );
        assert_eq!(
            two.hint(Path::new("report.csv.tmp")).proposed,
            Category::Temporary
        );
        assert!(!two.hint(Path::new(".csv")).matched);
        let changed = two
            .with_rule(ExtensionRule::new("CSV", Category::Other).unwrap())
            .unwrap();
        save(dir.path(), &two, &changed).unwrap();
        assert_eq!(
            load(dir.path()).unwrap().hint(name).proposed,
            Category::Other
        );
        let removed = changed.without("csv").unwrap();
        save(dir.path(), &changed, &removed).unwrap();
        assert_eq!(
            load(dir.path()).unwrap().hint(name).proposed,
            Category::Document
        );
        assert_eq!(
            removed.hint(Path::new("photo.jpg")).proposed,
            Category::Archive
        );
        let file = dir.path().join("pira/category-rules/rules.json");
        assert_eq!(fs::metadata(file).unwrap().mode() & 0o077, 0);
    }

    #[test]
    fn lock_untrusted_parent_and_linked_directory_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let empty = ExtensionRules::default();
        let one = empty
            .with_rule(ExtensionRule::new("csv", Category::Source).unwrap())
            .unwrap();
        save(dir.path(), &empty, &one).unwrap();
        let owner = storage(dir.path(), false).unwrap().unwrap();
        flock(&owner, FlockOperation::NonBlockingLockExclusive).unwrap();
        assert!(load(dir.path()).is_err());
        assert!(save(dir.path(), &one, &empty).is_err());
        drop(owner);
        assert_eq!(load(dir.path()).unwrap(), one);
        let app = dir.path().join("pira");
        fs::set_permissions(&app, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(load(dir.path()).is_err());
        assert!(save(dir.path(), &one, &empty).is_err());
        fs::set_permissions(&app, fs::Permissions::from_mode(0o700)).unwrap();
        let moved = dir.path().join("original-app");
        fs::rename(&app, &moved).unwrap();
        symlink(&moved, &app).unwrap();
        assert!(load(dir.path()).is_err());
        assert!(save(dir.path(), &one, &empty).is_err());
        assert_eq!(
            ExtensionRules::from_json(&fs::read(moved.join("category-rules/rules.json")).unwrap())
                .unwrap(),
            one
        );
    }

    #[test]
    fn malformed_or_linked_storage_refuses_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let empty = ExtensionRules::default();
        let one = empty
            .with_rule(ExtensionRule::new("csv", Category::Source).unwrap())
            .unwrap();
        save(dir.path(), &empty, &one).unwrap();
        let path = dir.path().join("pira/category-rules/rules.json");
        for malformed in [
            br#"{"version":1,"rules":[{"suffix":"csv","category":"source"},{"suffix":"csv","category":"image"}]}"#.as_slice(),
            br#"{"version":1,"rules":[{"suffix":"CSV","category":"source"}]}"#,
            br#"{"version":2,"rules":[]}"#,
        ] {
            fs::write(&path, malformed).unwrap();
            assert!(load(dir.path()).is_err());
            assert!(save(dir.path(), &empty, &one).is_err());
            assert_eq!(fs::read(&path).unwrap(), malformed);
        }
        fs::remove_file(&path).unwrap();
        let outside = dir.path().join("outside");
        fs::write(&outside, b"sentinel").unwrap();
        symlink(&outside, &path).unwrap();
        assert!(load(dir.path()).is_err());
        assert!(save(dir.path(), &empty, &one).is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"sentinel");
    }
}
