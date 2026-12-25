//! Bounded, read-only inventory of direct Linux XDG application descriptors.
//! Never resolves or launches Exec, TryExec, or activation targets. Named PNG icons
//! are optionally read from bounded, direct XDG hicolor/pixmaps locations.
use rustix::fs::{self, CWD, Dir, Mode, OFlags, ResolveFlags};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read},
    os::{fd::AsRawFd, unix::ffi::OsStringExt, unix::fs::MetadataExt},
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const MAX_ROOTS: usize = 16;
const MAX_ENTRIES: usize = 2048;
const MAX_READS: usize = 512;
const MAX_BYTES: u64 = 64 * 1024;
const MAX_ICON_BYTES: u64 = 128 * 1024;
const MAX_ICON_LOOKUPS: usize = 4096;
const MAX_ICON_READS: usize = 128;
const ICON_FOLDERS: [&str; 5] = [
    "icons/hicolor/48x48/apps",
    "icons/hicolor/64x64/apps",
    "icons/hicolor/32x32/apps",
    "icons/hicolor/128x128/apps",
    "pixmaps",
];
const LINKS: ResolveFlags = ResolveFlags::NO_SYMLINKS.union(ResolveFlags::NO_MAGICLINKS);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub directory: PathBuf,
    pub user: bool,
}

