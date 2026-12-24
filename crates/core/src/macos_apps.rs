//! Observe top-level application bundle directory names only. No bundle
//! contents, plist reads, launch services, app data, recursive walk, or launches.
use rustix::fs::{self, CWD, Dir, FileType, Mode, OFlags};
use std::{
    ffi::OsStr,
    io,
    os::fd::OwnedFd,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const ENTRY_LIMIT: usize = 2048;
const MAX_NAME_BYTES: usize = 255;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    System,
    Shared,
    User,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Shared => "Shared",
            Self::User => "User",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Source {
    pub directory: PathBuf,
    pub scope: Scope,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Application {
    pub source: Source,
    /// Exact observed directory name, not a verified bundle identifier.
    pub directory_name: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceStatus {
    Read,
    Missing,
    Unavailable,
    Changed,
    Partial,
    Limited,
}

impl SourceStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "Read",
            Self::Missing => "Not present",
            Self::Unavailable => "Unavailable",
            Self::Changed => "Changed during read",
            Self::Partial => "Partly read",
            Self::Limited => "Limit reached",
        }
    }
}

#[derive(Debug)]
pub struct SourceSummary {
    pub source: Source,
    pub status: SourceStatus,
    pub observed: usize,
    pub skipped: usize,
}

#[derive(Debug)]
pub struct Inventory {
    pub applications: Vec<Application>,
    pub sources: Vec<SourceSummary>,
    pub user_location_unknown: bool,
}

fn valid_absolute(path: &Path) -> bool {
    path.is_absolute()
        && path != Path::new("/")
        && path.as_os_str().len() <= 4096
        && path
            .components()
            .all(|part| matches!(part, Component::RootDir | Component::Normal(_)))
        && path.components().count() <= 64
}

// No link following, including in source ancestors. Never open an app directory.
fn open_source(path: &Path) -> io::Result<OwnedFd> {
    if !valid_absolute(path) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let directory = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut handle = fs::openat(CWD, "/", directory, Mode::empty())?;
    // Require readable ancestor directory handles, but do not enumerate them.
    for part in path.components().skip(1) {
        let Component::Normal(name) = part else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        };
        handle = fs::openat(&handle, name, directory, Mode::empty())?;
    }
    Ok(handle)
}

fn same_directory(left: &fs::Stat, right: &fs::Stat) -> bool {
    (
        left.st_dev,
        left.st_ino,
        left.st_mtime,
        left.st_mtime_nsec,
        left.st_ctime,
        left.st_ctime_nsec,
    ) == (
        right.st_dev,
        right.st_ino,
        right.st_mtime,
        right.st_mtime_nsec,
        right.st_ctime,
        right.st_ctime_nsec,
    )
}

fn bundle_name(name: &[u8]) -> Option<&str> {
    if name.len() > MAX_NAME_BYTES {
        return None;
    }
    let name = std::str::from_utf8(name).ok()?;
    let stem = name.get(..name.len().checked_sub(4)?)?;
    if stem.is_empty()
        || stem.starts_with('.')
        || !name[stem.len()..].eq_ignore_ascii_case(".app")
        || name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    Some(name)
}

fn observe_source(
    source: &Source,
    cancel: &AtomicBool,
    limit: usize,
) -> io::Result<(SourceSummary, Vec<Application>)> {
    let mut summary = SourceSummary {
        source: source.clone(),
        status: SourceStatus::Read,
        observed: 0,
        skipped: 0,
    };
    let handle = match open_source(&source.directory) {
        Ok(handle) => handle,
        Err(error) => {
            summary.status = if error.kind() == io::ErrorKind::NotFound {
                SourceStatus::Missing
            } else {
                SourceStatus::Unavailable
            };
            return Ok((summary, vec![]));
        }
    };
    let before = fs::fstat(&handle)?;
    let mut stream = Dir::new(handle)?;
    let mut results = Vec::new();
    let mut seen = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        if seen == limit {
            summary.status = SourceStatus::Limited;
            break;
        }
        let Some(entry) = stream.read() else {
            break;
        };
        seen += 1;
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                summary.status = SourceStatus::Partial;
                break;
            }
        };
        let raw = entry.file_name().to_bytes();
        if raw == b"." || raw == b".." {
            continue;
        }
        let Some(name) = bundle_name(raw) else {
            continue;
        };
        if entry.file_type() != FileType::Directory {
            summary.skipped += 1;
            continue;
        }
        results.push(Application {
            source: source.clone(),
            directory_name: name.to_owned(),
        });
    }
    let unchanged = fs::fstat(stream.fd()?)
        .ok()
        .is_some_and(|held| same_directory(&before, &held))
        && open_source(&source.directory)
            .and_then(|fd| Ok(fs::fstat(fd)?))
            .ok()
            .is_some_and(|current| same_directory(&before, &current));
    if !unchanged {
        summary.status = SourceStatus::Changed;
        results.clear();
    }
    summary.observed = results.len();
    results.sort_unstable_by(|a, b| a.directory_name.cmp(&b.directory_name));
    Ok((summary, results))
}

