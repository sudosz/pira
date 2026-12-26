pub(crate) mod inspect;
use super::{Dir, Stamp, absolute, invalid};
use crate::permanent_delete::{EraseOutcome, RestoreOutcome, Review, StageOutcome, Staged};
use rustix::fs::{
    AtFlags, FlockOperation, Mode, OFlags, RenameFlags, ResolveFlags, flock, mkdirat, openat2,
    renameat_with, unlinkat,
};
use serde_json::json;
use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Write},
    os::unix::ffi::OsStrExt,
    path::Path,
};

const PAYLOAD: &str = "payload";
const JOURNAL: &str = "intent.json";
const PRIVATE: Mode = Mode::from_bits_retain(0o700);

#[derive(Debug, Clone)]
pub(crate) struct StagedState {
    original_parent: (u64, u64),
    recovery_dir: (u64, u64),
    transaction_dir: (u64, u64),
    payload: Stamp,
    intent: Stamp,
}

fn token(domain: &[u8], path: &Path, proof: &str) -> String {
    let mut hash = blake3::Hasher::new();
    for field in [domain, path.as_os_str().as_bytes(), proof.as_bytes()] {
        hash.update(&(field.len() as u64).to_le_bytes());
        hash.update(field);
    }
    hash.finalize().to_hex().to_string()
}

fn selected(path: &Path) -> io::Result<(&str, Dir, Stamp)> {
    absolute(path)?;
    if path.to_str().is_none()
        || path.components().any(|p| {
            let part = p.as_os_str();
            part == "Trash"
                || part == crate::organize::RECOVERY_DIR
                || part == crate::cargo_cleanup::QUARANTINE_DIR
                || crate::transfer::is_move_receipt_component(part)
        })
    {
        return Err(invalid(
            "Permanent Delete requires a supported original path outside Trash and recovery folders",
        ));
    }
    let leaf = path
        .file_name()
        .and_then(OsStr::to_str)
        .filter(|s| !s.chars().any(|c| c.is_control()))
        .ok_or_else(|| invalid("The exact filename cannot be entered safely"))?;
    let parent = Dir::open(
        path.parent()
            .ok_or_else(|| invalid("Select a source folder"))?,
        false,
    )?;
    let stamp = Stamp::read(&parent.entry(OsStr::new(leaf))?)?;
    if stamp.mode & 0o022 != 0 || stamp.dev != parent.key.0 {
        return Err(invalid(
            "Permanent Delete refuses writable-by-other or cross-filesystem files",
        ));
    }
    Ok((leaf, parent, stamp))
}

pub(crate) fn review(path: &Path) -> io::Result<Review> {
    review_selected(path, None)
}

pub(crate) fn review_indexed(entry: &crate::scan::Entry) -> io::Result<Review> {
    review_selected(&entry.path, Some(entry))
}

fn review_selected(path: &Path, indexed: Option<&crate::scan::Entry>) -> io::Result<Review> {
    let (leaf, parent, stamp) = selected(path)?;
    if let Some(entry) = indexed {
        entry.require_indexed_identity(stamp.indexed_identity())?;
    }
    Ok(Review {
        path: path.to_owned(),
        typed_filename: leaf.to_owned(),
        logical_bytes: stamp.len,
        token: token(
            b"Pira erasure stage v1",
            path,
            &format!("{:?}{stamp:?}", parent.key),
        ),
    })
}

fn lock(dir: &Dir) -> io::Result<()> {
    flock(&dir.fd, FlockOperation::NonBlockingLockExclusive)
        .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "The file operation is busy"))
}

fn record(dir: &Dir, name: &str, document: &serde_json::Value) -> io::Result<Stamp> {
    let mut fd = File::from(openat2(
        &dir.fd,
        name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
        ResolveFlags::BENEATH
            | ResolveFlags::NO_SYMLINKS
            | ResolveFlags::NO_MAGICLINKS
            | ResolveFlags::NO_XDEV,
    )?);
    serde_json::to_writer(&mut fd, document).map_err(io::Error::other)?;
    fd.write_all(b"\n")?;
    fd.sync_all()?;
    dir.fd.sync_all()?;
    Stamp::read(&fd)
}

