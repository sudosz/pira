//! Hold the selected Linux repository directory across review and child execution.
use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
use std::{
    fs::{File, Metadata},
    io::{self, Read},
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Component, Path, PathBuf},
};

use super::invalid;

const MAX_CONFIG: u64 = 64 * 1024;

fn proc_fd(file: &File) -> PathBuf {
    PathBuf::from(format!(
        "/proc/{}/fd/{}",
        std::process::id(),
        file.as_raw_fd()
    ))
}

fn same_config(a: &Metadata, b: &Metadata) -> bool {
    a.is_file()
        && b.is_file()
        && a.dev() == b.dev()
        && a.ino() == b.ino()
        && a.len() == b.len()
        && (a.mtime(), a.mtime_nsec()) == (b.mtime(), b.mtime_nsec())
        && (a.ctime(), a.ctime_nsec()) == (b.ctime(), b.ctime_nsec())
}

pub(super) struct Repository {
    directory: File,
}

impl Repository {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        if !path.is_absolute()
            || path == Path::new("/")
            || path
                .components()
                .any(|component| matches!(component, Component::ParentDir))
        {
            return Err(invalid(
                "use an absolute local repository path without parent traversal",
            ));
        }
        let directory = File::from(openat2(
            CWD,
            path,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )?);
        Ok(Self { directory })
    }

    pub(super) fn process_path(&self) -> PathBuf {
        // The parent keeps this FD open for the entire run. No FD is inherited.
        // If procfs or parent FD access is unavailable, do not reopen by name.
        proc_fd(&self.directory)
    }

    fn config_handle(&self) -> io::Result<File> {
        Ok(File::from(openat2(
            &self.directory,
            "config",
            OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH
                | ResolveFlags::NO_SYMLINKS
                | ResolveFlags::NO_MAGICLINKS
                | ResolveFlags::NO_XDEV,
        )?))
    }

    pub(super) fn fingerprint(&self) -> io::Result<String> {
        let directory = self.directory.metadata()?;
        // Type-check via O_PATH so opening a device or FIFO as a config never invokes it.
        let handle = self.config_handle()?;
        let metadata = handle.metadata()?;
        if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_CONFIG {
            return Err(invalid("expected a bounded, regular restic config file"));
        }
        let mut config = File::open(proc_fd(&handle))?;
        let mut bytes = Vec::new();
        (&mut config).take(MAX_CONFIG + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != metadata.len()
            || !same_config(&metadata, &config.metadata()?)
            || !same_config(&metadata, &self.config_handle()?.metadata()?)
        {
            return Err(invalid(
                "repository config changed or exceeded the limit during reading",
            ));
        }
        Ok(format!(
            "v1:{:x}:{:x}:{}",
            directory.dev(),
            directory.ino(),
            blake3::hash(&bytes).to_hex()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn pinned_directory_survives_path_replacement_and_rejects_identical_clone() {
        let scratch = tempfile::tempdir().unwrap();
        let repository = scratch.path().join("repo");
        let displaced = scratch.path().join("displaced");
        fs::create_dir(&repository).unwrap();
        fs::write(repository.join("config"), b"same bytes").unwrap();
        let anchor = Repository::open(&repository).unwrap();
        let expected = anchor.fingerprint().unwrap();

        fs::rename(&repository, &displaced).unwrap();
        fs::create_dir(&repository).unwrap();
        fs::write(repository.join("config"), b"same bytes").unwrap();

        assert_ne!(
            Repository::open(&repository)
                .unwrap()
                .fingerprint()
                .unwrap(),
            expected
        );
        assert_eq!(anchor.fingerprint().unwrap(), expected);
        assert_eq!(
            fs::metadata(anchor.process_path()).unwrap().ino(),
            fs::metadata(&displaced).unwrap().ino(),
        );
        fs::write(anchor.process_path().join("synthetic-marker"), b"anchored").unwrap();
        assert!(displaced.join("synthetic-marker").is_file());
        assert!(!repository.join("synthetic-marker").exists());
    }

    #[test]
    fn pinned_directory_refuses_linked_or_overlong_config_and_linked_ancestors() {
        let scratch = tempfile::tempdir().unwrap();
        let repository = scratch.path().join("repo");
        fs::create_dir(&repository).unwrap();
        fs::write(scratch.path().join("config"), b"outside").unwrap();
        let anchor = Repository::open(&repository).unwrap();
        symlink("../config", repository.join("config")).unwrap();
        assert!(anchor.fingerprint().is_err());

        let link = scratch.path().join("link");
        symlink(scratch.path(), &link).unwrap();
        assert!(Repository::open(&link.join("repo")).is_err());

        fs::remove_file(repository.join("config")).unwrap();
        rustix::fs::mkfifoat(CWD, repository.join("config"), Mode::RUSR | Mode::WUSR).unwrap();
        assert_eq!(
            anchor.fingerprint().unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );

        fs::remove_file(repository.join("config")).unwrap();
        fs::write(repository.join("config"), vec![0; MAX_CONFIG as usize + 1]).unwrap();
        assert!(anchor.fingerprint().is_err());
    }
}
