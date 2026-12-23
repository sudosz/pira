//! Read-only previews of small, explicitly selected, indexed plain-text files.
use crate::scan::Entry;

const MAX_BYTES: usize = 8 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct TextPreview {
    pub text: String,
    pub abbreviated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    Platform,
    FileType,
    TooLarge,
    Changed,
    Access,
    NotPlainText,
}

impl Unavailable {
    pub fn message(self) -> &'static str {
        match self {
            Self::Platform => {
                "File properties are available, but safe text preview is not supported on this system yet."
            }
            Self::FileType => "Preview is only available for small plain-text files.",
            Self::TooLarge => "This file is larger than the 8 KiB preview limit.",
            Self::Changed => {
                "This file changed or can no longer be matched to the scan. Scan the folder again to preview it."
            }
            Self::Access => "Safe read-only access is unavailable for this location or file.",
            Self::NotPlainText => "This file is not supported UTF-8 plain text.",
        }
    }
}

pub fn eligibility(entry: &Entry) -> Result<(), Unavailable> {
    if !cfg!(target_os = "linux") {
        return Err(Unavailable::Platform);
    }
    if !supported_extension(&entry.path) {
        return Err(Unavailable::FileType);
    }
    if entry.bytes > MAX_BYTES as u64 {
        return Err(Unavailable::TooLarge);
    }
    #[cfg(target_os = "linux")]
    if entry.preview_stamp.is_none() {
        return Err(Unavailable::Changed);
    }
    Ok(())
}

fn supported_extension(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            [
                "txt", "md", "csv", "tsv", "json", "log", "toml", "yaml", "yml",
            ]
            .iter()
            .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
}

pub fn read(entry: &Entry) -> Result<TextPreview, Unavailable> {
    eligibility(entry)?;
    #[cfg(target_os = "linux")]
    return linux::read(entry);
    #[cfg(not(target_os = "linux"))]
    Err(Unavailable::Platform)
}

#[cfg(target_os = "linux")]
pub(crate) fn scan_stamp(
    path: &std::path::Path,
    info: &std::fs::Metadata,
) -> Option<std::num::NonZeroU64> {
    use std::os::unix::fs::MetadataExt;
    // Keep the ephemeral metadata guard for text/ZIP previews and eligible
    // explicit checksums. This adds no scan I/O and never reads file bytes.
    (path.is_absolute()
        && ((info.len() <= MAX_BYTES as u64 && supported_extension(path))
            || crate::zip_inventory::zip_extension(path)
            || (info.is_file()
                && info.nlink() == 1
                && info.len() <= crate::integrity_manifest::MAX_INDEXED_CHECKSUM_BYTES)))
        .then(|| linux::stamp(info))
}