#[derive(Clone, Debug)]
pub struct Scope {
    sources: Vec<Source>,
    limited: bool,
    invalid: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Application {
    pub source: Source,
    pub desktop_id: String,
    pub name: String,
    pub hidden: bool,
    pub no_display: bool,
    pub duplicate_id: bool,
    /// Checked, size-limited PNG artwork; absent for unsupported icons.
    pub icon_png: Option<Arc<[u8]>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceStatus {
    Read,
    Missing,
    Unavailable,
    Partial,
    Limited,
}

#[derive(Debug)]
pub struct SourceSummary {
    pub source: Source,
    pub status: SourceStatus,
    pub observed: usize,
    pub skipped: usize,
    pub subdirectories: usize,
}

#[derive(Debug)]
pub struct Inventory {
    pub applications: Vec<Application>,
    pub sources: Vec<SourceSummary>,
    pub limited: bool,
    pub invalid_sources: usize,
}

fn valid_base(path: &Path) -> bool {
    path.is_absolute()
        && path != Path::new("/")
        && !path.components().any(|p| matches!(p, Component::ParentDir))
        && path.as_os_str().len() <= 4096
}

/// Absolute XDG data roots only, never infer paths from descriptor contents.
pub fn scope(home: Option<&OsStr>, data_home: Option<&OsStr>, data_dirs: Option<&OsStr>) -> Scope {
    let mut result = Scope {
        sources: vec![],
        limited: false,
        invalid: 0,
    };
    let mut seen = BTreeSet::new();
    let home_data = home
        .map(PathBuf::from)
        .filter(|p| valid_base(p))
        .map(|p| p.join(".local/share"));
    let user = match data_home.filter(|p| !p.is_empty()).map(PathBuf::from) {
        Some(path) if valid_base(&path) => Some(path),
        Some(_) => {
            result.invalid += 1;
            home_data
        }
        None => home_data,
    };
    let defaults = OsStr::new("/usr/local/share:/usr/share");
    let shared = data_dirs.filter(|p| !p.is_empty()).unwrap_or(defaults);
    for (index, (base, user)) in user
        .into_iter()
        .map(|path| (path, true))
        .chain(std::env::split_paths(shared).map(|path| (path, false)))
        .enumerate()
    {
        if index >= 64 {
            result.limited = true;
            break;
        }
        if !valid_base(&base) {
            result.invalid += 1;
            continue;
        }
        let directory = base.join("applications");
        if !seen.insert(directory.clone()) {
            continue;
        }
        if result.sources.len() == MAX_ROOTS {
            result.limited = true;
            break;
        }
        result.sources.push(Source { directory, user });
    }
    result
}

#[derive(Debug, PartialEq, Eq)]
struct Descriptor {
    name: String,
    icon_name: Option<String>,
    hidden: bool,
    no_display: bool,
}

fn display_name(value: &str) -> Option<String> {
    // Interpret only the safe desktop-entry space/backslash escapes. Never
    // accept multi-line/control or directional-override labels from a file.
    let mut chars = value.chars();
    let mut result = String::new();
    while let Some(ch) = chars.next() {
        let ch = if ch == '\\' {
            match chars.next()? {
                's' => ' ',
                '\\' => '\\',
                _ => return None,
            }
        } else {
            ch
        };
        if ch.is_control()
            || matches!(ch, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            return None;
        }
        result.push(ch);
        if result.len() > 512 {
            return None;
        }
    }
    let result = result.trim().to_owned();
    (!result.is_empty()).then_some(result)
}

fn parse(bytes: &[u8]) -> Option<Descriptor> {
    if bytes.contains(&0) {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let mut found = false;
    let mut active = false;
    let mut keys = BTreeSet::new();
    let mut name = None;
    let mut icon_name = None;
    let mut app = false;
    let mut exec = false;
    let mut dbus = false;
    let mut hidden = false;
    let mut no_display = false;
    let boolean = |v| match v {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    };
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            if !line.ends_with(']') {
                return None;
            }
            active = line == "[Desktop Entry]";
            if active && found {
                return None;
            }
            found |= active;
            continue;
        }
        if !active {
            continue;
        }
        let (key, value) = line.split_once('=')?;
        let key = key.trim();
        let v = value.trim();
        if key.is_empty() || !keys.insert(key) {
            return None;
        }
        match key {
            "Type" => app = v == "Application",
            "Name" => name = Some(display_name(v)?),
            "Exec" => exec = !v.is_empty(),
            "DBusActivatable" => dbus = boolean(v)?,
            "Hidden" => hidden = boolean(v)?,
            "NoDisplay" => no_display = boolean(v)?,
            "Icon" => icon_name = named_icon(v),
            // Localized names, TryExec, actions and all paths remain inert.
            _ => {}
        }
    }
    if found && app && (exec || dbus) {
        Some(Descriptor {
            name: name?,
            icon_name,
            hidden,
            no_display,
        })
    } else {
        None
    }
}

fn open_root(path: &Path) -> io::Result<File> {
    Ok(File::from(fs::openat2(
        CWD,
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
        LINKS,
    )?))
}

fn read_bounded(
    root: &File,
    name: &OsStr,
    max: u64,
    icon_reads: Option<&mut usize>,
) -> io::Result<Option<Vec<u8>>> {
    // First pin metadata: never open a device, FIFO or link for reading.
    let pin = File::from(fs::openat2(
        root,
        name,
        OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        LINKS | ResolveFlags::BENEATH | ResolveFlags::NO_XDEV,
    )?);
    let before = pin.metadata()?;
    if !before.is_file() || before.len() > max || before.nlink() != 1 {
        return Ok(None);
    }
    if let Some(reads) = icon_reads {
        if *reads >= MAX_ICON_READS {
            return Ok(None);
        }
        *reads += 1;
    }
    let proc_path = format!("/proc/self/fd/{}", pin.as_raw_fd());
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = match fs::open(proc_path.as_str(), flags | OFlags::NOATIME, Mode::empty()) {
        // Ordinary read is allowed for system-owned application metadata only.
        Err(rustix::io::Errno::PERM) => fs::open(proc_path.as_str(), flags, Mode::empty())?,
        result => result?,
    };
    let file = File::from(fd);
    let mut data = Vec::new();
    (&file).take(max + 1).read_to_end(&mut data)?;
    let after = file.metadata()?;
    let current = File::from(fs::openat2(
        root,
        name,
        OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        LINKS | ResolveFlags::BENEATH | ResolveFlags::NO_XDEV,
    )?)
    .metadata()?;
    let stamp = |m: &std::fs::Metadata| {
        (
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
            m.mode(),
            m.nlink(),
        )
    };
    if data.len() as u64 > max
        || stamp(&before) != stamp(&after)
        || stamp(&before) != stamp(&current)
    {
        return Ok(None);
    }
    Ok(Some(data))
}

fn read_descriptor(root: &File, name: &OsStr) -> io::Result<Option<Descriptor>> {
    Ok(read_bounded(root, name, MAX_BYTES, None)?.and_then(|data| parse(&data)))
}

fn named_icon(value: &str) -> Option<String> {
    let stem = value.strip_suffix(".png").unwrap_or(value);
    if stem.is_empty()
        || stem.len() > 128
        || !stem.as_bytes()[0].is_ascii_alphanumeric()
        || !stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return None;
    }
    Some(format!("{stem}.png"))
}