fn recovery(parent: &Dir) -> io::Result<Dir> {
    let leaf = crate::organize::RECOVERY_DIR;
    match mkdirat(&parent.fd, leaf, PRIVATE) {
        Ok(()) => parent.fd.sync_all()?,
        Err(rustix::io::Errno::EXIST) => {}
        Err(error) => return Err(error.into()),
    }
    let dir = Dir::open(&parent.path.join(leaf), true)?;
    if dir.key.0 != parent.key.0
        || super::key(&parent.entry(OsStr::new(leaf))?.metadata()?) != dir.key
    {
        return Err(invalid(
            "Recovery directory changed or is not on the same filesystem",
        ));
    }
    Ok(dir)
}

pub(crate) fn stage(
    review: &Review,
    typed_filename: &str,
    confirmation: &str,
) -> io::Result<StageOutcome> {
    stage_with(review, typed_filename, confirmation, || {})
}

fn stage_with(
    review: &Review,
    typed_filename: &str,
    confirmation: &str,
    before_move: impl Fn(),
) -> io::Result<StageOutcome> {
    if typed_filename != review.typed_filename() || confirmation != review.confirmation_token() {
        return Err(invalid(
            "Type the exact filename and confirm the reviewed operation",
        ));
    }
    let (leaf, parent, stamp) = selected(review.path())?;
    if token(
        b"Pira erasure stage v1",
        review.path(),
        &format!("{:?}{stamp:?}", parent.key),
    ) != review.token
    {
        return Err(invalid("The selected file changed; review again"));
    }
    lock(&parent)?;
    parent.verify()?;
    let recovery = recovery(&parent)?;
    let transaction = (0..128_u32)
        .find_map(|index| {
            let name = format!("erase-{}-{index}", &review.token[..24]);
            match mkdirat(&recovery.fd, name.as_str(), PRIVATE) {
                Ok(()) => Some(Ok(name)),
                Err(rustix::io::Errno::EXIST) => None,
                Err(error) => Some(Err(io::Error::from(error))),
            }
        })
        .transpose()?
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                "No private transaction slot is available",
            )
        })?;
    recovery.fd.sync_all()?;
    let name = OsStr::new(&transaction);
    let transaction = Dir::open(&recovery.path.join(name), true)?;
    if transaction.key.0 != parent.key.0
        || super::key(&recovery.entry(name)?.metadata()?) != transaction.key
    {
        return Err(invalid(
            "Recovery transaction moved to a separate filesystem",
        ));
    }
    let journal = transaction.path.join(JOURNAL);
    let intent = record(
        &transaction,
        JOURNAL,
        &json!({
            "version": 1, "operation": "permanent-delete-staging", "original_path": review.path(),
            "payload_name": PAYLOAD, "reviewed_device": stamp.dev, "reviewed_inode": stamp.ino,
            "logical_bytes": stamp.len, "automatic_erasure": false
        }),
    )?;
    for dir in [&parent, &recovery, &transaction] {
        dir.verify()?;
    }
    if Stamp::read(&parent.entry(OsStr::new(leaf))?)? != stamp {
        return Err(invalid("The selected file changed; review again"));
    }
    before_move();
    renameat_with(
        &parent.fd,
        leaf,
        &transaction.fd,
        PAYLOAD,
        RenameFlags::NOREPLACE,
    )?;
    let parent_synced = parent.fd.sync_all().is_ok();
    let transaction_synced = transaction.fd.sync_all().is_ok();
    let after = transaction
        .entry(OsStr::new(PAYLOAD))
        .and_then(|file| Stamp::read(&file));
    let Ok(payload) = after else {
        return Ok(StageOutcome::NeedsAttention {
            journal,
            reason: "The staged payload could not be verified; inspect the recovery directory before taking any further action",
        });
    };
    if !stamp.after_move(payload.clone())
        || !parent_synced
        || !transaction_synced
        || !parent.missing(OsStr::new(leaf)).unwrap_or(false)
        || [&parent, &recovery, &transaction]
            .iter()
            .any(|dir| dir.verify().is_err())
    {
        return Ok(StageOutcome::NeedsAttention {
            journal,
            reason: "Staging moved a file, but the result could not be verified; no file was erased",
        });
    }
    let state = StagedState {
        original_parent: parent.key,
        recovery_dir: recovery.key,
        transaction_dir: transaction.key,
        payload,
        intent,
    };
    Ok(StageOutcome::Staged(Staged {
        path: review.path().to_owned(),
        journal,
        token: token(
            b"Pira erasure final confirmation v1",
            review.path(),
            &format!("{state:?}"),
        ),
        state: Box::new(state),
    }))
}

