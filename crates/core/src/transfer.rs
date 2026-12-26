use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};
#[path = "transfer_sparse.rs"]
mod transfer_sparse;

/// Reserved for durable single-file Move recovery records.
pub const MOVE_RECEIPT_DIR: &str = ".pira-transfer-move";

pub(crate) fn is_move_receipt_component(name: &std::ffi::OsStr) -> bool {
    // Paths displayed with different case can alias on some local filesystems.
    name.eq_ignore_ascii_case(MOVE_RECEIPT_DIR)
}

#[cfg(target_os = "linux")]
#[path = "transfer_linux_range.rs"]
mod transfer_linux_range;

#[derive(Clone, Copy)]
enum CopyStrategy {
    Buffered,
    #[cfg(target_os = "linux")]
    AllowSharedExtents,
}

/// Copy a regular file to a new path; never overwrite or delete the source.
/// Intended for explicitly chosen local destinations, not untrusted directory trees.
pub fn verified_copy(source: &Path, destination: &Path, cancel: &AtomicBool) -> io::Result<u64> {
    verified_copy_inner(
        source,
        destination,
        cancel,
        None,
        CopyStrategy::Buffered,
        |_, _| {},
    )
    .map(|(bytes, _)| bytes)
}

/// Linux-only opt-in: the filesystem may share copy-on-write extents.
/// This is a verified logical copy, not an independent physical duplicate.
#[cfg(target_os = "linux")]
pub fn verified_copy_allow_sharing(
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
) -> io::Result<u64> {
    let source = selected_path(source, false)?;
    let destination = std::path::absolute(destination)?;
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("select a destination file"))?;
    let directory = DirectoryStamp::read(parent)?;
    let stamp = FileStamp::read(&fs::symlink_metadata(&source)?)?;
    verified_copy_inner(
        &source,
        &destination,
        cancel,
        Some((&stamp, &directory)),
        CopyStrategy::AllowSharedExtents,
        |_, _| {},
    )
    .map(|(bytes, _)| bytes)
}

