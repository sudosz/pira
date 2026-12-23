//! Experimental Windows local NTFS volume-root listing, not a file browser.
use crate::windows_directory_records::{self as records, Kind};
use serde::Serialize;
use std::io;

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KindHint {
    File,
    Directory,
    Inert,
}

#[derive(Debug, Serialize)]
pub struct Name {
    pub name_utf16: Vec<u16>,
    pub kind_hint: KindHint,
}

#[derive(Debug, Serialize)]
pub struct Listing {
    pub scope: String,
    pub entries: Vec<Name>,
    pub limited: bool,
    pub experimental: bool,
    pub traversal_supported: bool,
    pub content_read: bool,
}

pub fn first_page(drive: &str) -> io::Result<Listing> {
    let mut root = pira_windows_directory::VolumeRoot::open(drive)?;
    let batch = records::list_names(|restart, buffer| root.query(restart, &mut buffer.0))?;
    Ok(Listing {
        scope: drive.to_ascii_uppercase(),
        entries: batch
            .rows
            .into_iter()
            .map(|row| Name {
                name_utf16: row.name_utf16,
                kind_hint: match row.kind {
                    Kind::File => KindHint::File,
                    Kind::Directory => KindHint::Directory,
                    Kind::Inert => KindHint::Inert,
                },
            })
            .collect(),
        limited: batch.more_than_budget,
        experimental: true,
        traversal_supported: false,
        content_read: false,
    })
}