fn bounded_png(data: &[u8]) -> bool {
    // Inspect the fixed PNG signature and IHDR before handing bytes to the
    // image decoder. No SVG, file-path, URL or unbounded pixel allocation.
    if data.len() < 33 || &data[..8] != b"\x89PNG\r\n\x1a\n" || &data[8..16] != b"\0\0\0\rIHDR" {
        return false;
    }
    let dimensions = |range: std::ops::Range<usize>| {
        u32::from_be_bytes(data[range].try_into().expect("four IHDR bytes"))
    };
    (1..=192).contains(&dimensions(16..20)) && (1..=192).contains(&dimensions(20..24))
}

fn local_root(root: &File) -> bool {
    fs::fstatfs(root).is_ok_and(|s| {
        matches!(
            s.f_type as u32,
            0xef53 | 0x9123_683e | 0x5846_5342 | 0xf2f5_2010 | 0x0102_1994 | 0x794c_7630
        )
    })
}

struct Icons {
    directories: Vec<File>,
    cache: BTreeMap<String, Option<Arc<[u8]>>>,
    lookups: usize,
    reads: usize,
}

impl Icons {
    fn new(sources: &[Source]) -> Self {
        let directories = sources
            .iter()
            .filter_map(|source| source.directory.parent())
            .flat_map(|base| ICON_FOLDERS.iter().map(move |folder| base.join(folder)))
            .filter_map(|folder| open_root(&folder).ok())
            .filter(local_root)
            .collect();
        Self {
            directories,
            cache: BTreeMap::new(),
            lookups: 0,
            reads: 0,
        }
    }

    fn get(&mut self, name: Option<String>, cancel: &AtomicBool) -> Option<Arc<[u8]>> {
        let name = name?;
        if let Some(value) = self.cache.get(&name) {
            return value.clone();
        }
        let mut result = None;
        for root in &self.directories {
            if self.lookups >= MAX_ICON_LOOKUPS
                || self.reads >= MAX_ICON_READS
                || cancel.load(Ordering::Relaxed)
            {
                break;
            }
            self.lookups += 1;
            // read_bounded first pins regular metadata and rejects links, devices,
            // mount crossings and changed files, before reading the exact bytes.
            if let Ok(Some(data)) = read_bounded(
                root,
                OsStr::new(&name),
                MAX_ICON_BYTES,
                Some(&mut self.reads),
            ) {
                if bounded_png(&data) {
                    result = Some(Arc::from(data));
                    break;
                }
            }
        }
        self.cache.insert(name, result.clone());
        result
    }
}

fn cancelled(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::ErrorKind::Interrupted.into())
    } else {
        Ok(())
    }
}