fn verified_copy_inner(
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    expected: Option<(&FileStamp, &DirectoryStamp)>,
    strategy: CopyStrategy,
    mut progress: impl FnMut(CopyPhase, u64),
) -> io::Result<(u64, blake3::Hash)> {
    let m = fs::symlink_metadata(source)?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err(io::Error::other("source must be a regular file"));
    }
    if let Some((expected, _)) = expected
        && (is_link(&m) || &FileStamp::read(&m)? != expected)
    {
        return Err(io::Error::other("source changed after review"));
    }
    match fs::symlink_metadata(destination) {
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination exists",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut input = open_source(source, expected.is_some())?;
    let opened = input.metadata()?;
    if !opened.is_file()
        || (expected.is_some() && is_link(&opened))
        || expected.is_some_and(|(stamp, _)| FileStamp::read(&opened).ok().as_ref() != Some(stamp))
        || opened.len() != m.len()
        || opened.modified().ok() != m.modified().ok()
    {
        return Err(io::Error::other("source changed"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (opened.dev(), opened.ino()) != (m.dev(), m.ino()) {
            return Err(io::Error::other("source identity changed"));
        }
    }
    if let Some((_, directory)) = expected {
        directory.validate(parent)?;
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    let mut sparse_stage = transfer_sparse::SparseStage::from_source(&opened);
    let mut hash = blake3::Hasher::new();
    let mut buffer = [0u8; 65536];
    let mut copied = 0u64;
    progress(CopyPhase::Copying, 0);
    let shared_copy = match strategy {
        CopyStrategy::Buffered => false,
        #[cfg(target_os = "linux")]
        CopyStrategy::AllowSharedExtents => {
            let staged = transfer_linux_range::try_stage(
                &input,
                tmp.as_file_mut(),
                opened.len(),
                cancel,
                |n| progress(CopyPhase::Copying, n),
            )?;
            if !staged {
                progress(CopyPhase::Copying, 0);
            }
            staged
        }
    };
    if shared_copy {
        copied = opened.len();
    } else {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
            }
            let n = input.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
            sparse_stage.write_chunk(&mut tmp, &buffer[..n])?;
            copied += n as u64;
            progress(CopyPhase::Copying, copied);
        }
    }
    let after = input.metadata()?;
    if copied != opened.len()
        || after.len() != opened.len()
        || after.modified().ok() != opened.modified().ok()
    {
        return Err(io::Error::other("source changed during copy"));
    }
    sparse_stage.finish(tmp.as_file(), copied)?;
    tmp.flush()?;
    tmp.as_file().sync_all()?;
    tmp.seek(SeekFrom::Start(0))?;
    #[cfg(target_os = "linux")]
    let expected_hash = if shared_copy {
        transfer_linux_range::source_digest(&mut input, copied, cancel, &mut buffer)?
    } else {
        hash.finalize()
    };
    #[cfg(not(target_os = "linux"))]
    let expected_hash = hash.finalize();
    let mut actual = blake3::Hasher::new();
    let mut verified = 0;
    progress(CopyPhase::Verifying, 0);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = tmp.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        actual.update(&buffer[..n]);
        verified += n as u64;
        progress(CopyPhase::Verifying, verified);
    }
    if verified != copied || actual.finalize() != expected_hash {
        return Err(io::Error::other("copy verification failed"));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    if let Some((expected, directory)) = expected {
        validate_no_links(source)?;
        let current = fs::symlink_metadata(source)?;
        if !current.is_file() || &FileStamp::read(&current)? != expected {
            return Err(io::Error::other("source changed during copy"));
        }
        directory.validate(parent)?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    tmp.persist_noclobber(destination).map_err(|e| e.error)?;
    Ok((copied, expected_hash))
}

fn open_source(path: &Path, reviewed: bool) -> io::Result<File> {
    if reviewed {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use rustix::fs::{Mode, OFlags, open};
            // Do not read an unexpected final link, or block opening a FIFO
            // that replaced the regular file after its metadata was checked.
            return Ok(open(
                path,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )?
            .into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_FLAG_OPEN_REPARSE_POINT: inspect the handle rather than
            // implicitly opening the target of a newly substituted link.
            return fs::OpenOptions::new()
                .read(true)
                .custom_flags(0x0020_0000)
                .open(path);
        }
    }
    File::open(path)
}

#[path = "transfer_verify.rs"]
mod transfer_verify;
pub use transfer_verify::{
    ChecksumAlgorithm, ChecksumReport, VerifyReport, checksum_file, verify_files,
};

#[path = "transfer_selection.rs"]
mod transfer_selection;
pub use transfer_selection::{SelectionEntry, SelectionKind, review_selection};
#[path = "transfer_cut.rs"]
mod transfer_cut;
#[path = "transfer_move.rs"]
mod transfer_move;
pub use transfer_cut::{CutObservation, CutReceipt, CutReview, CutState};
pub use transfer_move::{move_file, move_file_recorded, move_receipt};
#[path = "transfer_report.rs"]
mod transfer_report;
pub use transfer_report::{TransferReport, read_transfer_report, write_transfer_report};

#[path = "transfer_plan_file.rs"]
mod transfer_plan_file;
pub use transfer_plan_file::{read_transfer_plan_file, write_transfer_plan_file};

/// Maximum number of explicit regular files in a copy job.
pub const MAX_COPY_FILES: usize = 256;

#[derive(Debug, PartialEq, Eq)]
struct FileStamp {
    length: u64,
    modified: SystemTime,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    // Unlike mtime, ordinary file writes also change this when mtime is restored.
    #[cfg(unix)]
    changed: (i64, i64),
}

impl FileStamp {
    fn read(metadata: &fs::Metadata) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            length: metadata.len(),
            modified: metadata.modified()?,
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
            #[cfg(unix)]
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }
}

#[cfg_attr(not(windows), derive(Debug, PartialEq, Eq))]
struct DirectoryStamp {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(windows)]
    volume: u64,
    #[cfg(windows)]
    file_index: u64,
    #[cfg(windows)]
    _handle: winapi_util::Handle,
    #[cfg(not(any(unix, windows)))]
    created: Option<SystemTime>,
}

// Review digests bind this representation; include only persistent identity,
// not the process-local handle value that keeps the identity alive.
#[cfg(windows)]
impl std::fmt::Debug for DirectoryStamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectoryStamp")
            .field("volume", &self.volume)
            .field("file_index", &self.file_index)
            .finish()
    }
}

