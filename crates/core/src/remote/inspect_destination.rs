//! Advisory metadata-only checks for a prospective local download destination.
//!
//! These snapshots do not prove stable local identity, available write
//! access, confinement or remote transfer authorization.
use super::invalid;
use serde::Serialize;
use std::{
    fs, io,
    path::{Component, Path},
};

#[derive(Serialize)]
pub(super) struct LocalDestination {
    path: String,
    status: &'static str,
    identity_verified: bool,
    write_access_checked: bool,
    content_written: bool,
}

impl LocalDestination {
    pub(super) fn review(path: &str) -> io::Result<Self> {
        check(path)?;
        Ok(Self {
            path: path.into(),
            status: "absent_when_checked",
            identity_verified: false,
            write_access_checked: false,
            content_written: false,
        })
    }

    pub(super) fn path(&self) -> &str {
        &self.path
    }

    pub(super) fn recheck(&self) -> io::Result<()> {
        check(&self.path)
    }
}

fn check(input: &str) -> io::Result<()> {
    let path = Path::new(input);
    if !path.is_absolute()
        || path.file_name().is_none()
        || input.len() > 4096
        || input.chars().any(char::is_control)
        || input.ends_with(std::path::is_separator)
        || input
            .split(std::path::is_separator)
            .any(|part| matches!(part, "." | ".."))
    {
        return Err(invalid(
            "select an absolute new local file path without dot components",
        ));
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        // Refuse UNC and verbatim/device path namespaces, and alternate data
        // streams. This preflight is for an ordinary new local file only.
        if !matches!(path.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_)))
            || path.components().any(|part| match part {
                Component::Normal(name) => !ordinary_windows_name(&name.to_string_lossy()),
                _ => false,
            })
        {
            return Err(invalid("select an ordinary new Windows drive-letter path"));
        }
    }

    let ancestors: Vec<_> = path.ancestors().skip(1).collect();
    for ancestor in ancestors.into_iter().rev().filter(|ancestor| {
        ancestor
            .components()
            .next_back()
            .is_some_and(|part| !matches!(part, Component::Prefix(_)))
    }) {
        let metadata = fs::symlink_metadata(ancestor)?;
        if !metadata.is_dir() || link_or_reparse(&metadata) {
            return Err(invalid(
                "destination parent must be an existing directory without links",
            ));
        }
    }
    match fs::symlink_metadata(path) {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination already exists; choose a new file name",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn link_or_reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

#[cfg(any(windows, test))]
fn ordinary_windows_name(name: &str) -> bool {
    if name.ends_with(['.', ' ']) || name.contains(['<', '>', ':', '"', '|', '?', '*']) {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(*prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_is_absent_only_and_leaves_local_fixture_unwritten() {
        let tmp = tempfile::tempdir().unwrap();
        #[cfg(not(windows))]
        let folder = tmp.path().canonicalize().unwrap();
        #[cfg(windows)]
        let folder = tmp.path().to_path_buf();
        let path = folder.join("candidate.bin");
        let name = path.to_str().unwrap();
        let review = LocalDestination::review(name).unwrap();
        assert_eq!(review.status, "absent_when_checked");
        assert!(!path.exists());
        fs::write(&path, b"must survive").unwrap();
        assert_eq!(
            review.recheck().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&path).unwrap(), b"must survive");
        assert!(LocalDestination::review("relative.bin").is_err());
        assert!(LocalDestination::review(folder.join("missing/target").to_str().unwrap()).is_err());
        assert!(
            LocalDestination::review(folder.join("nested/../target").to_str().unwrap()).is_err()
        );
        assert!(
            LocalDestination::review(folder.join("candidate.bin/target").to_str().unwrap())
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn linked_parent_and_even_dangling_destination_are_refused() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().canonicalize().unwrap();
        fs::create_dir(folder.join("actual")).unwrap();
        let alias = folder.join("alias");
        symlink(folder.join("actual"), &alias).unwrap();
        assert!(LocalDestination::review(alias.join("new.bin").to_str().unwrap()).is_err());
        let dangling = folder.join("dangling");
        symlink(folder.join("not-present"), &dangling).unwrap();
        assert_eq!(
            LocalDestination::review(dangling.to_str().unwrap())
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(
            fs::symlink_metadata(&dangling)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(!folder.join("actual/new.bin").exists());
    }

    #[test]
    fn windows_streams_and_devices_are_not_ordinary_names() {
        for name in [
            "notes.txt:payload",
            "NUL.txt",
            "COM¹.txt",
            "lpt2 .txt",
            "name.",
            "name ",
        ] {
            assert!(!ordinary_windows_name(name), "{name}");
        }
        for name in ["notes.txt", "پکیج", "COM10.txt", "archive.part"] {
            assert!(ordinary_windows_name(name), "{name}");
        }
    }
}
