//! Explicit local selection-file I/O. Loading never reads the plan's sources.
use super::{DirectoryStamp, FileStamp, invalid, is_link, open_source, selected_path};
use crate::transfer_plan::TransferIntent;
use std::{fs, io, io::Write, path::Path};

/// Inspect a deliberately selected existing regular plan file without running it.
pub fn read_transfer_plan_file(path: &Path) -> io::Result<TransferIntent> {
    let path = selected_path(path, false)?;
    let metadata = fs::symlink_metadata(&path)?;
    if !metadata.is_file() || is_link(&metadata) {
        return Err(invalid("select a regular plan file"));
    }
    let expected = FileStamp::read(&metadata)?;
    let file = open_source(&path, true)?;
    let opened = file.metadata()?;
    if !opened.is_file() || is_link(&opened) || FileStamp::read(&opened)? != expected {
        return Err(invalid("plan file changed; open it again"));
    }
    let intent = TransferIntent::inspect(&file)?;
    let current = fs::symlink_metadata(selected_path(&path, false)?)?;
    if !current.is_file()
        || is_link(&current)
        || FileStamp::read(&current)? != expected
        || FileStamp::read(&file.metadata()?)? != expected
    {
        return Err(invalid("plan file changed; open it again"));
    }
    Ok(intent)
}

/// Save paths only to a new file in a chosen, existing local directory.
pub fn write_transfer_plan_file(path: &Path, intent: &TransferIntent) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| invalid("choose a new plan filename"))?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| invalid("choose a local plan folder"))?;
    let parent = selected_path(parent, false)?;
    let stamp = DirectoryStamp::read(&parent)?;
    let destination = parent.join(name);
    match fs::symlink_metadata(&destination) {
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "plan filename is occupied",
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let bytes = intent.encode()?;
    let mut staged = tempfile::NamedTempFile::new_in(&parent)?;
    staged.write_all(&bytes)?;
    staged.as_file().sync_all()?;
    stamp.validate(&parent)?;
    staged.persist_noclobber(destination).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_roundtrip_does_not_open_or_create_any_selected_items() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let source = root.join("not-present").join("گزارش.txt");
        let destination = root.join("also-missing");
        let folder = root.join("selected-folder");
        let intent =
            TransferIntent::new(destination.clone(), vec![source.clone(), folder.clone()]).unwrap();
        let plan = root.join("pira-transfer.json");

        write_transfer_plan_file(&plan, &intent).unwrap();
        let saved = fs::read(&plan).unwrap();
        assert_eq!(read_transfer_plan_file(&plan).unwrap(), intent);
        assert!(!source.exists() && !folder.exists() && !destination.exists());
        let other = TransferIntent::new(root.join("different"), vec![source]).unwrap();
        assert_eq!(
            write_transfer_plan_file(&plan, &other).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&plan).unwrap(), saved);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&plan).unwrap().permissions().mode() & 0o077, 0);
        }
    }

    #[test]
    fn plan_reader_refuses_non_files_and_malformed_data() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let broken = root.join("broken.json");
        fs::write(&broken, b"{}").unwrap();
        assert!(read_transfer_plan_file(&broken).is_err());
        assert!(read_transfer_plan_file(&root).is_err());
        assert_eq!(fs::read(&broken).unwrap(), b"{}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link = root.join("link.json");
            symlink(&broken, &link).unwrap();
            assert!(read_transfer_plan_file(&link).is_err());
            let path = root.join("linked-folder");
            symlink(&root, &path).unwrap();
            let intent = TransferIntent::new(root.join("destination"), vec![broken]).unwrap();
            assert!(write_transfer_plan_file(&path.join("new.json"), &intent).is_err());
            assert!(!root.join("new.json").exists());
        }
    }
}
