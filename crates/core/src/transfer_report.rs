//! Private Linux export of a returned copy attempt. Loading it never follows
//! paths named in the document and does not authorize retries.
use super::{CopyJobReport, CopyStatus, MAX_COPY_FILES};
use crate::transfer_plan::{NATIVE, check_path, decode_path, hex, native_bytes};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read},
    path::Path,
    sync::atomic::AtomicBool,
};

const KIND: &str = "pira-transfer-report";
const MAX_BYTES: usize = 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferReport {
    kind: String,
    version: u32,
    path_encoding: String,
    files: Vec<Row>,
    folders: Vec<Row>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    source: String,
    destination: String,
    status: CopyStatus,
    logical_bytes: Option<u64>,
    verified_blake3: Option<String>,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

impl TransferReport {
    pub fn from_attempt(result: &CopyJobReport) -> io::Result<Self> {
        let mut budget = MAX_BYTES / 2;
        let mut encode = |path: &Path| -> io::Result<String> {
            check_path(path)?;
            let raw = native_bytes(path.as_os_str());
            budget = budget
                .checked_sub(raw.len())
                .ok_or_else(|| invalid("report path limit exceeded"))?;
            Ok(hex(&raw))
        };
        let mut files = Vec::new();
        for row in &result.files {
            files.push(Row {
                source: encode(&row.file.source)?,
                destination: encode(&row.file.destination)?,
                status: row.status,
                logical_bytes: Some(row.file.bytes),
                verified_blake3: row.verified_blake3.map(|value| value.to_hex().to_string()),
            });
        }
        let mut folders = Vec::new();
        for row in &result.folders {
            folders.push(Row {
                source: encode(&row.folder.source)?,
                destination: encode(&row.folder.destination)?,
                status: row.status,
                logical_bytes: None,
                verified_blake3: None,
            });
        }
        let report = Self {
            kind: KIND.into(),
            version: 1,
            path_encoding: NATIVE.into(),
            files,
            folders,
        };
        report.validate()?;
        Ok(report)
    }

    fn validate(&self) -> io::Result<()> {
        if self.kind != KIND
            || self.version != 1
            || self.path_encoding != NATIVE
            || self.files.len() > MAX_COPY_FILES
            || self.folders.len() > 256
            || (self.files.is_empty() && self.folders.is_empty())
        {
            return Err(invalid("unsupported transfer report envelope"));
        }
        for (is_file, row) in self
            .files
            .iter()
            .map(|r| (true, r))
            .chain(self.folders.iter().map(|r| (false, r)))
        {
            for path in [&row.source, &row.destination] {
                check_path(&decode_path(path)?)?;
            }
            if row.logical_bytes.is_some() != is_file
                || row.verified_blake3.is_some() != (is_file && row.status == CopyStatus::Copied)
                || row
                    .verified_blake3
                    .as_ref()
                    .is_some_and(|digest| blake3::Hash::from_hex(digest).is_err())
            {
                return Err(invalid("inconsistent result in transfer report"));
            }
        }
        Ok(())
    }

    pub fn inspect(reader: impl Read) -> io::Result<Self> {
        let mut bytes = Vec::new();
        reader.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BYTES {
            return Err(invalid("transfer report exceeds 1 MiB"));
        }
        let report: Self =
            serde_json::from_slice(&bytes).map_err(|_| invalid("invalid transfer report JSON"))?;
        report.validate()?;
        Ok(report)
    }

    pub fn review(&self) -> io::Result<serde_json::Value> {
        fn rows(input: &[Row]) -> io::Result<Vec<serde_json::Value>> {
            input
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    Ok(serde_json::json!({
                        "index": index,
                        "source_display": decode_path(&row.source)?.to_string_lossy(),
                        "destination_display": decode_path(&row.destination)?.to_string_lossy(),
                        "source_exact": row.source,
                        "destination_exact": row.destination,
                        "logical_bytes": row.logical_bytes,
                        "status": row.status,
                        "verified_blake3": row.verified_blake3,
                    }))
                })
                .collect()
        }
        Ok(serde_json::json!({
            "historical_only": true,
            "paths_opened": false,
            "path_encoding": self.path_encoding,
            "files": rows(&self.files)?,
            "folders": rows(&self.folders)?,
        }))
    }

    /// Check only a separately selected path exactly matching the report row.
    /// This compares current bytes, not file identity or report authenticity.
    pub fn verify_destination(
        &self,
        native_path: &Path,
        index: usize,
        cancel: &AtomicBool,
    ) -> io::Result<super::ChecksumReport> {
        let row = self
            .files
            .get(index)
            .ok_or_else(|| invalid("unknown file index"))?;
        if std::path::absolute(native_path)? != decode_path(&row.destination)? {
            return Err(invalid(
                "selected path is not this report's exact destination",
            ));
        }
        let expected = row
            .verified_blake3
            .as_deref()
            .ok_or_else(|| invalid("no verified digest recorded for this entry"))?;
        super::checksum_file(
            native_path,
            super::ChecksumAlgorithm::Blake3,
            Some(expected),
            cancel,
        )
    }
}

