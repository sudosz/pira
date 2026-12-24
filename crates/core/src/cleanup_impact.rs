//! An explicit, metadata-only look at one cleanup suggestion; never a reclaim estimate.
use crate::plan::CandidateKind;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpaceImpact {
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub hard_links: u64,
}

pub fn inspect(
    root: &Path,
    path: &Path,
    kind: CandidateKind,
    scan_length: u64,
) -> Option<SpaceImpact> {
    if !matches!(
        kind,
        CandidateKind::Cargo
            | CandidateKind::PythonBytecode
            | CandidateKind::NpmContent
            | CandidateKind::VitePrebundle
            | CandidateKind::RuffCache
            | CandidateKind::PytestCache
    ) {
        return None;
    }
    platform(root, path, scan_length)
}

#[cfg(not(target_os = "linux"))]
fn platform(_: &Path, _: &Path, _: u64) -> Option<SpaceImpact> {
    None
}

#[cfg(target_os = "linux")]
fn platform(root: &Path, path: &Path, scan_length: u64) -> Option<SpaceImpact> {
    use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, fstatfs, openat2};
    use std::{fs::File, os::unix::fs::MetadataExt, path::Component};

    let relative = path.strip_prefix(root).ok()?;
    if !root.is_absolute()
        || root
            .components()
            .any(|part| matches!(part, Component::ParentDir))
        || relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let no_links = ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;
    let anchor = openat2(
        CWD,
        root,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        no_links,
    )
    .ok()?;
    let filesystem = fstatfs(&anchor).ok()?.f_type as u32;
    if ![
        0xef53,
        0x9123_683e,
        0x5846_5342,
        0xf2f5_2010,
        0x0102_1994,
        0x794c_7630,
    ]
    .contains(&filesystem)
    {
        return None;
    }
    let file = File::from(
        openat2(
            &anchor,
            relative,
            OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            no_links | ResolveFlags::BENEATH | ResolveFlags::NO_XDEV,
        )
        .ok()?,
    );
    let at_open = file.metadata().ok()?;
    if !at_open.is_file() || at_open.len() != scan_length || at_open.nlink() == 0 {
        return None;
    }
    // st_blocks uses 512-byte units. This is a current sample, not the
    // identity of the originally scanned file or a count of exclusive blocks.
    Some(SpaceImpact {
        logical_bytes: at_open.len(),
        allocated_bytes: at_open.blocks().checked_mul(512)?,
        hard_links: at_open.nlink(),
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::MetadataExt};

    #[test]
    fn allocation_is_metadata_only_and_rejects_ineligible_paths() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("scope");
        fs::create_dir(&root).unwrap();
        let path = root.join("fixture.cpython-312.pyc");
        let file = fs::File::create(&path).unwrap();
        file.set_len(8 * 1024 * 1024).unwrap();
        fs::hard_link(&path, base.join("outside-peer")).unwrap();
        let before = fs::metadata(&path).unwrap();
        assert_eq!(before.nlink(), 2);
        let sample = inspect(&root, &path, CandidateKind::PythonBytecode, before.len()).unwrap();
        assert_eq!(sample.logical_bytes, before.len());
        assert_eq!(sample.allocated_bytes, before.blocks() * 512);
        assert_eq!(sample.hard_links, 2);
        let after = fs::metadata(&path).unwrap();
        assert_eq!(
            (after.ino(), after.atime(), after.atime_nsec()),
            (before.ino(), before.atime(), before.atime_nsec())
        );
        assert!(inspect(&root, &path, CandidateKind::FirefoxHttp, before.len()).is_none());
        assert!(
            inspect(
                &root,
                &path,
                CandidateKind::PythonBytecode,
                before.len() + 1
            )
            .is_none()
        );
        assert!(
            inspect(
                &root,
                &base.join("outside-peer"),
                CandidateKind::PythonBytecode,
                before.len()
            )
            .is_none()
        );
        let link = root.join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(inspect(&root, &link, CandidateKind::PythonBytecode, before.len()).is_none());
    }
}