#[cfg(target_os = "linux")]
pub(crate) fn matches_scan_stamp(entry: &Entry, info: &std::fs::Metadata) -> bool {
    info.is_file() && info.len() == entry.bytes && entry.preview_stamp == Some(linux::stamp(info))
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use rustix::fs::{self, CWD, Mode, OFlags, ResolveFlags};
    use std::{
        fs::{File, Metadata},
        hash::{DefaultHasher, Hash, Hasher},
        io::Read,
        num::NonZeroU64,
        os::{fd::AsRawFd, unix::fs::MetadataExt},
        path::{Component, Path},
    };

    pub(super) fn stamp(info: &Metadata) -> NonZeroU64 {
        let mut hash = DefaultHasher::new();
        (
            info.dev(),
            info.ino(),
            info.len(),
            info.mode(),
            info.uid(),
            info.gid(),
            info.mtime(),
            info.mtime_nsec(),
            info.ctime(),
            info.ctime_nsec(),
        )
            .hash(&mut hash);
        NonZeroU64::new(hash.finish()).unwrap_or(NonZeroU64::MIN)
    }

    fn anchor(path: &Path) -> Result<File, Unavailable> {
        if !path.is_absolute()
            || path
                .components()
                .any(|part| matches!(part, Component::ParentDir))
        {
            return Err(Unavailable::Access);
        }
        let handle = fs::openat2(
            CWD,
            path,
            OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )
        .map_err(|error| match error {
            rustix::io::Errno::NOENT | rustix::io::Errno::NOTDIR | rustix::io::Errno::LOOP => {
                Unavailable::Changed
            }
            _ => Unavailable::Access,
        })?;
        Ok(File::from(handle))
    }

    fn verify(file: &File, entry: &Entry) -> Result<(), Unavailable> {
        let info = file.metadata().map_err(|_| Unavailable::Access)?;
        if !info.is_file() || entry.preview_stamp != Some(stamp(&info)) {
            return Err(Unavailable::Changed);
        }
        // Refuse virtual/driver-defined objects even if they advertise a
        // regular-file mode. Enable more filesystems only after verification.
        let kind = fs::fstatfs(file).map_err(|_| Unavailable::Access)?.f_type as u32;
        const LOCAL_TYPES: &[u32] = &[
            0xef53,
            0x9123_683e,
            0x5846_5342,
            0xf2f5_2010,
            0x0102_1994,
            0x794c_7630, // ext, Btrfs, XFS, F2FS, tmpfs, overlayfs
        ];
        if !LOCAL_TYPES.contains(&kind) {
            return Err(Unavailable::Access);
        }
        Ok(())
    }

    pub(super) fn read(entry: &Entry) -> Result<TextPreview, Unavailable> {
        // O_PATH has no read/device-open effects: verify the exact indexed
        // regular file before granting a readable descriptor of that object.
        let anchored = anchor(&entry.path)?;
        verify(&anchored, entry)?;
        let proc_fds = fs::open(
            "/proc/self/fd",
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| Unavailable::Access)?;
        if fs::fstatfs(&proc_fds)
            .map_err(|_| Unavailable::Access)?
            .f_type
            != fs::PROC_SUPER_MAGIC
        {
            return Err(Unavailable::Access);
        }
        let mut readable = File::from(
            fs::openat(
                &proc_fds,
                anchored.as_raw_fd().to_string(),
                // Never update atime. If NOATIME is denied we do not retry without it.
                OFlags::RDONLY | OFlags::NOATIME | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|_| Unavailable::Access)?,
        );
        verify(&readable, entry)?;
        let mut contents = Vec::with_capacity(entry.bytes as usize);
        (&mut readable)
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut contents)
            .map_err(|_| Unavailable::Access)?;
        if contents.len() as u64 != entry.bytes {
            return Err(Unavailable::Changed);
        }
        verify(&readable, entry)?;
        verify(&anchor(&entry.path)?, entry)?;
        text(contents)
    }

    fn text(contents: Vec<u8>) -> Result<TextPreview, Unavailable> {
        let contents = String::from_utf8(contents).map_err(|_| Unavailable::NotPlainText)?;
        if contents
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
        {
            return Err(Unavailable::NotPlainText);
        }
        // Display only, never parse markup. Also bound visual expansion.
        let mut preview = String::new();
        let mut line_count = 1;
        let normalized = contents
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\t', "    ");
        for (index, ch) in normalized.chars().enumerate() {
            if index == 2400 || (ch == '\n' && line_count == 30) {
                return Ok(TextPreview {
                    text: preview,
                    abbreviated: true,
                });
            }
            line_count += usize::from(ch == '\n');
            preview.push(ch);
        }
        Ok(TextPreview {
            text: preview,
            abbreviated: false,
        })
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::scan::{self, ScanOptions};
    use std::{fs, os::unix::fs::symlink, path::Path, sync::atomic::AtomicBool};

    fn indexed(dir: &Path, name: &str) -> Entry {
        scan::scan(dir, &ScanOptions::default(), &AtomicBool::new(false))
            .unwrap()
            .files
            .into_iter()
            .find(|entry| entry.path.file_name().unwrap() == name)
            .unwrap()
    }

    #[test]
    fn explicit_preview_is_bounded_utf8_and_preserves_access_time_and_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("گزارش.txt");
        let sample = "<script>not executable</script>\r\nسلام\tالف";
        fs::write(&path, sample).unwrap();
        let entry = indexed(dir.path(), "گزارش.txt");
        let before = fs::metadata(&path).unwrap().accessed().unwrap();
        let preview = read(&entry).unwrap();
        assert_eq!(preview.text, "<script>not executable</script>\nسلام    الف");
        assert!(!preview.abbreviated);
        assert_eq!(fs::metadata(&path).unwrap().accessed().unwrap(), before);
        assert_eq!(fs::read(&path).unwrap(), sample.as_bytes());
    }

    #[test]
    fn same_size_replacement_and_links_are_never_previewed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("first.txt");
        let other = dir.path().join("other.txt");
        fs::write(&path, b"old").unwrap();
        fs::write(&other, b"new").unwrap();
        let entry = indexed(dir.path(), "first.txt");
        fs::rename(&other, &path).unwrap();
        assert_eq!(read(&entry), Err(Unavailable::Changed));
        fs::remove_file(&path).unwrap();
        symlink("/proc/version", &path).unwrap();
        assert_eq!(read(&entry), Err(Unavailable::Changed));
        let occupied_parent = dir.path().join("child");
        fs::create_dir(&occupied_parent).unwrap();
        fs::write(occupied_parent.join("nested.txt"), "hello").unwrap();
        let entry = indexed(dir.path(), "nested.txt");
        fs::rename(&occupied_parent, dir.path().join("moved")).unwrap();
        symlink(dir.path().join("moved"), occupied_parent).unwrap();
        assert_eq!(read(&entry), Err(Unavailable::Changed));
    }

    #[test]
    fn special_files_large_types_and_nontext_are_denied() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("text.txt");
        fs::write(&path, b"ok").unwrap();
        let entry = indexed(dir.path(), "text.txt");
        fs::remove_file(&path).unwrap();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &path,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR,
            0,
        )
        .unwrap();
        assert_eq!(read(&entry), Err(Unavailable::Changed));
        fs::remove_file(&path).unwrap();
        fs::write(&path, vec![b'a'; MAX_BYTES + 1]).unwrap();
        assert_eq!(
            read(&indexed(dir.path(), "text.txt")),
            Err(Unavailable::TooLarge)
        );
        fs::write(&path, [b'a', 0, b'b']).unwrap();
        assert_eq!(
            read(&indexed(dir.path(), "text.txt")),
            Err(Unavailable::NotPlainText)
        );
        fs::write(&path, [0xff]).unwrap();
        assert_eq!(
            read(&indexed(dir.path(), "text.txt")),
            Err(Unavailable::NotPlainText)
        );
        fs::write(&path, "x\n".repeat(40)).unwrap();
        assert!(read(&indexed(dir.path(), "text.txt")).unwrap().abbreviated);
        fs::write(dir.path().join("binary.bin"), "not allowed").unwrap();
        assert_eq!(
            read(&indexed(dir.path(), "binary.bin")),
            Err(Unavailable::FileType)
        );
    }

    #[test]
    fn indexed_scan_persistence_does_not_carry_a_preview_stamp() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.md"), "a").unwrap();
        let entry = indexed(dir.path(), "a.md");
        let encoded = serde_json::to_value(&entry).unwrap();
        assert!(encoded.get("preview_stamp").is_none());
        let restored = serde_json::from_value(encoded).unwrap();
        assert_eq!(read(&restored), Err(Unavailable::Changed));
    }
}