fn load(staged: &Staged) -> io::Result<(Dir, Dir, Dir)> {
    let parent = Dir::open(
        staged
            .path
            .parent()
            .ok_or_else(|| invalid("Original location unavailable"))?,
        false,
    )?;
    let recovery = Dir::open(&parent.path.join(crate::organize::RECOVERY_DIR), true)?;
    let transaction = Dir::open(
        staged
            .journal
            .parent()
            .ok_or_else(|| invalid("No recovery directory"))?,
        true,
    )?;
    if parent.key != staged.state.original_parent
        || recovery.key != staged.state.recovery_dir
        || transaction.key != staged.state.transaction_dir
    {
        return Err(invalid(
            "The original or recovery directory changed; inspect the recovery journal",
        ));
    }
    lock(&parent)?;
    lock(&transaction)?;
    for dir in [&parent, &recovery, &transaction] {
        dir.verify()?;
    }
    ensure_payload(staged, &transaction)?;
    Ok((parent, recovery, transaction))
}

fn ensure_payload(staged: &Staged, transaction: &Dir) -> io::Result<()> {
    if Stamp::read(&transaction.entry(OsStr::new(JOURNAL))?)? != staged.state.intent {
        return Err(invalid("The recovery journal changed; no file was erased"));
    }
    if Stamp::read(&transaction.entry(OsStr::new(PAYLOAD))?)? != staged.state.payload {
        return Err(invalid("The staged file changed; no file was erased"));
    }
    Ok(())
}

pub(crate) fn commit(
    staged: &Staged,
    typed_phrase: &str,
    confirmation: &str,
) -> io::Result<EraseOutcome> {
    if typed_phrase != "DELETE" || confirmation != staged.confirmation_token() {
        return Err(invalid("Type DELETE and confirm the exact staged file"));
    }
    let (parent, recovery, transaction) = load(staged)?;
    let failed = |reason| EraseOutcome::StagedRecoverable {
        journal: staged.journal.clone(),
        reason,
    };
    let primary = staged
        .path
        .file_name()
        .ok_or_else(|| invalid("Original location unavailable"))?;
    if !parent.missing(primary)? {
        return Ok(failed(
            "The original name is occupied; the staged file was not erased",
        ));
    }
    if record(
        &transaction,
        "erase-requested.json",
        &json!({
            "version": 1, "state": "erase-requested", "original_path": staged.path()
        }),
    )
    .is_err()
    {
        return Ok(failed(
            "Could not verify the permanent-delete journal; the staged file was not erased",
        ));
    }
    for dir in [&parent, &recovery, &transaction] {
        dir.verify()?;
    }
    ensure_payload(staged, &transaction)?;
    // No destructive operation uses the original scanned pathname. The
    // private dir is owner-only and pinned; other same-UID code does not
    // honor locks, and Linux has no compare-and-unlink primitive.
    if unlinkat(&transaction.fd, PAYLOAD, AtFlags::empty()).is_err() {
        return Ok(failed("The staged file could not be erased"));
    }
    if transaction.fd.sync_all().is_err()
        || transaction.verify().is_err()
        || !transaction.missing(OsStr::new(PAYLOAD)).unwrap_or(false)
    {
        return Ok(EraseOutcome::UnlinkDurabilityUnknown {
            journal: staged.journal.clone(),
        });
    }
    Ok(EraseOutcome::ErasedSynced)
}