fn collect(
    sources: Vec<Source>,
    user_location_unknown: bool,
    cancel: &AtomicBool,
    limit: usize,
) -> io::Result<Inventory> {
    let mut inventory = Inventory {
        applications: Vec::new(),
        sources: Vec::new(),
        user_location_unknown,
    };
    for source in sources {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        match observe_source(&source, cancel, limit) {
            Ok((summary, entries)) => {
                inventory.applications.extend(entries);
                inventory.sources.push(summary);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => return Err(error),
            Err(_) => inventory.sources.push(SourceSummary {
                source,
                status: SourceStatus::Unavailable,
                observed: 0,
                skipped: 0,
            }),
        }
    }
    Ok(inventory)
}

/// Only these conventional directories, with no recursive traversal.
/// An unavailable or untrusted home location is not replaced by another root.
pub fn inventory(home: Option<&OsStr>, cancel: &AtomicBool) -> io::Result<Inventory> {
    let mut sources = vec![
        Source {
            directory: "/Applications".into(),
            scope: Scope::Shared,
        },
        Source {
            directory: "/System/Applications".into(),
            scope: Scope::System,
        },
    ];
    let user = home
        .map(Path::new)
        .filter(|p| valid_absolute(p))
        .map(|p| p.join("Applications"));
    let unknown = user.is_none();
    if let Some(directory) = user
        && !sources.iter().any(|s| s.directory == directory)
    {
        sources.push(Source {
            directory,
            scope: Scope::User,
        });
    }
    collect(sources, unknown, cancel, ENTRY_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs as stdfs, os::unix::fs::symlink};

    #[test]
    fn only_top_level_app_directories_and_no_follow() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let selected = root.join("Applications");
        let outside = root.join("outside");
        stdfs::create_dir(&selected).unwrap();
        stdfs::create_dir(&outside).unwrap();
        for name in ["پیرا.app", "Another.APP", "NotApp", ".Hidden.app"] {
            stdfs::create_dir(selected.join(name)).unwrap();
        }
        stdfs::create_dir(selected.join("NotApp/Nested.app")).unwrap();
        stdfs::create_dir(outside.join("Outside.app")).unwrap();
        stdfs::write(selected.join("File.app"), b"not a directory").unwrap();
        symlink(&outside, selected.join("Alias.app")).unwrap();
        symlink(&selected, root.join("Link")).unwrap();
        let source = |directory| Source {
            directory,
            scope: Scope::User,
        };
        let report = collect(
            vec![
                source(selected),
                source(root.join("Link")),
                source(root.join("Absent")),
            ],
            false,
            &AtomicBool::new(false),
            ENTRY_LIMIT,
        )
        .unwrap();
        assert_eq!(
            report
                .applications
                .iter()
                .map(|a| a.directory_name.as_str())
                .collect::<Vec<_>>(),
            ["Another.APP", "پیرا.app"]
        );
        assert_eq!(report.sources[0].status, SourceStatus::Read);
        assert_eq!(report.sources[0].skipped, 2);
        assert_eq!(report.sources[1].status, SourceStatus::Unavailable);
        assert_eq!(report.sources[2].status, SourceStatus::Missing);
        assert!(outside.join("Outside.app").is_dir());
    }

    #[test]
    fn budget_cancel_and_untrusted_names() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        for i in 0..5 {
            stdfs::create_dir(root.join(format!("app{i}.app"))).unwrap();
        }
        let source = Source {
            directory: root,
            scope: Scope::User,
        };
        let report = collect(vec![source.clone()], false, &AtomicBool::new(false), 1).unwrap();
        assert_eq!(report.sources[0].status, SourceStatus::Limited);
        assert!(report.applications.len() <= 1);
        assert_eq!(
            collect(vec![source], false, &AtomicBool::new(true), 1)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert!(bundle_name(b"bad\xff.app").is_none());
        assert!(bundle_name("unsafe\u{202e}.app".as_bytes()).is_none());
        assert!(bundle_name(b".app").is_none());
        assert!(bundle_name("آزمایش.app".as_bytes()).is_some());
    }
}