impl DirectoryStamp {
    fn read(path: &Path) -> io::Result<Self> {
        validate_no_links(path)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Creating the private staging file can update the parent metadata
            // presented by a compatibility layer. Compare handle identity,
            // and retain the handle so that the index can't be recycled.
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            let directory = fs::OpenOptions::new()
                .access_mode(0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)?;
            let metadata = directory.metadata()?;
            if !metadata.is_dir() || is_link(&metadata) {
                return Err(invalid(
                    "select an existing non-reparse destination directory",
                ));
            }
            let handle = winapi_util::Handle::from_file(directory);
            let info = winapi_util::file::information(&handle)?;
            let file_index = info.file_index();
            if file_index == 0 {
                return Err(invalid("select a directory with a stable identity"));
            }
            Ok(Self {
                volume: info.volume_serial_number(),
                file_index,
                _handle: handle,
            })
        }
        #[cfg(not(windows))]
        {
            let metadata = fs::symlink_metadata(path)?;
            if !metadata.is_dir() {
                return Err(invalid("select an existing destination directory"));
            }
            #[cfg(unix)]
            use std::os::unix::fs::MetadataExt;
            Ok(Self {
                #[cfg(unix)]
                device: metadata.dev(),
                #[cfg(unix)]
                inode: metadata.ino(),
                #[cfg(not(unix))]
                created: metadata.created().ok(),
            })
        }
    }

    fn validate(&self, path: &Path) -> io::Result<()> {
        let current = Self::read(path)?;
        #[cfg(windows)]
        let changed = (self.volume, self.file_index) != (current.volume, current.file_index);
        #[cfg(not(windows))]
        let changed = self != &current;
        if changed {
            return Err(io::Error::other(
                "destination directory changed after review",
            ));
        }
        Ok(())
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT, including Windows directory junctions.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

fn validate_no_links(path: &Path) -> io::Result<()> {
    let chain: Vec<_> = path.ancestors().collect();
    for part in chain.into_iter().rev().filter(|part| {
        part.components()
            .next_back()
            .is_some_and(|c| !matches!(c, Component::Prefix(_)))
    }) {
        if is_link(&fs::symlink_metadata(part)?) {
            return Err(invalid("a selected path contains a link or reparse point"));
        }
    }
    Ok(())
}

fn selected_path(path: &Path, require_unicode: bool) -> io::Result<PathBuf> {
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(invalid(
            "select an explicit local path without parent components",
        ));
    }
    let path = std::path::absolute(path)?;
    if require_unicode && path.to_str().is_none() {
        return Err(invalid(
            "selected paths must be valid Unicode for the initial job format",
        ));
    }
    validate_no_links(&path)?;
    Ok(path)
}

#[derive(Clone, Debug, Serialize)]
pub struct CopyFile {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub bytes: u64,
    /// Advisory; a newly occupied name is still refused at commit time.
    pub destination_exists_at_review: bool,
}

#[derive(Debug, Serialize)]
pub struct CopyReview {
    pub files: Vec<CopyFile>,
    #[serde(skip)]
    pub folders: Vec<SelectionEntry>,
    pub approval: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyPhase {
    Copying,
    Verifying,
    Finished,
}

#[derive(Clone, Copy, Debug)]
pub struct CopyProgress {
    /// Zero-based index in the review.
    pub index: usize,
    pub total: usize,
    pub phase: CopyPhase,
    /// Counts bytes in this file and phase; no job-wide throughput is implied.
    pub bytes: u64,
    pub total_bytes: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyStatus {
    Copied,
    DestinationExists,
    SourceChanged,
    Failed,
    Cancelled,
}

#[derive(Debug, Serialize)]
pub struct CopyFileResult {
    pub file: CopyFile,
    pub status: CopyStatus,
    pub error: Option<String>,
    #[serde(skip)]
    pub(crate) verified_blake3: Option<blake3::Hash>,
}

#[derive(Debug)]
pub struct CopyFolderResult {
    pub folder: SelectionEntry,
    pub status: CopyStatus,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CopyJobReport {
    #[serde(skip)]
    pub folders: Vec<CopyFolderResult>,
    pub files: Vec<CopyFileResult>,
    pub copied_bytes: u64,
}

impl CopyJobReport {
    pub fn is_complete(&self) -> bool {
        self.files
            .iter()
            .all(|row| row.status == CopyStatus::Copied)
            && self
                .folders
                .iter()
                .all(|row| row.status == CopyStatus::Copied)
    }
}

/// A reviewed, serial copy of explicit regular files into one existing trusted
/// destination directory. Never overwrites, deletes, follows links deliberately,
/// or installs a scheduler. Concurrent hostile replacement of directory
/// ancestors is outside this initial local backend's trust model.
pub struct CopyJob {
    review: CopyReview,
    stamps: Vec<FileStamp>,
    folder_stamps: Vec<DirectoryStamp>,
    occupied_folders: HashSet<PathBuf>,
    directory: PathBuf,
    directory_stamp: DirectoryStamp,
}

impl CopyJob {
    pub fn review(sources: &[PathBuf], destination_directory: &Path) -> io::Result<Self> {
        Self::review_inner(sources, destination_directory, true)
    }

