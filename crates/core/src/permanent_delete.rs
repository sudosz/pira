//! Separate permanent-delete workflow. Never called as a fallback from Trash.
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct Review {
    pub(crate) path: PathBuf,
    pub(crate) typed_filename: String,
    pub(crate) logical_bytes: u64,
    pub(crate) token: String,
}
impl Review {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn typed_filename(&self) -> &str {
        &self.typed_filename
    }
    pub fn logical_bytes(&self) -> u64 {
        self.logical_bytes
    }
    pub fn confirmation_token(&self) -> &str {
        &self.token
    }
}

#[derive(Debug, Clone)]
pub struct Staged {
    pub(crate) path: PathBuf,
    pub(crate) journal: PathBuf,
    pub(crate) token: String,
    #[cfg(target_os = "linux")]
    pub(crate) state: Box<crate::home_trash::linux::permanent::StagedState>,
}
impl Staged {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn journal(&self) -> &Path {
        &self.journal
    }
    pub fn confirmation_token(&self) -> &str {
        &self.token
    }
}

#[derive(Debug)]
pub enum StageOutcome {
    Staged(Staged),
    NeedsAttention {
        journal: PathBuf,
        reason: &'static str,
    },
}

#[derive(Debug)]
pub enum EraseOutcome {
    ErasedSynced,
    StagedRecoverable {
        journal: PathBuf,
        reason: &'static str,
    },
    UnlinkDurabilityUnknown {
        journal: PathBuf,
    },
}

#[derive(Debug)]
pub enum RestoreOutcome {
    Restored,
    NeedsAttention {
        journal: PathBuf,
        reason: &'static str,
    },
}

#[cfg(not(target_os = "linux"))]
fn unsupported<T>() -> io::Result<T> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Permanent Delete is unavailable on this platform",
    ))
}

pub fn review(path: &Path) -> io::Result<Review> {
    #[cfg(target_os = "linux")]
    return crate::home_trash::linux::permanent::review(path);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        unsupported()
    }
}

/// Bind the new permanent-deletion review to the original live indexed file.
#[cfg(target_os = "linux")]
pub fn review_indexed(entry: &crate::scan::Entry) -> io::Result<Review> {
    crate::home_trash::linux::permanent::review_indexed(entry)
}

pub fn stage(
    review: &Review,
    typed_filename: &str,
    confirmation: &str,
) -> io::Result<StageOutcome> {
    #[cfg(target_os = "linux")]
    return crate::home_trash::linux::permanent::stage(review, typed_filename, confirmation);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (review, typed_filename, confirmation);
        unsupported()
    }
}

pub fn commit(staged: &Staged, typed_phrase: &str, confirmation: &str) -> io::Result<EraseOutcome> {
    #[cfg(target_os = "linux")]
    return crate::home_trash::linux::permanent::commit(staged, typed_phrase, confirmation);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (staged, typed_phrase, confirmation);
        unsupported()
    }
}

pub fn restore(staged: &Staged) -> io::Result<RestoreOutcome> {
    #[cfg(target_os = "linux")]
    return crate::home_trash::linux::permanent::restore(staged);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = staged;
        unsupported()
    }
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PayloadState {
    /// Device, inode and size match. Does not verify payload bytes.
    RecordedMetadataMatches,
    /// The name is occupied, but the payload could not be matched.
    Unverified,
    /// No payload appeared at inspection. This does not prove erasure.
    Missing,
}

#[derive(Debug, serde::Serialize)]
pub struct Inspection {
    pub journal: PathBuf,
    pub original_path: PathBuf,
    pub payload_path: PathBuf,
    pub logical_bytes: u64,
    pub payload_state: PayloadState,
    pub original_name_occupied: bool,
    pub erase_request_present: bool,
    pub can_resume_erasure: bool,
}

/// Inspect one explicit recovery journal. Does not authorize or change any file.
pub fn inspect(journal: &Path) -> io::Result<Inspection> {
    #[cfg(target_os = "linux")]
    return crate::home_trash::linux::permanent::inspect::inspect(journal);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = journal;
        unsupported()
    }
}
