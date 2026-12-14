//! Non-destructive comparison; equal sizes are not evidence of equal contents.
use crate::scan::{self, ScanOptions};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Difference {
    LeftOnly,
    RightOnly,
    SizeChanged,
    SameSizeUnverified,
}

#[derive(Debug, Serialize)]
pub struct Entry {
    pub relative_path: PathBuf,
    pub left_bytes: Option<u64>,
    pub right_bytes: Option<u64>,
    pub difference: Difference,
}

pub fn compare(left: &Path, right: &Path, cancel: &AtomicBool) -> io::Result<Vec<Entry>> {
    let options = ScanOptions::default();
    let a = scan::scan(left, &options, cancel)?;
    let b = scan::scan(right, &options, cancel)?;
    if a.cancelled
        || b.cancelled
        || a.truncated
        || b.truncated
        || a.error_count > 0
        || b.error_count > 0
    {
        return Err(io::Error::other("cannot compare incomplete inventories"));
    }
    let mut map = BTreeMap::<PathBuf, (Option<u64>, Option<u64>)>::new();
    for e in a.files {
        if let Ok(p) = e.path.strip_prefix(&a.root) {
            map.entry(p.to_path_buf()).or_default().0 = Some(e.bytes);
        }
    }
    for e in b.files {
        if let Ok(p) = e.path.strip_prefix(&b.root) {
            map.entry(p.to_path_buf()).or_default().1 = Some(e.bytes);
        }
    }
    Ok(map
        .into_iter()
        .map(|(relative_path, (left_bytes, right_bytes))| {
            let difference = match (left_bytes, right_bytes) {
                (Some(_), None) => Difference::LeftOnly,
                (None, Some(_)) => Difference::RightOnly,
                (Some(x), Some(y)) if x != y => Difference::SizeChanged,
                _ => Difference::SameSizeUnverified,
            };
            Entry {
                relative_path,
                left_bytes,
                right_bytes,
                difference,
            }
        })
        .collect())
}
