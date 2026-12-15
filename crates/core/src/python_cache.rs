//! Linux read-only review of one standard timestamp-based CPython cache.
//! CPython does not take the Cargo quarantine's cooperative build lock; this
//! module intentionally has no mutation API and exposes no cleanup approval.
use serde::Serialize;
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Preview {
    pub mode: &'static str,
    pub cache: PathBuf,
    pub source: PathBuf,
    pub cpython_minor: u8,
    pub optimization: u8,
    pub logical_bytes: u64,
    pub inspection_fingerprint: String,
    pub permanent_deletion: bool,
    pub reclaimed_bytes: u64,
}

/// Review one path relative to the explicitly chosen project. Does not import,
/// deserialize bytecode, execute Python, create a receipt, or modify a file.
pub fn preview(root: &Path, cache: &Path) -> io::Result<Preview> {
    #[cfg(target_os = "linux")]
    {
        linux::preview(root, cache)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (root, cache);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Python cache review currently requires Linux",
        ))
    }
}

/// Re-run the same read-only checks and ensure the scope and both inspected
/// files match the original review. A match still grants no mutation.
pub fn revalidate(root: &Path, cache: &Path, inspection_fingerprint: &str) -> io::Result<Preview> {
    let current = preview(root, cache)?;
    if current.inspection_fingerprint != inspection_fingerprint {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Python cache review changed; inspect the selected pair again",
        ));
    }
    Ok(current)
}

#[cfg(target_os = "linux")]
mod linux {
    use rustix::fs::{self, CWD, Mode, OFlags, ResolveFlags};
    use serde::Serialize;
    use std::{
        fs::{File, Metadata},
        io::{self, Read},
        os::{fd::AsRawFd, unix::fs::MetadataExt},
        path::{Component, Path},
    };

    use super::Preview;
    const LIMIT: u64 = 4 * 1024 * 1024;

    fn invalid(message: &'static str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, message)
    }