    /// The same guarded review, accepting native filenames that are not Unicode.
    /// Its paths must be reported using a native encoding or display-only text.
    pub fn review_native(sources: &[PathBuf], destination_directory: &Path) -> io::Result<Self> {
        Self::review_inner(sources, destination_directory, false)
    }

    fn review_inner(
        sources: &[PathBuf],
        destination_directory: &Path,
        require_unicode: bool,
    ) -> io::Result<Self> {
        if sources.is_empty() || sources.len() > MAX_COPY_FILES {
            return Err(invalid("select between 1 and 256 regular files"));
        }
        let directory = selected_path(destination_directory, require_unicode)?;
        let directory_stamp = DirectoryStamp::read(&directory)?;
        let mut files = Vec::with_capacity(sources.len());
        let mut stamps = Vec::with_capacity(sources.len());
        let mut names = HashSet::with_capacity(sources.len());
        let mut hash = blake3::Hasher::new();
        hash.update(b"Pira explicit local copy review v3\0");
        let mut bind = |bytes: &[u8]| {
            hash.update(&(bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        };
        bind(format!("{directory_stamp:?}").as_bytes());
        for source in sources {
            let source = selected_path(source, require_unicode)?;
            let metadata = fs::symlink_metadata(&source)?;
            if !metadata.is_file() || is_link(&metadata) {
                return Err(invalid("select regular files only"));
            }
            let name = source
                .file_name()
                .ok_or_else(|| invalid("source has no filename"))?;
            let destination = directory.join(name);
            if source == destination {
                return Err(invalid("source and destination are the same path"));
            }
            if !names.insert(name.to_owned()) {
                return Err(invalid(
                    "two selected files have the same destination filename",
                ));
            }
            let stamp = FileStamp::read(&metadata)?;
            bind(source.as_os_str().as_encoded_bytes());
            bind(destination.as_os_str().as_encoded_bytes());
            bind(format!("{stamp:?}").as_bytes());
            let destination_exists_at_review = match fs::symlink_metadata(&destination) {
                Ok(_) => true,
                Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                Err(error) => return Err(error),
            };
            bind(&[u8::from(destination_exists_at_review)]);
            files.push(CopyFile {
                source,
                destination,
                bytes: stamp.length,
                destination_exists_at_review,
            });
            stamps.push(stamp);
        }
        let approval = hash.finalize().to_hex().to_string();
        Ok(Self {
            review: CopyReview {
                files,
                folders: Vec::new(),
                approval,
            },
            stamps,
            folder_stamps: Vec::new(),
            occupied_folders: HashSet::new(),
            directory,
            directory_stamp,
        })
    }

    /// Review a mixed selection for the interactive transfer window.
    /// Existing destination folders are never merged. Only the files and
    /// folders seen during this review can be created by execution.
    pub fn review_mixed(sources: &[PathBuf], destination: &Path) -> io::Result<Self> {
        let directory = selected_path(destination, false)?;
        let directory_stamp = DirectoryStamp::read(&directory)?;
        let entries = review_selection(sources, &directory)?;
        let mut files = Vec::new();
        let mut stamps = Vec::new();
        let mut folders = Vec::new();
        let mut folder_stamps = Vec::new();
        let mut occupied = HashSet::new();
        for entry in entries {
            let parent = entry
                .destination
                .parent()
                .ok_or_else(|| invalid("missing destination parent"))?;
            let exists = if occupied.contains(parent) {
                true
            } else {
                match fs::symlink_metadata(&entry.destination) {
                    Ok(_) => true,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                    Err(error) => return Err(error),
                }
            };
            validate_no_links(&entry.source)?;
            match entry.kind {
                SelectionKind::Folder => {
                    folder_stamps.push(DirectoryStamp::read(&entry.source)?);
                    if exists {
                        occupied.insert(entry.destination.clone());
                    }
                    folders.push(entry);
                }
                SelectionKind::File(bytes) => {
                    let metadata = fs::symlink_metadata(&entry.source)?;
                    if !metadata.is_file() || is_link(&metadata) || metadata.len() != bytes {
                        return Err(invalid("source changed during review; review again"));
                    }
                    stamps.push(FileStamp::read(&metadata)?);
                    files.push(CopyFile {
                        source: entry.source,
                        destination: entry.destination,
                        bytes,
                        destination_exists_at_review: exists,
                    });
                }
            }
        }
        Ok(Self {
            review: CopyReview {
                files,
                folders,
                // No external approval can invoke this interactive execution path.
                approval: String::new(),
            },
            stamps,
            folder_stamps,
            occupied_folders: occupied,
            directory,
            directory_stamp,
        })
    }

    pub fn review_report(&self) -> &CopyReview {
        &self.review
    }

    pub fn folder_will_be_skipped(&self, folder: &SelectionEntry) -> bool {
        self.occupied_folders.contains(&folder.destination)
    }

    pub fn file_count(&self) -> usize {
        self.review.files.len()
    }

    pub fn execute(
        &self,
        cancel: &AtomicBool,
        mut progress: impl FnMut(CopyProgress),
    ) -> CopyJobReport {
        let total = self.file_count();
        let mut report = CopyJobReport {
            files: Vec::with_capacity(total),
            folders: Vec::with_capacity(self.review.folders.len()),
            copied_bytes: 0,
        };
        let cancelled = || cancel.load(Ordering::Relaxed);
        // A child may only use the chosen original destination, or a parent
        // exclusively created by this execution. Never merge an existing tree.
        let mut ready = HashMap::new();
        for (folder, source_stamp) in self.review.folders.iter().zip(&self.folder_stamps) {
            let result = if cancelled() {
                Err((CopyStatus::Cancelled, None))
            } else if self.folder_will_be_skipped(folder) {
                Err((
                    CopyStatus::DestinationExists,
                    Some(
                        "Destination was occupied at review; review again to include this folder."
                            .into(),
                    ),
                ))
            } else if let Err(error) = source_stamp.validate(&folder.source) {
                Err((CopyStatus::SourceChanged, Some(error.to_string())))
            } else {
                let make = || {
                    self.directory_stamp.validate(&self.directory)?;
                    let (parent, stamp) = self.reviewed_parent(&folder.destination, &ready)?;
                    stamp.validate(parent)?;
                    if cancelled() {
                        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::DirBuilderExt;
                        fs::DirBuilder::new()
                            .mode(0o700)
                            .create(&folder.destination)?;
                    }
                    #[cfg(not(unix))]
                    fs::create_dir(&folder.destination)?;
                    DirectoryStamp::read(&folder.destination)
                };
                make().map_err(|error| {
                    let status = match error.kind() {
                        io::ErrorKind::AlreadyExists => CopyStatus::DestinationExists,
                        io::ErrorKind::Interrupted if cancelled() => CopyStatus::Cancelled,
                        _ => CopyStatus::Failed,
                    };
                    (status, Some(error.to_string()))
                })
            };
            let (status, error) = match result {
                Ok(stamp) => {
                    ready.insert(folder.destination.clone(), stamp);
                    (CopyStatus::Copied, None)
                }
                Err(error) => error,
            };
            report.folders.push(CopyFolderResult {
                folder: folder.clone(),
                status,
                error,
            });
        }
        for (index, (file, stamp)) in self.review.files.iter().zip(&self.stamps).enumerate() {
            let mut emit = |phase, bytes| {
                progress(CopyProgress {
                    index,
                    total,
                    phase,
                    bytes,
                    total_bytes: file.bytes,
                })
            };
            let (status, error, bytes, verified_blake3) = if cancelled() {
                (CopyStatus::Cancelled, None, 0, None)
            } else if file.destination_exists_at_review {
                (
                    CopyStatus::DestinationExists,
                    Some(
                        "Destination was occupied at review; review again to include this file."
                            .into(),
                    ),
                    0,
                    None,
                )
            } else if let Err(error) = self.directory_stamp.validate(&self.directory) {
                (CopyStatus::Failed, Some(error.to_string()), 0, None)
            } else if let Ok((_, parent_stamp)) = self.reviewed_parent(&file.destination, &ready) {
                let current = validate_no_links(&file.source)
                    .and_then(|()| fs::symlink_metadata(&file.source))
                    .and_then(|metadata| {
                        if !metadata.is_file() || is_link(&metadata) {
                            return Err(invalid("source is no longer a regular file"));
                        }
                        FileStamp::read(&metadata)
                    });
                match current {
                    Ok(current) if &current == stamp => {
                        match verified_copy_inner(
                            &file.source,
                            &file.destination,
                            cancel,
                            Some((stamp, parent_stamp)),
                            CopyStrategy::Buffered,
                            &mut emit,
                        ) {
                            Ok((bytes, digest)) => (CopyStatus::Copied, None, bytes, Some(digest)),
                            Err(error)
                                if cancelled() && error.kind() == io::ErrorKind::Interrupted =>
                            {
                                (CopyStatus::Cancelled, None, 0, None)
                            }
                            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (
                                CopyStatus::DestinationExists,
                                Some(error.to_string()),
                                0,
                                None,
                            ),
                            Err(error) => (CopyStatus::Failed, Some(error.to_string()), 0, None),
                        }
                    }
                    Ok(_) => (
                        CopyStatus::SourceChanged,
                        Some("source changed after review".into()),
                        0,
                        None,
                    ),
                    Err(error) => (CopyStatus::SourceChanged, Some(error.to_string()), 0, None),
                }
            } else {
                (
                    CopyStatus::Failed,
                    Some("parent folder was not created; existing folders are not merged".into()),
                    0,
                    None,
                )
            };
            report.copied_bytes = report.copied_bytes.saturating_add(bytes);
            report.files.push(CopyFileResult {
                file: file.clone(),
                status,
                error,
                verified_blake3,
            });
            emit(CopyPhase::Finished, bytes);
        }
        report
    }

    fn reviewed_parent<'a, 'b>(
        &'a self,
        target: &'b Path,
        ready: &'a HashMap<PathBuf, DirectoryStamp>,
    ) -> io::Result<(&'b Path, &'a DirectoryStamp)> {
        let parent = target
            .parent()
            .ok_or_else(|| invalid("missing destination parent"))?;
        let stamp = if parent == self.directory {
            &self.directory_stamp
        } else {
            ready.get(parent).ok_or_else(|| {
                invalid("parent folder was not created; existing folders are not merged")
            })?
        };
        Ok((parent, stamp))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, Vec<PathBuf>, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let from = root.join("from");
        let to = root.join("to");
        fs::create_dir(&from).unwrap();
        fs::create_dir(&to).unwrap();
        let sources = vec![from.join("اول.txt"), from.join("second.txt")];
        fs::write(&sources[0], b"first").unwrap();
        fs::write(&sources[1], b"second").unwrap();
        (temp, sources, to)
    }

    #[test]
    fn directory_stamp_survives_staging_but_rejects_replacement() {
        let temp = tempfile::tempdir().unwrap();
        // The system temp location can itself be a symlink (e.g. /var
        // on macOS). Exercise identity on a real, explicitly selected path
        // without changing the production rejection of linked ancestors.
        let root = temp.path().canonicalize().unwrap();
        let path = root.join("destination");
        fs::create_dir(&path).unwrap();
        let stamp = DirectoryStamp::read(&path).unwrap();
        let stage = tempfile::NamedTempFile::new_in(&path).unwrap();
        stamp.validate(&path).unwrap();
        drop(stage);
        fs::rename(&path, root.join("original")).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(stamp.validate(&path).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn directory_stamp_rejects_linked_ancestors() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let original = root.join("original");
        let alias = root.join("alias");
        fs::create_dir_all(original.join("destination")).unwrap();
        std::os::unix::fs::symlink(&original, &alias).unwrap();

        assert!(DirectoryStamp::read(&original.join("destination")).is_ok());
        let error = DirectoryStamp::read(&alias.join("destination")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(
            error.to_string(),
            "a selected path contains a link or reparse point"
        );
    }

    #[test]
    fn mixed_copy_keeps_empty_folders_and_refuses_late_folder_collision() {
        let (_temp, sources, to) = fixture();
        let tree = sources[0].with_file_name("tree");
        let clash = sources[0].with_file_name("clash");
        fs::create_dir_all(tree.join("empty")).unwrap();
        fs::create_dir_all(clash.join("do-not-create")).unwrap();
        fs::write(tree.join("nested.txt"), b"nested").unwrap();
        fs::write(clash.join("same.txt"), b"selected").unwrap();
        let job =
            CopyJob::review_mixed(&[tree.clone(), sources[0].clone(), clash.clone()], &to).unwrap();
        assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
        fs::create_dir(to.join("clash")).unwrap();
        fs::write(to.join("clash/same.txt"), b"existing").unwrap();
        let report = job.execute(&AtomicBool::new(false), |_| {});
        assert!(!report.is_complete());
        assert_eq!(fs::read(to.join("tree/nested.txt")).unwrap(), b"nested");
        assert!(to.join("tree/empty").is_dir());
        assert_eq!(fs::read(to.join("اول.txt")).unwrap(), b"first");
        assert_eq!(fs::read(to.join("clash/same.txt")).unwrap(), b"existing");
        assert!(!to.join("clash/do-not-create").exists());
        assert_eq!(fs::read(clash.join("same.txt")).unwrap(), b"selected");
        assert!(
            report
                .folders
                .iter()
                .any(|row| row.status == CopyStatus::DestinationExists)
        );
    }

    #[test]
    fn mixed_copy_never_creates_a_folder_on_pre_cancel() {
        let (_temp, sources, to) = fixture();
        let empty = sources[0].with_file_name("empty");
        fs::create_dir(&empty).unwrap();
        let job = CopyJob::review_mixed(&[empty], &to).unwrap();
        let report = job.execute(&AtomicBool::new(true), |_| {});
        assert!(!report.is_complete());
        assert_eq!(report.folders[0].status, CopyStatus::Cancelled);
        assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
        let report = job.execute(&AtomicBool::new(false), |_| {});
        assert!(report.is_complete());
        assert!(to.join("empty").is_dir());
    }

    #[test]
    fn review_is_read_only_and_copy_continues_past_late_collision() {
        let (_temp, sources, to) = fixture();
        let job = CopyJob::review(&sources, &to).unwrap();
        assert_eq!(job.review_report().files[0].bytes, 5);
        assert_eq!(
            job.review_report().approval,
            CopyJob::review(&sources, &to)
                .unwrap()
                .review_report()
                .approval
        );
        assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
        fs::write(to.join("اول.txt"), b"keep the existing file").unwrap();
        let mut steps = Vec::new();
        let report = job.execute(&AtomicBool::new(false), |step| steps.push(step));
        assert!(!report.is_complete());
        assert_eq!(report.copied_bytes, 6);
        assert_eq!(report.files[0].status, CopyStatus::DestinationExists);
        assert_eq!(report.files[1].status, CopyStatus::Copied);
        assert_eq!(
            fs::read(to.join("اول.txt")).unwrap(),
            b"keep the existing file"
        );
        assert_eq!(fs::read(to.join("second.txt")).unwrap(), b"second");
        assert_eq!(fs::read(&sources[0]).unwrap(), b"first");
        assert!(
            steps
                .iter()
                .any(|step| step.index == 1 && step.phase == CopyPhase::Verifying)
        );
        assert_eq!(
            steps
                .iter()
                .filter(|step| step.phase == CopyPhase::Finished)
                .count(),
            2
        );
    }

    #[test]
    fn occupied_paths_stay_skipped_until_fresh_review() {
        let (_temp, sources, to) = fixture();
        let occupied_file = to.join("اول.txt");
        fs::write(&occupied_file, b"existing").unwrap();
        let legacy = CopyJob::review(&sources, &to).unwrap();
        assert!(legacy.review_report().files[0].destination_exists_at_review);
        let folder = sources[0].with_file_name("folder");
        fs::create_dir_all(folder.join("inner")).unwrap();
        fs::write(folder.join("inner/payload"), b"nested").unwrap();
        let occupied_folder = to.join("folder");
        fs::create_dir(&occupied_folder).unwrap();
        let selection = [sources[0].clone(), folder];
        let job = CopyJob::review_mixed(&selection, &to).unwrap();
        assert!(
            job.review_report()
                .folders
                .iter()
                .all(|row| job.folder_will_be_skipped(row))
        );
        assert!(
            job.review_report()
                .files
                .iter()
                .all(|row| row.destination_exists_at_review)
        );
        fs::remove_file(&occupied_file).unwrap();
        fs::remove_dir(&occupied_folder).unwrap();
        let fresh = CopyJob::review(&sources, &to).unwrap();
        assert_ne!(
            legacy.review_report().approval,
            fresh.review_report().approval
        );
        assert_eq!(
            legacy.execute(&AtomicBool::new(false), |_| {}).files[0].status,
            CopyStatus::DestinationExists
        );
        assert!(!occupied_file.exists());
        let report = job.execute(&AtomicBool::new(false), |_| {});
        assert_eq!(report.copied_bytes, 0);
        assert!(
            report
                .folders
                .iter()
                .all(|row| row.status == CopyStatus::DestinationExists)
        );
        assert!(
            report
                .files
                .iter()
                .all(|row| row.status == CopyStatus::DestinationExists)
        );
        assert!(!occupied_file.exists());
        assert!(!occupied_folder.exists());
        assert!(
            CopyJob::review_mixed(&selection, &to)
                .unwrap()
                .execute(&AtomicBool::new(false), |_| {})
                .is_complete()
        );
        assert_eq!(fs::read(occupied_file).unwrap(), b"first");
        assert_eq!(
            fs::read(occupied_folder.join("inner/payload")).unwrap(),
            b"nested"
        );
    }

    #[test]
    fn cancel_during_first_file_verification_leaves_no_final_or_partial_file() {
        let (_temp, sources, to) = fixture();
        let job = CopyJob::review(&sources, &to).unwrap();
        let cancel = AtomicBool::new(false);
        let report = job.execute(&cancel, |step| {
            if step.index == 0 && step.phase == CopyPhase::Verifying {
                cancel.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!(report.copied_bytes, 0);
        assert!(
            report
                .files
                .iter()
                .all(|file| file.status == CopyStatus::Cancelled)
        );
        assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
        assert_eq!(fs::read(&sources[0]).unwrap(), b"first");
        assert_eq!(fs::read(&sources[1]).unwrap(), b"second");
    }

    #[test]
    fn changed_source_and_ambiguous_selections_are_rejected() {
        let (_temp, sources, to) = fixture();
        assert!(CopyJob::review(&[], &to).is_err());
        assert!(CopyJob::review(&[sources[0].clone(), sources[0].clone()], &to).is_err());
        assert!(CopyJob::review(&sources, sources[0].parent().unwrap()).is_err());
        let job = CopyJob::review(&sources, &to).unwrap();
        fs::write(&sources[0], b"changed after review").unwrap();
        assert_ne!(
            job.review_report().approval,
            CopyJob::review(&sources, &to)
                .unwrap()
                .review_report()
                .approval
        );
        let report = job.execute(&AtomicBool::new(false), |_| {});
        assert_eq!(report.files[0].status, CopyStatus::SourceChanged);
        assert_eq!(report.files[1].status, CopyStatus::Copied);
        assert!(!to.join("اول.txt").exists());
        assert_eq!(fs::read(&sources[0]).unwrap(), b"changed after review");
    }

    #[cfg(unix)]
    #[test]
    fn same_length_edit_with_original_mtime_requires_new_review() {
        let (_temp, sources, to) = fixture();
        let source = &sources[0];
        let file = fs::OpenOptions::new().write(true).open(source).unwrap();
        let time = SystemTime::UNIX_EPOCH;
        file.set_times(fs::FileTimes::new().set_modified(time))
            .unwrap();
        let before = FileStamp::read(&file.metadata().unwrap()).unwrap();
        assert_eq!(before.modified, time);
        let job = CopyJob::review(&sources, &to).unwrap();

        // Allow the filesystem clock to leave the original ctime tick.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        fs::write(source, b"other").unwrap();
        file.set_times(fs::FileTimes::new().set_modified(time))
            .unwrap();
        let after = FileStamp::read(&file.metadata().unwrap()).unwrap();
        assert_eq!(
            (before.length, before.modified),
            (after.length, after.modified)
        );
        assert_eq!((before.device, before.inode), (after.device, after.inode));
        assert_ne!(before.changed, after.changed);

        let fresh = CopyJob::review(&sources, &to).unwrap();
        assert_ne!(job.review_report().approval, fresh.review_report().approval);
        let report = job.execute(&AtomicBool::new(false), |_| {});
        assert_eq!(report.files[0].status, CopyStatus::SourceChanged);
        assert_eq!(report.files[1].status, CopyStatus::Copied);
        assert!(!to.join("اول.txt").exists());
        assert_eq!(fs::read(source).unwrap(), b"other");
    }

    #[cfg(unix)]
    #[test]
    fn linked_paths_and_replaced_destination_are_refused() {
        use std::os::unix::fs::symlink;
        let (_temp, sources, to) = fixture();
        let job = CopyJob::review(&sources, &to).unwrap();
        let renamed = to.with_file_name("renamed");
        fs::rename(&to, &renamed).unwrap();
        fs::create_dir(&to).unwrap();
        let report = job.execute(&AtomicBool::new(false), |_| {});
        assert!(
            report
                .files
                .iter()
                .all(|file| file.status == CopyStatus::Failed)
        );
        assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
        let link = to.with_file_name("link");
        symlink(&renamed, &link).unwrap();
        assert!(CopyJob::review(&sources, &link).is_err());
        assert!(CopyJob::review(&sources, &link.join("..").join("to")).is_err());
        let dangling_target = to.join("اول.txt");
        symlink(link.join("missing"), &dangling_target).unwrap();
        let report = CopyJob::review(&sources, &to)
            .unwrap()
            .execute(&AtomicBool::new(false), |_| {});
        assert_eq!(report.files[0].status, CopyStatus::DestinationExists);
        assert!(
            fs::symlink_metadata(dangling_target)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
}