#[cfg(target_os = "linux")]
mod local {
    use super::*;
    use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, fstatfs, openat2};
    use std::{
        fs::File,
        io::Write,
        os::{fd::AsRawFd, unix::fs::MetadataExt},
    };
    const NO_LINKS: ResolveFlags = ResolveFlags::NO_SYMLINKS.union(ResolveFlags::NO_MAGICLINKS);

    fn local_volume(fd: &impl std::os::fd::AsFd) -> io::Result<()> {
        let kind = fstatfs(fd)?.f_type as u32;
        if ![
            0xef53,
            0x9123_683e,
            0x5846_5342,
            0xf2f5_2010,
            0x0102_1994,
            0x794c_7630,
        ]
        .contains(&kind)
        {
            return Err(invalid(
                "private reports require a supported local filesystem",
            ));
        }
        Ok(())
    }

    /// Pin an explicitly chosen parent and use the held directory, not the
    /// caller's path, for both temporary and final names.
    pub(super) fn write(path: &Path, report: &TransferReport) -> io::Result<()> {
        check_path(path)?;
        let name = path
            .file_name()
            .ok_or_else(|| invalid("choose a new report filename"))?;
        let parent = path
            .parent()
            .ok_or_else(|| invalid("choose an existing local folder"))?;
        let anchor = openat2(
            CWD,
            parent,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            NO_LINKS,
        )?;
        local_volume(&anchor)?;
        let pinned = std::path::PathBuf::from(format!("/proc/self/fd/{}", anchor.as_raw_fd()));
        // A private report can contain real paths. Don't stage it in a
        // directory other users can rename or enumerate through its entries.
        let info = File::from(anchor.try_clone()?).metadata()?;
        if info.uid() != rustix::process::geteuid().as_raw() || info.mode() & 0o022 != 0 {
            return Err(invalid(
                "choose an owned report folder other users cannot modify",
            ));
        }
        let bytes = serde_json::to_vec(report).map_err(io::Error::other)?;
        if bytes.len() > MAX_BYTES {
            return Err(invalid("transfer report exceeds 1 MiB"));
        }
        let mut staged = tempfile::NamedTempFile::new_in(&pinned)?;
        if staged.as_file().metadata()?.mode() & 0o077 != 0 {
            return Err(invalid("could not create a private report"));
        }
        staged.write_all(&bytes)?;
        staged.as_file().sync_all()?;
        staged
            .persist_noclobber(pinned.join(name))
            .map_err(|error| error.error)?;
        drop(anchor);
        Ok(())
    }

    pub(super) fn read(path: &Path) -> io::Result<TransferReport> {
        check_path(path)?;
        let pinned = File::from(openat2(
            CWD,
            path,
            OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            NO_LINKS,
        )?);
        local_volume(&pinned)?;
        let info = pinned.metadata()?;
        if !info.is_file()
            || info.len() > MAX_BYTES as u64
            || info.nlink() != 1
            || info.uid() != rustix::process::geteuid().as_raw()
            || info.mode() & 0o077 != 0
        {
            return Err(invalid("select an owned private regular transfer report"));
        }
        let opener = File::open(format!("/proc/self/fd/{}", pinned.as_raw_fd()))?;
        let report = TransferReport::inspect(&opener)?;
        let end = opener.metadata()?;
        if end.len() != info.len()
            || end.ctime() != info.ctime()
            || end.ctime_nsec() != info.ctime_nsec()
        {
            return Err(invalid("report changed while reading; reopen it"));
        }
        Ok(report)
    }
}

