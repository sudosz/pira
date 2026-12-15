//! Explicit creation of one new catalog-store directory. No indexing is done here.
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

pub fn proposed_path(raw: &str) -> Option<PathBuf> {
    let path = Path::new(raw);
    let name = path.file_name()?.to_str()?;
    if !path.is_absolute()
        || !raw.ends_with(name)
        || raw.chars().any(char::is_control)
        || path.components().any(|part| match part {
            Component::ParentDir | Component::CurDir => true,
            Component::Normal(part) => part
                .to_str()
                .is_none_or(|part| part.ends_with(['.', ' ']) || part.contains(':')),
            #[cfg(windows)]
            Component::Prefix(prefix) => !matches!(
                prefix.kind(),
                std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
            ),
            _ => false,
        })
    {
        return None;
    }
    Some(path.to_owned())
}

fn is_real_directory(path: &Path) -> io::Result<bool> {
    let metadata = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Ok(false);
        }
    }
    Ok(metadata.is_dir() && !metadata.file_type().is_symlink())
}

pub fn create(proposed: &Path, root: &Path) -> io::Result<PathBuf> {
    let proposed = proposed
        .to_str()
        .and_then(proposed_path)
        .ok_or_else(|| invalid("enter an absolute path to a new folder"))?;
    let parent = proposed
        .parent()
        .ok_or_else(|| invalid("choose a folder inside an existing parent"))?;
    // Check all parent components before resolving the path. Never create through
    // an existing symlink, junction, or other Windows reparse point.
    for ancestor in parent.ancestors() {
        if !is_real_directory(ancestor)? {
            return Err(invalid("the parent must be a real folder, not a link"));
        }
    }
    let parent = parent.canonicalize()?;
    let root = std::path::absolute(root)?;
    if !is_real_directory(&root)? {
        return Err(invalid("the indexed folder must be a real directory"));
    }
    let root = root.canonicalize()?;
    let target = parent.join(
        proposed
            .file_name()
            .ok_or_else(|| invalid("enter a name for the new folder"))?,
    );
    if root == target || root.starts_with(&target) {
        return Err(invalid(
            "the new store must not be or contain the indexed folder",
        ));
    }
    // Deliberately non-recursive. Never adopt/chmod a preexisting directory,
    // regular file, or link, including one created after the UI review.
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&target)?;
    }
    #[cfg(not(unix))]
    fs::create_dir(&target)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_one_empty_child_but_never_adopts_or_changes_existing_paths() {
        let fixture = tempfile::tempdir().unwrap();
        let fixture = fixture.path().canonicalize().unwrap();
        let root = fixture.join("files");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("keep"), b"keep").unwrap();
        // A nested store is supported: core's refresh excludes its subtree.
        let target = root.join("فهرست");
        assert_eq!(create(&target, &root).unwrap(), target);
        assert!(fs::read_dir(&target).unwrap().next().is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&target).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        fs::write(target.join("untouched"), b"untouched").unwrap();
        assert_eq!(
            create(&target, &root).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(target.join("untouched")).unwrap(), b"untouched");
        assert!(create(&root, &root).is_err());
        assert!(create(&fixture, &root).is_err());
        assert!(create(&fixture.join("missing/descendant"), &root).is_err());
        assert!(!fixture.join("missing").exists());
        assert_eq!(fs::read(root.join("keep")).unwrap(), b"keep");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_links_as_target_or_any_parent() {
        use std::os::unix::fs::symlink;
        let fixture = tempfile::tempdir().unwrap();
        let fixture = fixture.path().canonicalize().unwrap();
        let real = fixture.join("real");
        fs::create_dir(&real).unwrap();
        let link = fixture.join("link");
        symlink(&real, &link).unwrap();
        assert!(create(&link, &real).is_err());
        assert!(create(&link.join("store"), &real).is_err());
        fs::create_dir(real.join("sub")).unwrap();
        assert!(create(&link.join("sub/store"), &real).is_err());
        assert!(!real.join("store").exists());
        assert!(!real.join("sub/store").exists());
    }
}
