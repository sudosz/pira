//! Inspect an explicitly selected recovery receipt without reading payload contents.
use super::{Dir, JOURNAL, PAYLOAD, Stamp, absolute, invalid};
use crate::permanent_delete::{Inspection, PayloadState};
use rustix::fs::{FlockOperation, Mode, OFlags, ResolveFlags, flock, openat2};
use serde::Deserialize;
use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

const MAX_JOURNAL: u64 = 8192;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    version: u8,
    operation: String,
    original_path: PathBuf,
    payload_name: String,
    reviewed_device: u64,
    reviewed_inode: u64,
    logical_bytes: u64,
    automatic_erasure: bool,
}

fn recognized_transaction(leaf: &OsStr) -> bool {
    let Some((hash, index)) = leaf
        .to_str()
        .and_then(|leaf| leaf.strip_prefix("erase-"))
        .and_then(|tail| tail.split_once('-'))
    else {
        return false;
    };
    hash.len() == 24
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && index
            .parse::<u8>()
            .is_ok_and(|value| value < 128 && value.to_string() == index)
}

fn read_receipt(transaction: &Dir) -> io::Result<Intent> {
    let file = File::from(openat2(
        &transaction.fd,
        JOURNAL,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH
            | ResolveFlags::NO_SYMLINKS
            | ResolveFlags::NO_MAGICLINKS
            | ResolveFlags::NO_XDEV,
    )?);
    let initial = Stamp::read(&file)?;
    if initial.len > MAX_JOURNAL || initial.mode & 0o077 != 0 {
        return Err(invalid(
            "Expected a bounded owner-only Pira recovery journal",
        ));
    }
    let mut bytes = Vec::new();
    (&file).take(MAX_JOURNAL + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_JOURNAL
        || Stamp::read(&file)? != initial
        || Stamp::read(&transaction.entry(OsStr::new(JOURNAL))?)? != initial
    {
        return Err(invalid("The recovery journal changed during inspection"));
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid("Not a supported Pira recovery journal"))
}

pub(crate) fn inspect(journal: &Path) -> io::Result<Inspection> {
    absolute(journal)?;
    if journal.file_name() != Some(OsStr::new(JOURNAL)) {
        return Err(invalid("Select the exact Pira intent.json path"));
    }
    let mut ancestors = journal.ancestors().skip(1);
    let transaction_path = ancestors
        .next()
        .ok_or_else(|| invalid("Missing transaction folder"))?;
    let recovery_path = ancestors
        .next()
        .ok_or_else(|| invalid("Missing recovery folder"))?;
    let parent_path = ancestors
        .next()
        .ok_or_else(|| invalid("Missing original folder"))?;
    if !transaction_path
        .file_name()
        .is_some_and(recognized_transaction)
        || recovery_path.file_name() != Some(OsStr::new(crate::organize::RECOVERY_DIR))
    {
        return Err(invalid("Select a journal within a Pira erase transaction"));
    }
    let parent = Dir::open(parent_path, false)?;
    let recovery = Dir::open(recovery_path, true)?;
    let transaction = Dir::open(transaction_path, true)?;
    if parent.key.0 != recovery.key.0 || parent.key.0 != transaction.key.0 {
        return Err(invalid(
            "The recovery folders must remain on the original filesystem",
        ));
    }
    for dir in [&parent, &transaction] {
        flock(&dir.fd, FlockOperation::NonBlockingLockShared)
            .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "The file operation is busy"))?;
    }
    let intent = read_receipt(&transaction)?;
    if intent.version != 1
        || intent.operation != "permanent-delete-staging"
        || intent.payload_name != PAYLOAD
        || intent.automatic_erasure
        || intent.original_path.parent() != Some(parent_path)
        || intent.reviewed_device != parent.key.0
        || intent.reviewed_inode == 0
    {
        return Err(invalid(
            "The journal does not describe this recovery location",
        ));
    }
    absolute(&intent.original_path)?;
    let leaf = intent
        .original_path
        .file_name()
        .filter(|leaf| *leaf != OsStr::new(crate::organize::RECOVERY_DIR))
        .ok_or_else(|| invalid("The original file name is not supported"))?;
    let payload_state = if transaction.missing(OsStr::new(PAYLOAD))? {
        PayloadState::Missing
    } else {
        match transaction
            .entry(OsStr::new(PAYLOAD))
            .and_then(|file| Stamp::read(&file))
        {
            Ok(stamp)
                if stamp.dev == intent.reviewed_device
                    && stamp.ino == intent.reviewed_inode
                    && stamp.len == intent.logical_bytes
                    && stamp.mode & 0o022 == 0 =>
            {
                PayloadState::RecordedMetadataMatches
            }
            _ => PayloadState::Unverified,
        }
    };
    let original_name_occupied = !parent.missing(leaf)?;
    // The marker is evidence only of an attempted commit. Never parse it or infer erasure.
    let erase_request_present = !transaction.missing(OsStr::new("erase-requested.json"))?;
    for dir in [&parent, &recovery, &transaction] {
        dir.verify()?;
    }
    Ok(Inspection {
        journal: journal.to_owned(),
        original_path: intent.original_path,
        payload_path: transaction.path.join(PAYLOAD),
        logical_bytes: intent.logical_bytes,
        payload_state,
        original_name_occupied,
        erase_request_present,
        can_resume_erasure: false,
    })
}