pub fn write_transfer_report(path: &Path, report: &TransferReport) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    return local::write(path, report);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (path, report);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "private report saving is currently available on Linux",
        ))
    }
}

pub fn read_transfer_report(path: &Path) -> io::Result<TransferReport> {
    #[cfg(target_os = "linux")]
    return local::read(path);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "private report loading is currently available on Linux",
        ))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::transfer::{CopyJob, CopyPhase};
    use std::{
        ffi::OsString,
        fs,
        os::unix::{
            ffi::OsStringExt,
            fs::{MetadataExt, PermissionsExt},
        },
        sync::atomic::Ordering,
    };

    #[test]
    fn interrupted_attempt_persists_exact_paths_and_never_touches_them_on_inspection() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let destination = base.join("destination");
        fs::create_dir(&destination).unwrap();
        let filename = OsString::from_vec(b"first-\xff.bin".to_vec());
        let a = base.join(&filename);
        let b = base.join("later.bin");
        fs::write(&a, b"copy these bytes").unwrap();
        fs::write(&b, b"do not copy").unwrap();
        let job = CopyJob::review_native(&[a.clone(), b.clone()], &destination).unwrap();
        let cancel = AtomicBool::new(false);
        let attempt = job.execute(&cancel, |progress| {
            if progress.index == 0 && progress.phase == CopyPhase::Finished {
                cancel.store(true, Ordering::Relaxed);
            }
        });
        assert!(!attempt.is_complete());
        let report = TransferReport::from_attempt(&attempt).unwrap();
        let report_path = base.join("attempt.json");
        write_transfer_report(&report_path, &report).unwrap();
        let expected = fs::read(&report_path).unwrap();
        assert_eq!(fs::metadata(&report_path).unwrap().mode() & 0o777, 0o600);
        assert!(write_transfer_report(&report_path, &report).is_err());
        assert_eq!(fs::read(&report_path).unwrap(), expected);
        let current = read_transfer_report(&report_path).unwrap();
        assert_eq!(decode_path(&current.files[0].source).unwrap(), a);
        assert_eq!(current.files[1].status, CopyStatus::Cancelled);
        assert!(current.files[1].verified_blake3.is_none());
        assert_eq!(current.review().unwrap()["paths_opened"], false);
        assert!(!destination.join("later.bin").exists());
        let output = destination.join(filename);
        let clear = AtomicBool::new(false);
        assert_eq!(
            current
                .verify_destination(&output, 0, &clear)
                .unwrap()
                .matches,
            Some(true)
        );
        assert!(current.verify_destination(&a, 0, &clear).is_err());
        fs::remove_file(a).unwrap();
        let opened = read_transfer_report(&report_path).unwrap();
        assert_eq!(opened.review().unwrap()["files"][0]["status"], "copied");
        fs::write(&output, b"modified").unwrap();
        assert_eq!(
            opened
                .verify_destination(&output, 0, &clear)
                .unwrap()
                .matches,
            Some(false)
        );
        fs::set_permissions(&report_path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_transfer_report(&report_path).is_err());
    }
}