pub fn inventory(scope: Scope, cancel: &AtomicBool) -> io::Result<Inventory> {
    let mut result = Inventory {
        applications: vec![],
        sources: vec![],
        limited: scope.limited,
        invalid_sources: scope.invalid,
    };
    let mut entries = 0;
    let mut reads = 0;
    let mut icons = Icons::new(&scope.sources);
    for source in scope.sources.into_iter().take(MAX_ROOTS) {
        cancelled(cancel)?;
        let mut summary = SourceSummary {
            source: source.clone(),
            status: SourceStatus::Read,
            observed: 0,
            skipped: 0,
            subdirectories: 0,
        };
        let start = result.applications.len();
        if entries >= MAX_ENTRIES || reads >= MAX_READS {
            summary.status = SourceStatus::Limited;
            result.limited = true;
        } else if !valid_base(&source.directory)
            || source.directory.file_name() != Some(OsStr::new("applications"))
        {
            summary.status = SourceStatus::Unavailable;
        } else {
            match open_root(&source.directory) {
                Err(e) => {
                    summary.status = if e.kind() == io::ErrorKind::NotFound {
                        SourceStatus::Missing
                    } else {
                        SourceStatus::Unavailable
                    }
                }
                Ok(root) => {
                    let local = fs::fstatfs(&root).is_ok_and(|s| {
                        matches!(
                            s.f_type as u32,
                            0xef53
                                | 0x9123_683e
                                | 0x5846_5342
                                | 0xf2f5_2010
                                | 0x0102_1994
                                | 0x794c_7630
                        )
                    });
                    if !local {
                        summary.status = SourceStatus::Unavailable;
                    } else if let Ok(dir) = Dir::read_from(&root) {
                        for entry in dir {
                            cancelled(cancel)?;
                            let item = match entry {
                                Ok(item) => item,
                                Err(_) => {
                                    summary.status = SourceStatus::Partial;
                                    break;
                                }
                            };
                            let bytes = item.file_name().to_bytes();
                            if bytes == b"." || bytes == b".." {
                                continue;
                            }
                            if entries == MAX_ENTRIES || reads == MAX_READS {
                                summary.status = SourceStatus::Limited;
                                result.limited = true;
                                break;
                            }
                            entries += 1;
                            if item.file_type() == fs::FileType::Directory {
                                summary.subdirectories += 1;
                                continue;
                            }
                            if !bytes.ends_with(b".desktop") {
                                continue;
                            }
                            let name = OsString::from_vec(bytes.to_vec());
                            let Some(id) = name.to_str().filter(|id| id.len() <= 255 && !id.chars().any(|c| c.is_control() || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))) else {
                                summary.skipped += 1; continue;
                            };
                            reads += 1;
                            match read_descriptor(&root, &name) {
                                Ok(Some(row)) => {
                                    result.applications.push(Application {
                                        source: source.clone(),
                                        desktop_id: id.to_owned(),
                                        name: row.name,
                                        hidden: row.hidden,
                                        no_display: row.no_display,
                                        duplicate_id: false,
                                        icon_png: icons.get(row.icon_name, cancel),
                                    });
                                    summary.observed += 1;
                                }
                                _ => summary.skipped += 1,
                            }
                        }
                    } else {
                        summary.status = SourceStatus::Unavailable;
                    }
                    // A replaced source is not the source the user reviewed.
                    let same = root
                        .metadata()
                        .ok()
                        .zip(
                            open_root(&source.directory)
                                .ok()
                                .and_then(|f| f.metadata().ok()),
                        )
                        .is_some_and(|(a, b)| a.dev() == b.dev() && a.ino() == b.ino());
                    if !same {
                        result.applications.truncate(start);
                        summary.skipped += summary.observed;
                        summary.observed = 0;
                        summary.status = SourceStatus::Unavailable;
                    }
                }
            }
        }
        result.sources.push(summary);
    }
    cancelled(cancel)?;
    let mut counts = BTreeMap::new();
    for row in &result.applications {
        *counts.entry(row.desktop_id.clone()).or_insert(0usize) += 1;
    }
    for row in &mut result.applications {
        row.duplicate_id = counts[&row.desktop_id] > 1;
    }
    result.applications.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.desktop_id.cmp(&b.desktop_id))
            .then_with(|| a.source.directory.cmp(&b.source.directory))
    });
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn metadata_only_inventory_preserves_source_identity_and_does_not_follow_links_or_execute() {
        let temp = tempfile::tempdir().unwrap();
        let user = temp.path().join("user/applications");
        let shared = temp.path().join("shared/applications");
        fs::create_dir_all(&user).unwrap();
        fs::create_dir_all(&shared).unwrap();
        let sentinel = temp.path().join("must-not-launch");
        let command = format!(
            "[Desktop Entry]\nType=Application\nName=گزارش\nExec=sh -c 'touch {}'\nIcon=/dev/zero\nTryExec=/dev/zero\n",
            sentinel.display()
        );
        let original = user.join("same.desktop");
        fs::write(&original, &command).unwrap();
        let file = File::open(&original).unwrap();
        file.set_times(std::fs::FileTimes::new().set_accessed(std::time::UNIX_EPOCH))
            .unwrap();
        let before = file.metadata().unwrap();
        fs::write(shared.join("same.desktop"), b"[Desktop Entry]\nType=Application\nName=Shared\nDBusActivatable=true\nNoDisplay=true\n").unwrap();
        fs::write(
            shared.join("bad.desktop"),
            b"[Desktop Entry]\nType=Application\nName=Good\nName=Bad\nExec=x\n",
        )
        .unwrap();
        fs::write(
            shared.join("huge.desktop"),
            vec![b'x'; MAX_BYTES as usize + 1],
        )
        .unwrap();
        symlink(user.join("same.desktop"), shared.join("linked.desktop")).unwrap();
        rustix::fs::mkfifoat(CWD, shared.join("fifo.desktop"), Mode::RUSR | Mode::WUSR).unwrap();
        let linked_base = temp.path().join("linked");
        fs::create_dir(&linked_base).unwrap();
        symlink(&shared, linked_base.join("applications")).unwrap();
        fs::create_dir(shared.join("nested")).unwrap();
        fs::write(
            shared.join("nested/invisible.desktop"),
            b"[Desktop Entry]\nType=Application\nName=Nested\nExec=x\n",
        )
        .unwrap();
        let home = user.parent().unwrap().as_os_str();
        let dirs = std::env::join_paths([
            shared.parent().unwrap(),
            linked_base.as_path(),
            shared.parent().unwrap(),
        ])
        .unwrap();
        let result = inventory(
            scope(None, Some(home), Some(&dirs)),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(result.applications.len(), 2);
        assert!(
            result
                .applications
                .iter()
                .all(|row| row.desktop_id == "same.desktop" && row.duplicate_id)
        );
        assert_eq!(
            result
                .applications
                .iter()
                .find(|row| row.source.user)
                .unwrap()
                .name,
            "گزارش"
        );
        assert!(
            result
                .applications
                .iter()
                .find(|row| !row.source.user)
                .unwrap()
                .no_display
        );
        assert_eq!(result.sources[1].skipped, 4);
        assert_eq!(result.sources.len(), 3);
        assert_eq!(result.sources[2].status, SourceStatus::Unavailable);
        assert_eq!(result.sources[2].observed, 0);
        assert_eq!(result.sources[1].subdirectories, 1);
        assert!(!sentinel.exists());
        assert!(!result.limited);
        let after = file.metadata().unwrap();
        assert_eq!(
            (
                before.dev(),
                before.ino(),
                before.mode(),
                before.len(),
                before.atime(),
                before.atime_nsec(),
                before.mtime(),
                before.mtime_nsec(),
                before.ctime(),
                before.ctime_nsec()
            ),
            (
                after.dev(),
                after.ino(),
                after.mode(),
                after.len(),
                after.atime(),
                after.atime_nsec(),
                after.mtime(),
                after.mtime_nsec(),
                after.ctime(),
                after.ctime_nsec()
            )
        );
        assert_eq!(fs::read_to_string(original).unwrap(), command);
    }

    #[test]
    fn icon_resolution_reads_only_bounded_named_pngs_in_xdg_locations() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("data");
        let descriptors = base.join("applications");
        let icons = base.join(ICON_FOLDERS[0]);
        fs::create_dir_all(&descriptors).unwrap();
        fs::create_dir_all(&icons).unwrap();
        let png: &[u8] = &[
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 8, 29, 99, 248, 207, 192,
            240, 31, 0, 5, 0, 1, 255, 137, 153, 61, 29, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96,
            130,
        ];
        fs::write(icons.join("sample.png"), png).unwrap();
        symlink(icons.join("sample.png"), icons.join("linked.png")).unwrap();
        fs::write(
            icons.join("large.png"),
            vec![0; MAX_ICON_BYTES as usize + 1],
        )
        .unwrap();
        let mut huge = png.to_vec();
        huge[16..20].copy_from_slice(&8192u32.to_be_bytes());
        fs::write(icons.join("huge.png"), huge).unwrap();
        for (name, icon) in [
            ("good", "sample"),
            ("bad", "/dev/zero"),
            ("relative", "../sample"),
            ("linked", "linked"),
            ("large", "large"),
            ("huge", "huge"),
        ] {
            fs::write(
                descriptors.join(format!("{name}.desktop")),
                format!(
                    "[Desktop Entry]\nType=Application\nName={name}\nExec=never-run\nIcon={icon}\n"
                ),
            )
            .unwrap();
        }
        let result = inventory(
            scope(None, Some(base.as_os_str()), Some(base.as_os_str())),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(result.applications.len(), 6);
        for entry in result.applications {
            assert_eq!(
                entry.icon_png.as_deref(),
                (entry.name == "good").then_some(png)
            );
        }
    }

    #[test]
    fn inventory_stops_at_actual_descriptor_budget() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("applications");
        fs::create_dir(&root).unwrap();
        for i in 0..MAX_READS + 1 {
            fs::write(
                root.join(format!("app-{i}.desktop")),
                b"[Desktop Entry]\nType=Application\nName=Fixture\nExec=not-run\n",
            )
            .unwrap();
        }
        let result = inventory(
            Scope {
                sources: vec![Source {
                    directory: root,
                    user: true,
                }],
                limited: false,
                invalid: 0,
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(result.limited);
        assert_eq!(result.applications.len(), MAX_READS);
        assert_eq!(result.sources[0].status, SourceStatus::Limited);
        assert_eq!(result.sources[0].observed, MAX_READS);
        assert_eq!(result.sources[0].skipped, 0);
    }

    #[test]
    fn malformed_values_rejected_and_scope_bounded_without_execution() {
        assert!(parse(b"[Desktop Entry]\nType=Application\nName=App\n").is_none());
        assert!(parse(b"[Desktop Entry]\nType=Application\nName=App\nExec=x\0\n").is_none());
        assert!(parse(b"[Desktop Entry]\nType=Link\nName=App\nExec=x\n").is_none());
        assert!(parse(b"[Desktop Entry]\nType=Application\nName=Bad\\nName\nExec=x\n").is_none());
        assert!(
            parse(b"[Desktop Entry]\nType=Application\nName=App\nExec=x\nHidden=yes\n").is_none()
        );
        let parsed = parse(b"[Desktop Entry]\nType=Application\nName=Good\\sName\nExec=x\nHidden=true\n[Desktop Action Foo]\nName=Ignored\n").unwrap();
        assert_eq!(parsed.name, "Good Name");
        assert!(parsed.hidden);
        let paths = (0..32)
            .map(|i| format!("/data-{i}"))
            .collect::<Vec<_>>()
            .join(":");
        let scoped = scope(
            Some(OsStr::new("/home/fixture")),
            Some(OsStr::new("relative")),
            Some(OsStr::new(&paths)),
        );
        assert!(scoped.limited);
        assert_eq!(scoped.invalid, 1);
        assert_eq!(scoped.sources.len(), MAX_ROOTS);
        assert_eq!(
            scoped.sources[0].directory,
            Path::new("/home/fixture/.local/share/applications")
        );
        assert_eq!(
            inventory(scoped, &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }
}