    struct Selection<'a> {
        module_folder: &'a Path,
        cache_folder: &'a Path,
        filename: &'a str,
        source_name: String,
        minor: u8,
        optimization: u8,
        magic: u16,
    }

    fn parse(cache: &Path) -> io::Result<Selection<'_>> {
        let path = cache
            .to_str()
            .ok_or_else(|| invalid("use a UTF-8 cache path"))?;
        if path.split('/').count() < 2
            || path
                .split('/')
                .any(|part| part.is_empty() || matches!(part, "." | ".."))
            || path.chars().any(char::is_control)
        {
            return Err(invalid("select one relative cache path without traversal"));
        }
        let cache_folder = cache
            .parent()
            .ok_or_else(|| invalid("select a __pycache__ entry"))?;
        if cache_folder.file_name().and_then(|name| name.to_str()) != Some("__pycache__") {
            return Err(invalid("selected file must be directly inside __pycache__"));
        }
        let module_folder = cache_folder
            .parent()
            .ok_or_else(|| invalid("missing module folder"))?;
        let filename = cache
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("missing cache filename"))?;
        let (stem, tag) = filename
            .strip_suffix(".pyc")
            .and_then(|name| name.split_once(".cpython-"))
            .ok_or_else(|| invalid("expected a standard CPython .pyc cache filename"))?;
        if stem.is_empty() || !stem.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return Err(invalid(
                "expected a simple module name for the companion .py file",
            ));
        }
        let (tag, optimization) = if let Some(version) = tag.strip_suffix(".opt-1") {
            (version, 1)
        } else if let Some(version) = tag.strip_suffix(".opt-2") {
            (version, 2)
        } else {
            (tag, 0)
        };
        // Stable release magic, checked against upstream CPython v3.11–v3.14.
        let (minor, magic) = match tag {
            "311" => (11, 3495),
            "312" => (12, 3531),
            "313" => (13, 3571),
            "314" => (14, 3627),
            _ => {
                return Err(invalid(
                    "unsupported stable CPython cache version or optimization",
                ));
            }
        };
        Ok(Selection {
            module_folder,
            cache_folder,
            filename,
            source_name: format!("{stem}.py"),
            minor,
            optimization,
            magic,
        })
    }

    fn beneath(dir: &File, path: &Path, flags: OFlags) -> io::Result<File> {
        Ok(File::from(fs::openat2(
            dir,
            path,
            flags | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH
                | ResolveFlags::NO_SYMLINKS
                | ResolveFlags::NO_MAGICLINKS
                | ResolveFlags::NO_XDEV,
        )?))
    }

    fn private_owner(metadata: &Metadata) -> bool {
        metadata.uid() == rustix::process::geteuid().as_raw() && metadata.mode() & 0o022 == 0
    }

    fn directory(dir: &File) -> io::Result<(u64, u64)> {
        let metadata = dir.metadata()?;
        if !metadata.is_dir() || !private_owner(&metadata) {
            return Err(invalid(
                "project and inspected folders must be owned by you and not shared for writing",
            ));
        }
        Ok((metadata.dev(), metadata.ino()))
    }

    #[derive(Debug, PartialEq, Eq, Serialize)]
    struct Identity {
        dev: u64,
        ino: u64,
        size: u64,
        mtime: (i64, i64),
        ctime: (i64, i64),
    }

    fn regular(handle: &File) -> io::Result<Identity> {
        let metadata = handle.metadata()?;
        if !metadata.is_file() || !private_owner(&metadata) || metadata.nlink() != 1 {
            return Err(invalid(
                "expected a regular file owned by you with no extra hard links or shared writers",
            ));
        }
        Ok(Identity {
            dev: metadata.dev(),
            ino: metadata.ino(),
            size: metadata.len(),
            mtime: (metadata.mtime(), metadata.mtime_nsec()),
            ctime: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }

    fn inspect(dir: &File, name: &str) -> io::Result<(Identity, File, Vec<u8>)> {
        let handle = beneath(dir, Path::new(name), OFlags::PATH)?;
        let identity = regular(&handle)?;
        if identity.size > LIMIT {
            return Err(invalid("selected file exceeds the 4 MiB review limit"));
        }
        // Pin the inspected regular file before opening it for data access.
        // An O_NOATIME read avoids even updating access time on Linux.
        let file = File::from(fs::open(
            format!("/proc/self/fd/{}", handle.as_raw_fd()),
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOATIME,
            Mode::empty(),
        )?);
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != identity.size || regular(&handle)? != identity {
            return Err(invalid(
                "selected file changed while reading; inspect it again",
            ));
        }
        Ok((identity, handle, bytes))
    }

    fn validate_header(bytes: &[u8], source: &Identity, magic: u16) -> io::Result<()> {
        if bytes.len() <= 16 || bytes[..2] != magic.to_le_bytes() || bytes[2..4] != *b"\r\n" {
            return Err(invalid(
                "cache header does not match the selected CPython version",
            ));
        }
        if bytes[4..8] != [0; 4] {
            return Err(invalid("only timestamp-based CPython caches are supported"));
        }
        let time = u32::try_from(source.mtime.0)
            .map_err(|_| invalid("source timestamp is not representable in this cache format"))?;
        let size = u32::try_from(source.size)
            .map_err(|_| invalid("source size is not representable in this cache format"))?;
        if bytes[8..12] != time.to_le_bytes() || bytes[12..16] != size.to_le_bytes() {
            return Err(invalid(
                "cache timestamp or size does not match the companion source",
            ));
        }
        Ok(())
    }

    pub(super) fn preview(root: &Path, cache: &Path) -> io::Result<Preview> {
        let selected = parse(cache)?;
        let root = std::path::absolute(root)?;
        if root == Path::new("/") || root.components().any(|part| part == Component::ParentDir) {
            return Err(invalid(
                "select an explicit local Python project without parent traversal",
            ));
        }
        let project = File::from(fs::openat2(
            CWD,
            &root,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )?);
        let project_id = directory(&project)?;
        let marker = beneath(&project, Path::new("pyproject.toml"), OFlags::PATH)?;
        let _ = regular(&marker)?;
        let module_path = if selected.module_folder.as_os_str().is_empty() {
            Path::new(".")
        } else {
            selected.module_folder
        };
        let module = beneath(&project, module_path, OFlags::PATH | OFlags::DIRECTORY)?;
        let module_id = directory(&module)?;
        let cache_dir = beneath(
            &project,
            selected.cache_folder,
            OFlags::PATH | OFlags::DIRECTORY,
        )?;
        let cache_id = directory(&cache_dir)?;
        let (source_identity, source_handle, source_bytes) =
            inspect(&module, &selected.source_name)?;
        let (cache_identity, cache_handle, cache_bytes) = inspect(&cache_dir, selected.filename)?;
        validate_header(&cache_bytes, &source_identity, selected.magic)?;
        // Unlike timestamp-only invalidation, re-validating a preview detects
        // either a source or cache content change even when size is unchanged.
        if regular(&source_handle)? != source_identity
            || regular(&cache_handle)? != cache_identity
            || directory(&beneath(
                &project,
                module_path,
                OFlags::PATH | OFlags::DIRECTORY,
            )?)? != module_id
            || directory(&beneath(
                &project,
                selected.cache_folder,
                OFlags::PATH | OFlags::DIRECTORY,
            )?)? != cache_id
            || regular(&beneath(
                &cache_dir,
                Path::new(selected.filename),
                OFlags::PATH,
            )?)? != cache_identity
            || regular(&beneath(
                &module,
                Path::new(&selected.source_name),
                OFlags::PATH,
            )?)? != source_identity
        {
            return Err(invalid(
                "selected pair changed during inspection; inspect it again",
            ));
        }
        let serialized = serde_json::to_vec(&(
            "python-cache-review-v1",
            root.as_os_str().as_encoded_bytes(),
            project_id,
            module_id,
            cache_id,
            cache,
            &source_identity,
            &cache_identity,
            blake3::hash(&source_bytes).to_hex().as_str(),
            blake3::hash(&cache_bytes).to_hex().as_str(),
        ))
        .map_err(io::Error::other)?;
        Ok(Preview {
            mode: "review_only",
            cache: cache.into(),
            source: selected.module_folder.join(selected.source_name),
            cpython_minor: selected.minor,
            optimization: selected.optimization,
            logical_bytes: cache_identity.size,
            inspection_fingerprint: blake3::hash(&serialized).to_hex().to_string(),
            permanent_deletion: false,
            reclaimed_bytes: 0,
        })
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    };

    const CACHE: &str = "nested/__pycache__/demo.cpython-311.opt-1.pyc";

    fn fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("pyproject.toml"), b"[project]\n").unwrap();
        fs::create_dir_all(root.path().join("nested/__pycache__")).unwrap();
        fs::write(root.path().join("nested/demo.py"), b"value=1\n").unwrap();
        let metadata = fs::metadata(root.path().join("nested/demo.py")).unwrap();
        let mut bytes = vec![0xa7_u8, 0x0d, b'\r', b'\n', 0, 0, 0, 0];
        bytes.extend_from_slice(&u32::try_from(metadata.mtime()).unwrap().to_le_bytes());
        bytes.extend_from_slice(&u32::try_from(metadata.len()).unwrap().to_le_bytes());
        // Only a synthetic header, deliberately not marshaled/executed.
        bytes.extend_from_slice(b"opaque bytes");
        fs::write(root.path().join(CACHE), bytes).unwrap();
        root
    }

    #[test]
    fn reviews_one_pair_and_detects_changed_cache_and_same_sized_source() {
        let root = fixture();
        let path = Path::new(CACHE);
        let source = root.path().join("nested/demo.py");
        let first = preview(root.path(), path).unwrap();
        assert_eq!(first.mode, "review_only");
        assert_eq!(first.source, Path::new("nested/demo.py"));
        assert_eq!(first.optimization, 1);
        assert!(!first.permanent_deletion);
        assert_eq!(first.reclaimed_bytes, 0);
        assert_eq!(
            revalidate(root.path(), path, &first.inspection_fingerprint).unwrap(),
            first
        );
        let mtime = fs::metadata(&source).unwrap().modified().unwrap();
        fs::write(&source, b"value=2\n").unwrap();
        fs::File::options()
            .write(true)
            .open(&source)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(mtime))
            .unwrap();
        assert!(preview(root.path(), path).is_ok()); // same size/timestamp header
        assert!(revalidate(root.path(), path, &first.inspection_fingerprint).is_err());
        let second = preview(root.path(), path).unwrap();
        let cache = root.path().join(path);
        let mut changed = fs::read(&cache).unwrap();
        changed[16] ^= 1;
        fs::write(&cache, &changed).unwrap();
        assert!(revalidate(root.path(), path, &second.inspection_fingerprint).is_err());
        assert_eq!(fs::read(&source).unwrap(), b"value=2\n");
        assert_eq!(fs::read(&cache).unwrap(), changed);
    }

    #[test]
    fn every_supported_release_tag_requires_its_exact_magic() {
        let root = fixture();
        let sample = fs::read(root.path().join(CACHE)).unwrap();
        for (minor, magic) in [(11, 3495_u16), (12, 3531), (13, 3571), (14, 3627)] {
            let relative = format!("nested/__pycache__/demo.cpython-3{minor}.pyc");
            let mut bytes = sample.clone();
            bytes[..2].copy_from_slice(&magic.to_le_bytes());
            fs::write(root.path().join(&relative), &bytes).unwrap();
            assert_eq!(
                preview(root.path(), Path::new(&relative))
                    .unwrap()
                    .cpython_minor,
                minor
            );
            bytes[0] ^= 1;
            fs::write(root.path().join(&relative), &bytes).unwrap();
            assert!(preview(root.path(), Path::new(&relative)).is_err());
        }
    }

    #[test]
    fn rejects_nonstandard_paths_nonmatching_source_and_unsupported_headers() {
        let root = fixture();
        let original = fs::read(root.path().join(CACHE)).unwrap();
        for (offset, value) in [(0, 9), (4, 3), (8, original[8] ^ 1), (12, original[12] ^ 1)] {
            let mut changed = original.clone();
            changed[offset] = value;
            fs::write(root.path().join(CACHE), changed).unwrap();
            assert!(preview(root.path(), Path::new(CACHE)).is_err());
        }
        for path in [
            "nested/demo.cpython-311.pyc",
            "../__pycache__/demo.cpython-311.pyc",
            "/__pycache__/demo.cpython-311.pyc",
            "nested/./__pycache__/demo.cpython-311.pyc",
            "nested/__pycache__/demo.cpython-315.pyc",
            "nested/__pycache__/demo.cpython-311.opt-3.pyc",
        ] {
            assert!(preview(root.path(), Path::new(path)).is_err());
        }
        fs::write(root.path().join(CACHE), &original).unwrap();
        fs::write(
            root.path().join("nested/demo.py"),
            b"stale unrelated source of different size",
        )
        .unwrap();
        assert!(preview(root.path(), Path::new(CACHE)).is_err());
        fs::rename(
            root.path().join("nested/demo.py"),
            root.path().join("nested/other.py"),
        )
        .unwrap();
        assert!(preview(root.path(), Path::new(CACHE)).is_err());
    }

    #[test]
    fn refuses_links_shared_writers_and_nonregular_files() {
        let root = fixture();
        let source = root.path().join("nested/demo.py");
        let cached = root.path().join(CACHE);
        let link = root.path().join("linked");
        symlink(root.path().join("nested"), &link).unwrap();
        assert!(
            preview(
                root.path(),
                Path::new("linked/__pycache__/demo.cpython-311.opt-1.pyc")
            )
            .is_err()
        );
        let hard = root.path().join("outside-cache");
        fs::hard_link(&cached, &hard).unwrap();
        assert!(preview(root.path(), Path::new(CACHE)).is_err());
        fs::remove_file(hard).unwrap();
        fs::set_permissions(&cached, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(preview(root.path(), Path::new(CACHE)).is_err());
        fs::set_permissions(&cached, fs::Permissions::from_mode(0o600)).unwrap();
        let real = root.path().join("real-source");
        fs::rename(&source, &real).unwrap();
        symlink(&real, &source).unwrap();
        assert!(preview(root.path(), Path::new(CACHE)).is_err());
        fs::remove_file(&source).unwrap();
        fs::create_dir(&source).unwrap();
        assert!(preview(root.path(), Path::new(CACHE)).is_err());
    }
}