pub(crate) fn restore(staged: &Staged) -> io::Result<RestoreOutcome> {
    let (parent, _recovery, transaction) = load(staged)?;
    let leaf = staged
        .path
        .file_name()
        .ok_or_else(|| invalid("Original location unavailable"))?;
    if !parent.missing(leaf)? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "The original name is occupied; the staged file remains recoverable",
        ));
    }
    renameat_with(
        &transaction.fd,
        PAYLOAD,
        &parent.fd,
        leaf,
        RenameFlags::NOREPLACE,
    )?;
    let parent_synced = parent.fd.sync_all().is_ok();
    let transaction_synced = transaction.fd.sync_all().is_ok();
    let original = parent
        .entry(leaf)
        .and_then(|fd| Stamp::read(&fd))
        .is_ok_and(|stamp| staged.state.payload.after_move(stamp));
    if !(parent_synced
        && transaction_synced
        && original
        && parent.verify().is_ok()
        && transaction.verify().is_ok()
        && transaction.missing(OsStr::new(PAYLOAD)).unwrap_or(false))
    {
        return Ok(RestoreOutcome::NeedsAttention {
            journal: staged.journal.clone(),
            reason: "Restore renamed a file, but the result could not be verified",
        });
    }
    Ok(RestoreOutcome::Restored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Read};

    fn fixture() -> (tempfile::TempDir, std::path::PathBuf) {
        let area = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let path = area.path().join("reviewed file");
        (area, path)
    }
    fn staged(reviewed: &Review) -> Staged {
        let StageOutcome::Staged(staged) = stage(
            reviewed,
            reviewed.typed_filename(),
            reviewed.confirmation_token(),
        )
        .unwrap() else {
            panic!("expected a fully verified stage")
        };
        staged
    }
    fn payload(staged: &Staged) -> std::path::PathBuf {
        staged.journal().parent().unwrap().join(PAYLOAD)
    }

    #[test]
    fn indexed_delete_refuses_replaced_or_rewritten_file_before_review() {
        let (_area, path) = fixture();
        crate::scan::assert_indexed_review_guard(&path, review_indexed);
        assert!(
            !path
                .parent()
                .unwrap()
                .join(crate::organize::RECOVERY_DIR)
                .exists()
        );
    }

    #[test]
    fn large_payload_requires_two_explicit_confirmations() {
        let (_area, path) = fixture();
        let file = File::create(&path).unwrap();
        let size = 700 * 1024 * 1024;
        file.set_len(size).unwrap();
        (&file).write_all(b"fixture!").unwrap();
        let reviewed = review(&path).unwrap();
        assert_eq!(reviewed.logical_bytes(), size);
        assert!(
            !path
                .parent()
                .unwrap()
                .join(crate::organize::RECOVERY_DIR)
                .exists()
        );
        assert!(stage(&reviewed, "wrong", reviewed.confirmation_token()).is_err());
        assert!(stage(&reviewed, reviewed.typed_filename(), "wrong").is_err());
        assert!(path.exists());
        let staged = staged(&reviewed);
        assert!(!path.exists());
        assert!(staged.journal().is_file());
        let mut handle = File::open(payload(&staged)).unwrap();
        assert_eq!(handle.metadata().unwrap().len(), size);
        let mut buffer = [0; 8];
        handle.read_exact(&mut buffer).unwrap();
        assert_eq!(&buffer, b"fixture!");
        assert!(commit(&staged, "delete", staged.confirmation_token()).is_err());
        assert!(commit(&staged, "DELETE", reviewed.confirmation_token()).is_err());
        assert!(payload(&staged).is_file());
        drop((file, handle));
        assert!(matches!(
            commit(&staged, "DELETE", staged.confirmation_token()).unwrap(),
            EraseOutcome::ErasedSynced
        ));
        assert!(!payload(&staged).exists());
        assert!(!path.exists());
        assert!(staged.journal().is_file());
    }

    #[test]
    fn original_reoccupation_prevents_erase_or_overwrite_then_allows_restore() {
        let (_area, path) = fixture();
        fs::write(&path, b"original").unwrap();
        let staged = staged(&review(&path).unwrap());
        fs::write(&path, b"occupant").unwrap();
        assert!(matches!(
            commit(&staged, "DELETE", staged.confirmation_token()).unwrap(),
            EraseOutcome::StagedRecoverable { .. }
        ));
        assert_eq!(
            restore(&staged).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&path).unwrap(), b"occupant");
        assert_eq!(fs::read(payload(&staged)).unwrap(), b"original");
        fs::rename(&path, path.with_file_name("preserved occupant")).unwrap();
        assert!(matches!(
            restore(&staged).unwrap(),
            RestoreOutcome::Restored
        ));
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(
            fs::read(path.with_file_name("preserved occupant")).unwrap(),
            b"occupant"
        );
    }

    #[test]
    fn modified_staged_file_is_never_erased() {
        let (_area, path) = fixture();
        fs::write(&path, b"original").unwrap();
        let staged = staged(&review(&path).unwrap());
        fs::write(payload(&staged), b"changed!").unwrap();
        assert!(commit(&staged, "DELETE", staged.confirmation_token()).is_err());
        assert_eq!(fs::read(payload(&staged)).unwrap(), b"changed!");
        assert!(staged.journal().is_file());
    }

    #[test]
    fn source_replacement_at_last_instant_has_no_erase_authority() {
        let (_area, path) = fixture();
        fs::write(&path, b"original").unwrap();
        let reviewed = review(&path).unwrap();
        let parked = path.with_file_name("fixture original");
        let outcome = stage_with(
            &reviewed,
            reviewed.typed_filename(),
            reviewed.confirmation_token(),
            || {
                fs::rename(&path, &parked).unwrap();
                fs::write(&path, b"replaced").unwrap();
            },
        )
        .unwrap();
        let StageOutcome::NeedsAttention { journal, .. } = outcome else {
            panic!("must not obtain erase authority")
        };
        assert_eq!(fs::read(&parked).unwrap(), b"original");
        assert_eq!(
            fs::read(journal.parent().unwrap().join(PAYLOAD)).unwrap(),
            b"replaced"
        );
    }

    #[test]
    fn rejects_stale_source_and_occupied_recovery_link() {
        let (_area, path) = fixture();
        fs::write(&path, b"source").unwrap();
        let reviewed = review(&path).unwrap();
        let replacement = path.with_file_name("replacement");
        fs::write(&replacement, b"new!!!").unwrap();
        fs::rename(replacement, &path).unwrap();
        assert!(
            stage(
                &reviewed,
                reviewed.typed_filename(),
                reviewed.confirmation_token()
            )
            .is_err()
        );
        let reviewed = review(&path).unwrap();
        let outside = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        std::os::unix::fs::symlink(
            outside.path(),
            path.parent().unwrap().join(crate::organize::RECOVERY_DIR),
        )
        .unwrap();
        assert!(
            stage(
                &reviewed,
                reviewed.typed_filename(),
                reviewed.confirmation_token()
            )
            .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), b"new!!!");
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    }
    #[test]
    fn prior_erase_request_stays_recoverable_and_modified_journal_blocks_erasure() {
        let (_area, path) = fixture();
        fs::write(&path, b"original").unwrap();
        let staged = staged(&review(&path).unwrap());
        let dir = staged.journal().parent().unwrap();
        fs::write(dir.join("erase-requested.json"), b"synthetic prior request").unwrap();
        assert!(matches!(
            commit(&staged, "DELETE", staged.confirmation_token()).unwrap(),
            EraseOutcome::StagedRecoverable { .. }
        ));
        assert_eq!(fs::read(payload(&staged)).unwrap(), b"original");
        fs::write(staged.journal(), b"modified receipt").unwrap();
        assert!(commit(&staged, "DELETE", staged.confirmation_token()).is_err());
        assert_eq!(fs::read(payload(&staged)).unwrap(), b"original");
    }
}
