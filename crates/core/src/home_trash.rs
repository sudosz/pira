//! Explicit, same-filesystem Home Trash. No fallback to erasing files.
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct Review {
    path: PathBuf,
    logical_bytes: u64,
    token: String,
}

impl Review {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn logical_bytes(&self) -> u64 {
        self.logical_bytes
    }
    pub fn confirmation_token(&self) -> &str {
        &self.token
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Trashed {
        item: PathBuf,
    },
    /// The source may already have moved. Do not automatically retry.
    NeedsAttention {
        item: PathBuf,
        reason: &'static str,
    },
}

#[cfg(target_os = "linux")]
pub(crate) mod linux;

pub fn review(path: &Path) -> io::Result<Review> {
    #[cfg(target_os = "linux")]
    return linux::review(path);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Home Trash is not supported on this platform",
        ))
    }
}

/// Bind the new Trash review to the original live indexed file.
#[cfg(target_os = "linux")]
pub fn review_indexed(entry: &crate::scan::Entry) -> io::Result<Review> {
    linux::review_indexed(entry)
}

pub fn apply(review: &Review, confirmation: &str) -> io::Result<Outcome> {
    #[cfg(target_os = "linux")]
    return linux::apply(review, confirmation);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (review, confirmation);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Home Trash is not supported on this platform",
        ))
    }
}
