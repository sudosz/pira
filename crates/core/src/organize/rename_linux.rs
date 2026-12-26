//! Linux rename and manual hold/restore with durable no-clobber intent.
mod batch;
pub(crate) mod move_receipt;
use super::{Options, RenameReviewBlock, Status, chosen_folder, invalid, portable, preview_at};
pub(super) use batch::{batch_receipt, quarantine_batch, quarantine_batch_receipt, rename_batch};
use rustix::fs::{self as nix, CWD, FlockOperation, Mode, OFlags, RenameFlags, ResolveFlags};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
};

const JOURNAL: &str = super::RECOVERY_DIR;
const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_JOURNAL: u64 = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stamp {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
    mode: u32,
}

impl From<Metadata> for Stamp {
    fn from(m: Metadata) -> Self {
        Self {
            dev: m.dev(),
            ino: m.ino(),
            size: m.len(),
            mode: m.mode(),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
        }
    }
}

impl Stamp {
    fn same_object(&self, other: &Self) -> bool {
        self.dev == other.dev
            && self.ino == other.ino
            && self.size == other.size
            && self.mode == other.mode
            && self.mtime == other.mtime
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    stamp: Stamp,
    content: String,
}

impl Payload {
    fn same_file(&self, other: &Self) -> bool {
        // rename can advance ctime. Device/inode, exact bytes, mode and mtime
        // still bind the reviewed file after both moves.
        self.stamp.same_object(&other.stamp) && self.content == other.content
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Operation {
    #[default]
    Rename,
    Quarantine,
}

impl Operation {
    fn is_rename(&self) -> bool {
        *self == Self::Rename
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    schema: u8,
    folder: (u64, u64),
    original: String,
    proposed: String,
    payload: Payload,
    // Omit the default so legacy rename JSON, receipt ID and undo tokens stay identical.
    #[serde(default, skip_serializing_if = "Operation::is_rename")]
    operation: Operation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    batch: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    PendingRename,
    Renamed,
    RenamedRecovered,
    UndoPending,
    UndoCollision,
    Restored,
    RestoredRecovered,
    Conflict,
}

impl State {
    fn name(self, operation: Operation) -> &'static str {
        if operation == Operation::Quarantine {
            match self {
                Self::PendingRename => return "pending_quarantine",
                Self::Renamed => return "quarantined",
                Self::RenamedRecovered => return "quarantined_recovered",
                _ => {}
            }
        }
        match self {
            Self::PendingRename => "pending_rename",
            Self::Renamed => "renamed",
            Self::RenamedRecovered => "renamed_recovered",
            Self::UndoPending => "undo_pending",
            Self::UndoCollision => "undo_blocked_original_occupied",
            Self::Restored => "restored",
            Self::RestoredRecovered => "restored_recovered",
            Self::Conflict => "conflict",
        }
    }
}

#[derive(Default)]
struct Phases {
    forward: bool,
    undo: Option<String>,
    restored: bool,
}

enum Presence {
    Missing,
    Match(Payload),
    Other,
}

struct Observation {
    state: State,
    undo_approval: Option<String>,
}

struct Folder {
    path: PathBuf,
    dir: File,
    id: (u64, u64),
}

impl Drop for Folder {
    fn drop(&mut self) {
        // Closing normally also releases the flock, but a different thread
        // might briefly have forked a CLOEXEC copy before its child execs.
        let _ = nix::flock(&self.dir, FlockOperation::Unlock);
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn fingerprint(value: &impl Serialize) -> io::Result<String> {
    Ok(
        blake3::hash(&serde_json::to_vec(value).map_err(io::Error::other)?)
            .to_hex()
            .to_string(),
    )
}

fn fd_path(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn relative(parent: &File, name: &str, flags: OFlags) -> io::Result<File> {
    Ok(File::from(nix::openat2(
        parent,
        name,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH
            | ResolveFlags::NO_SYMLINKS
            | ResolveFlags::NO_MAGICLINKS
            | ResolveFlags::NO_XDEV,
    )?))
}

fn private_dir(file: &File) -> io::Result<Metadata> {
    let info = file.metadata()?;
    if !info.is_dir() || info.uid() != nix_owner() || info.mode() & 0o077 != 0 {
        return Err(RenameReviewBlock::PrivateFolder.io());
    }
    Ok(info)
}

fn nix_owner() -> u32 {
    rustix::process::geteuid().as_raw()
}

impl Folder {
    fn open(path: &Path) -> io::Result<Self> {
        let path = chosen_folder(path)?;
        if path.to_str().is_none() {
            return Err(invalid("use a UTF-8 folder path for a recoverable receipt"));
        }
        let dir = File::from(nix::openat2(
            CWD,
            &path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )?);
        let info = private_dir(&dir)?;
        // Linux uapi magic values for ext-family, XFS, Btrfs and OverlayFS.
        // Unknown and remote/FUSE filesystem types are out of scope.
        if !matches!(
            nix::fstatfs(&dir)?.f_type as u32,
            0xef53 | 0x58465342 | 0x9123683e | 0x794c7630
        ) {
            return Err(RenameReviewBlock::UnsupportedFilesystem.io());
        }
        nix::flock(&dir, FlockOperation::NonBlockingLockExclusive)
            .map_err(|_| RenameReviewBlock::BusyFolder.io())?;
        Ok(Self {
            path,
            dir,
            id: (info.dev(), info.ino()),
        })
    }

    fn verify_scope(&self) -> io::Result<()> {
        let live = File::from(nix::openat2(
            CWD,
            &self.path,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )?);
        let identity = private_dir(&live)?;
        if (identity.dev(), identity.ino()) != self.id {
            return Err(invalid("the reviewed folder was replaced"));
        }
        Ok(())
    }

    fn verify_journal(&self, journal: &File) -> io::Result<()> {
        self.verify_journal_in(JOURNAL, journal)
    }

    fn verify_journal_in(&self, directory: &str, journal: &File) -> io::Result<()> {
        let live = relative(&self.dir, directory, OFlags::PATH | OFlags::DIRECTORY)?;
        let actual = private_dir(&live)?;
        let expected = private_dir(journal)?;
        if (actual.dev(), actual.ino()) != (expected.dev(), expected.ino()) {
            return Err(invalid("the private journal was replaced"));
        }
        Ok(())
    }

    fn journal(&self, create: bool) -> io::Result<File> {
        self.journal_in(JOURNAL, create)
    }

    fn journal_in(&self, directory: &str, create: bool) -> io::Result<File> {
        if create {
            match nix::mkdirat(&self.dir, directory, Mode::RWXU) {
                Ok(()) => {}
                Err(error) if error == rustix::io::Errno::EXIST => {}
                Err(error) => return Err(error.into()),
            }
            self.dir.sync_all()?;
        }
        let journal = relative(&self.dir, directory, OFlags::RDONLY | OFlags::DIRECTORY)?;
        private_dir(&journal)?;
        Ok(journal)
    }
}

fn file_meta(file: &File, limit: u64, private: bool) -> io::Result<Stamp> {
    let m = file.metadata()?;
    let forbidden = if private { 0o077 } else { 0o022 };
    if !m.is_file()
        || m.uid() != nix_owner()
        || m.nlink() != 1
        || m.mode() & forbidden != 0
        || m.len() > limit
    {
        return Err(RenameReviewBlock::IneligibleFile.io());
    }
    Ok(m.into())
}

fn read_bounded(file: &File, limit: u64, private: bool) -> io::Result<(Stamp, Vec<u8>)> {
    let stamp = file_meta(file, limit, private)?;
    let source = File::from(nix::open(
        fd_path(file),
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOATIME,
        Mode::empty(),
    )?);
    let mut bytes = Vec::new();
    source.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != stamp.size || file_meta(file, limit, private)? != stamp {
        return Err(RenameReviewBlock::FileChanged.io());
    }
    Ok((stamp, bytes))
}

fn payload(dir: &File, name: &str) -> io::Result<Payload> {
    let file = relative(dir, name, OFlags::PATH)?;
    let (stamp, bytes) = read_bounded(&file, MAX_FILE, false)?;
    if file_meta(&relative(dir, name, OFlags::PATH)?, MAX_FILE, false)? != stamp {
        return Err(invalid("file identity changed while reviewing"));
    }
    Ok(Payload {
        stamp,
        content: blake3::hash(&bytes).to_hex().to_string(),
    })
}

fn sync_payload(dir: &File, name: &str, expected: &Payload) -> io::Result<()> {
    let handle = relative(dir, name, OFlags::PATH)?;
    if file_meta(&handle, MAX_FILE, false)? != expected.stamp {
        return Err(invalid("payload changed before syncing the reviewed file"));
    }
    let file = File::from(nix::open(
        fd_path(&handle),
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOATIME,
        Mode::empty(),
    )?);
    file.sync_all()?;
    if file_meta(&relative(dir, name, OFlags::PATH)?, MAX_FILE, false)? != expected.stamp {
        return Err(invalid("payload changed after syncing the reviewed file"));
    }
    Ok(())
}

fn presence(dir: &File, name: &str, expected: &Payload) -> io::Result<Presence> {
    let inspect = || {
        let file = relative(dir, name, OFlags::PATH)?;
        let stamp = file_meta(&file, MAX_FILE, false)?;
        if !expected.stamp.same_object(&stamp) {
            // Do not read the content of a foreign occupant.
            return Ok(Presence::Other);
        }
        let (stamp, bytes) = read_bounded(&file, MAX_FILE, false)?;
        if file_meta(&relative(dir, name, OFlags::PATH)?, MAX_FILE, false)? != stamp {
            return Err(invalid("file identity changed while inspecting its name"));
        }
        let current = Payload {
            stamp,
            content: blake3::hash(&bytes).to_hex().to_string(),
        };
        Ok(if expected.same_file(&current) {
            Presence::Match(current)
        } else {
            Presence::Other
        })
    };
    match inspect() {
        Ok(found) => Ok(found),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Presence::Missing),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::PermissionDenied
            ) || error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error())
                || error.raw_os_error() == Some(rustix::io::Errno::XDEV.raw_os_error()) =>
        {
            Ok(Presence::Other)
        }
        Err(error) => Err(error),
    }
}

fn save_record(journal: &File, name: &str, bytes: &[u8]) -> io::Result<()> {
    let path = fd_path(journal);
    let mut temp = tempfile::NamedTempFile::new_in(&path)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path.join(name))?;
    journal.sync_all()
}

fn read_record(journal: &File, name: &str) -> io::Result<Option<Vec<u8>>> {
    match relative(journal, name, OFlags::PATH) {
        Ok(file) => Ok(Some(read_bounded(&file, MAX_JOURNAL, true)?.1)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn mark(journal: &File, name: &str, value: &str) -> io::Result<()> {
    match read_record(journal, name)? {
        Some(previous) if previous == value.as_bytes() => journal.sync_all(),
        Some(_) => Err(invalid("journal marker does not match the reviewed phase")),
        None => save_record(journal, name, value.as_bytes()),
    }
}

fn check_marker(journal: &File, name: &str, expected: &str) -> io::Result<bool> {
    match read_record(journal, name)? {
        None => Ok(false),
        Some(bytes) if bytes == expected.as_bytes() => Ok(true),
        Some(_) => Err(invalid("journal marker does not match its receipt")),
    }
}

fn phases(journal: &File, id: &str) -> io::Result<Phases> {
    let forward = check_marker(journal, &format!("{id}.renamed"), id)?;
    let restored = check_marker(journal, &format!("{id}.restored"), id)?;
    let undo = read_record(journal, &format!("{id}.undo"))?
        .map(|value| {
            let value = String::from_utf8(value).map_err(|_| invalid("invalid undo marker"))?;
            valid_id(&value)
                .then_some(value)
                .ok_or_else(|| invalid("invalid undo marker"))
        })
        .transpose()?;
    if restored && undo.is_none() {
        return Err(invalid("restored marker has no preceding undo intent"));
    }
    Ok(Phases {
        forward,
        undo,
        restored,
    })
}

fn move_no_clobber(from_dir: &File, from: &str, to_dir: &File, to: &str) -> io::Result<()> {
    nix::renameat_with(from_dir, from, to_dir, to, RenameFlags::NOREPLACE)?;
    Ok(())
}

fn plan(folder: &Folder, source: &str, options: &Options<'_>) -> io::Result<Plan> {
    let result = preview_at(
        &fd_path(&folder.dir),
        &folder.path,
        &[source.into()],
        options,
    )?;
    let row = &result.rows[0];
    if row.status != Status::Proposed || super::key(&row.source) == super::key(&row.proposed_name) {
        return Err(invalid(
            "the target must be unused and different by more than case or normalization",
        ));
    }
    Ok(Plan {
        schema: 1,
        folder: folder.id,
        original: row.source.clone(),
        proposed: row.proposed_name.clone(),
        payload: payload(&folder.dir, source)?,
        operation: Operation::Rename,
        batch: None,
    })
}

fn hold_name(folder: (u64, u64), source: &str, payload: &Payload) -> io::Result<String> {
    fingerprint(&("pira-manual-hold-v1", folder, source, payload))
        .map(|value| format!("hold-{value}.payload"))
}

fn manual_source_allowed(folder: &Folder, source: &str) -> bool {
    portable(source)
        && !folder.path.components().any(|part| {
            part.as_os_str()
                .to_str()
                .is_some_and(|value| super::key(value) == "target")
        })
        && !matches!(
            Path::new(source)
                .extension()
                .and_then(|ext| ext.to_str())
                .map(super::key)
                .as_deref(),
            Some("pyc" | "pyo")
        )
}

fn hold_folder_allowed(folder: &Folder) -> bool {
    !folder.path.components().any(|part| {
        let name = crate::organize::key(part.as_os_str().to_str().unwrap_or_default());
        crate::plan::is_browser_scope(std::ffi::OsStr::new(&name))
            || matches!(
                name.as_str(),
                "chrome"
                    | "chrome for testing"
                    | "brave"
                    | "edge"
                    | "vivaldi"
                    | "opera"
                    | "waterfox"
                    | "librewolf"
                    | "floorp"
                    | "zen"
                    | "user data"
                    | "profiles"
                    | "cache2"
                    | "code cache"
                    | "gpucache"
            )
    })
}

fn hold_name_allowed(name: &str) -> bool {
    // Also refuse characteristic state files when a known profile has been
    // moved to an otherwise unrecognized directory. This does not prove an
    // arbitrary selected file is unrelated to a browser or other live app.
    !matches!(
        crate::organize::key(name).as_str(),
        "cookies"
            | "cookies.sqlite"
            | "history"
            | "login data"
            | "places.sqlite"
            | "logins.json"
            | "web data"
            | "local state"
            | "secure preferences"
            | "sessionstore.jsonlz4"
            | "key4.db"
            | "cert9.db"
    )
}

fn manual_plan(folder: &Folder, source: &str) -> io::Result<Plan> {
    // Keep the single-file and batch entry points on the same policy. Do not
    // apply new-hold rules when inspecting or restoring an existing receipt.
    if !hold_folder_allowed(folder) || crate::plan::is_protected_cleanup_path(&folder.path, false) {
        return Err(invalid(
            "cleanup holds are unavailable in protected folders",
        ));
    }
    if !hold_name_allowed(source) {
        return Err(invalid(
            "known browser profile files are excluded from holds",
        ));
    }
    if !manual_source_allowed(folder, source) || equivalent_names(folder, source)? != [source] {
        return Err(invalid(
            "choose one exact, eligible filename in this folder",
        ));
    }
    let payload = payload(&folder.dir, source)?;
    let proposed = hold_name(folder.id, source, &payload)?;
    match folder.journal(false) {
        Ok(journal) => match relative(&journal, &proposed, OFlags::PATH) {
            Ok(_) => return Err(invalid("the reviewed hold name is already occupied")),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    Ok(Plan {
        schema: 1,
        folder: folder.id,
        original: source.into(),
        proposed,
        payload,
        operation: Operation::Quarantine,
        batch: None,
    })
}

fn verify_plan(folder: &Folder, plan: &Plan, id: &str, expected: Operation) -> io::Result<()> {
    if plan.schema != 1
        || plan.folder != folder.id
        || fingerprint(plan)? != id
        || !portable(&plan.original)
        || !portable(&plan.proposed)
        || plan.operation != expected
        || plan.batch.as_ref().is_some_and(|id| !valid_id(id))
    {
        return Err(invalid(
            "receipt does not match this directory or operation",
        ));
    }
    let valid = match plan.operation {
        Operation::Rename => {
            super::key(&plan.original) != super::key(&plan.proposed)
                && !plan.proposed.contains('~')
                && Path::new(&plan.proposed).extension() == Path::new(&plan.original).extension()
        }
        Operation::Quarantine => {
            manual_source_allowed(folder, &plan.original)
                && hold_name(plan.folder, &plan.original, &plan.payload)? == plan.proposed
        }
    };
    if !valid {
        return Err(invalid("receipt contains an invalid destination"));
    }
    Ok(())
}

fn equivalent_names(folder: &Folder, name: &str) -> io::Result<Vec<String>> {
    let wanted = super::key(name);
    let mut names = Vec::new();
    for (i, entry) in fs::read_dir(fd_path(&folder.dir))?.enumerate() {
        if i >= super::MAX_FOLDER_ENTRIES {
            return Err(invalid("too many folder entries to review safely"));
        }
        let entry = entry?
            .file_name()
            .into_string()
            .map_err(|_| invalid("folder contains an unscreenable name"))?;
        if super::key(&entry) == wanted {
            names.push(entry);
            if names.len() == 2 {
                // One exact name is eligible; two equivalent names already block it.
                break;
            }
        }
    }
    Ok(names)
}

fn proposed_dir<'a>(folder: &'a Folder, journal: &'a File, plan: &Plan) -> &'a File {
    match plan.operation {
        Operation::Rename => &folder.dir,
        Operation::Quarantine => journal,
    }
}

fn sync_move_parents(
    folder: &Folder,
    journal: &File,
    plan: &Plan,
    restoring: bool,
) -> io::Result<()> {
    // When two directory entries change, sync the destination first and both
    // parents before a completion marker. A failed sync is never success.
    if plan.operation == Operation::Quarantine && !restoring {
        journal.sync_all()?;
    }
    folder.dir.sync_all()?;
    if plan.operation == Operation::Quarantine && restoring {
        journal.sync_all()?;
    }
    Ok(())
}

fn observe(folder: &Folder, journal: &File, plan: &Plan, id: &str) -> io::Result<Observation> {
    let markers = phases(journal, id)?;
    let original = presence(&folder.dir, &plan.original, &plan.payload)?;
    let proposed = presence(
        proposed_dir(folder, journal, plan),
        &plan.proposed,
        &plan.payload,
    )?;
    let mut undo_approval = None;
    let state = match (original, proposed) {
        (Presence::Match(_), Presence::Missing) if markers.undo.is_some() => {
            if markers.restored {
                State::Restored
            } else {
                State::RestoredRecovered
            }
        }
        (Presence::Match(value), Presence::Missing)
            if !markers.forward && value == plan.payload =>
        {
            State::PendingRename
        }
        (Presence::Other, Presence::Match(_)) if !markers.restored => State::UndoCollision,
        (Presence::Missing, Presence::Match(value)) if !markers.restored => {
            if !equivalent_names(folder, &plan.original)?.is_empty() {
                return Ok(Observation {
                    state: State::UndoCollision,
                    undo_approval: None,
                });
            }
            let token = fingerprint(&("pira-organizer-undo-v1", id, value))?;
            match &markers.undo {
                Some(prior) if prior != &token => State::Conflict,
                prior => {
                    undo_approval = Some(token);
                    if prior.is_some() {
                        State::UndoPending
                    } else if markers.forward {
                        State::Renamed
                    } else {
                        State::RenamedRecovered
                    }
                }
            }
        }
        _ => State::Conflict,
    };
    Ok(Observation {
        state,
        undo_approval,
    })
}

fn with_quarantine_fields(mut reply: Value, plan: &Plan) -> Value {
    if plan.operation == Operation::Quarantine {
        reply["operation"] = json!("manual_quarantine");
        reply["held_path"] = json!(format!("{JOURNAL}/{}", plan.proposed));
        reply["reclaimed_bytes"] = json!(0);
        reply["cache_safe"] = json!(false);
    }
    reply
}

fn result(folder: &Folder, plan: &Plan, id: &str, observed: Observation) -> Value {
    let mut reply = json!({
            "state": observed.state.name(plan.operation),
            "receipt": id,
            "folder": folder.path,
            "original": plan.original,
            "proposed": plan.proposed,
            "undo_approval": observed.undo_approval,
            "saved_catalogs": "Refresh saved catalogs explicitly; no index was updated.",
            "overwrite": false,
            "permanent_deletion": false,
    });
    if let Some(batch) = &plan.batch {
        reply["batch_receipt"] = json!(batch);
    }
    with_quarantine_fields(reply, plan)
}

fn operation_error(
    folder: &Folder,
    journal: &File,
    plan: &Plan,
    id: &str,
    error: io::Error,
) -> io::Error {
    let observation = observe(folder, journal, plan, id)
        .ok()
        .map_or("unknown", |seen| seen.state.name(plan.operation));
    io::Error::other(format!(
        "{error}; receipt {id}; observed {observation} (durability not confirmed). Inspect the receipt before retrying."
    ))
}

pub(super) fn rename_one(
    path: &Path,
    source: &str,
    options: &Options<'_>,
    approval: Option<&str>,
) -> io::Result<Value> {
    apply(path, approval, |folder| plan(folder, source, options))
}

pub(super) fn quarantine(path: &Path, source: &str, approval: Option<&str>) -> io::Result<Value> {
    apply(path, approval, |folder| manual_plan(folder, source))
}

pub(super) fn quarantine_indexed(entry: &crate::scan::Entry) -> io::Result<Value> {
    let folder = entry
        .path
        .parent()
        .ok_or_else(|| invalid("choose one indexed file"))?;
    let source = entry
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("choose one indexed file with a supported name"))?;
    apply(folder, None, |folder| {
        let plan = manual_plan(folder, source)?;
        let stamp = &plan.payload.stamp;
        entry.require_indexed_identity(crate::scan::IndexedIdentity {
            dev: stamp.dev,
            ino: stamp.ino,
            size: stamp.size,
            mode: stamp.mode,
            mtime: stamp.mtime,
            ctime: stamp.ctime,
        })?;
        Ok(plan)
    })
}

fn apply(
    path: &Path,
    approval: Option<&str>,
    prepare: impl Fn(&Folder) -> io::Result<Plan>,
) -> io::Result<Value> {
    let folder = Folder::open(path)?;
    let prepared = prepare(&folder).map_err(|error| match approval {
        Some(id) if valid_id(id) => io::Error::other(format!(
            "could not revalidate the reviewed file operation ({error}); no new move attempted; inspect receipt {id} if this action was already attempted",
        )),
        _ => error,
    })?;
    let id = fingerprint(&prepared)?;
    let Some(approval) = approval else {
        let mut reply = json!({
            "state": "review_only",
            "receipt": id,
            "approval": id,
            "folder": folder.path,
            "original": prepared.original,
            "proposed": prepared.proposed,
            "logical_bytes": prepared.payload.stamp.size,
            "overwrite": false,
            "permanent_deletion": false,
        });
        if prepared.operation == Operation::Rename {
            reply["keeps"] = json!("final extension");
        }
        return Ok(with_quarantine_fields(reply, &prepared));
    };
    if approval != id {
        return Err(invalid(
            "the exact review is stale or does not match; no file moved",
        ));
    }

    // Record exact intent before taking any step that changes a file's name.
    let journal = folder.journal(true).map_err(|error| {
        io::Error::other(format!(
            "could not open a private durable journal ({error}); receipt {id}; no file moved",
        ))
    })?;
    apply_prepared(&folder, &journal, &prepared, &id, || {
        if prepare(&folder)? != prepared {
            return Err(invalid("reviewed names changed after preparing the intent"));
        }
        Ok(())
    })
}

fn apply_prepared(
    folder: &Folder,
    journal: &File,
    prepared: &Plan,
    id: &str,
    revalidate_names: impl FnOnce() -> io::Result<()>,
) -> io::Result<Value> {
    let intent_name = format!("{id}.intent.json");
    let bytes = serde_json::to_vec(prepared).map_err(io::Error::other)?;
    (|| match read_record(journal, &intent_name)? {
        Some(found) if found == bytes => journal.sync_all(),
        Some(_) => Err(invalid("intent conflicts with the existing receipt")),
        None => save_record(journal, &intent_name, &bytes),
    })()
    .map_err(|error| {
        io::Error::other(format!(
            "could not make the operation intent durable ({error}); receipt {id}; no file moved",
        ))
    })?;
    let execution = (|| {
        let observed = observe(folder, journal, prepared, id)?;
        if observed.state != State::PendingRename {
            return Err(invalid("existing receipt is not pending the reviewed move"));
        }
        folder.verify_scope()?;
        folder.verify_journal(journal)?;
        revalidate_names()?;
        if payload(&folder.dir, &prepared.original)? != prepared.payload {
            return Err(invalid(
                "source or destination changed after preparing the intent",
            ));
        }
        sync_payload(&folder.dir, &prepared.original, &prepared.payload)?;
        folder.verify_scope()?;
        folder.verify_journal(journal)?;
        move_no_clobber(
            &folder.dir,
            &prepared.original,
            proposed_dir(folder, journal, prepared),
            &prepared.proposed,
        )?;
        if observe(folder, journal, prepared, id)?.state != State::RenamedRecovered {
            return Err(invalid(
                "destination does not match the reviewed file; no automatic rollback was attempted",
            ));
        }
        sync_move_parents(folder, journal, prepared, false)?;
        mark(journal, &format!("{id}.renamed"), id)?;
        folder.verify_scope()?;
        folder.verify_journal(journal)?;
        observe(folder, journal, prepared, id)
    })()
    .map_err(|error| operation_error(folder, journal, prepared, id, error))?;
    if execution.state != State::Renamed {
        return Err(operation_error(
            folder,
            journal,
            prepared,
            id,
            invalid("the move changed during completion"),
        ));
    }
    Ok(result(folder, prepared, id, execution))
}

pub(super) fn receipt(path: &Path, id: &str, undo: Option<&str>) -> io::Result<Value> {
    inspect_receipt(path, id, undo, Operation::Rename)
}

pub(super) fn quarantine_receipt(
    path: &Path,
    id: &str,
    restore: Option<&str>,
) -> io::Result<Value> {
    inspect_receipt(path, id, restore, Operation::Quarantine)
}

fn inspect_receipt(
    path: &Path,
    id: &str,
    undo: Option<&str>,
    operation: Operation,
) -> io::Result<Value> {
    if !valid_id(id) {
        return Err(invalid("use the lowercase 64-character receipt"));
    }
    let folder = Folder::open(path)?;
    let journal = folder.journal(false)?;
    let serialized = read_record(&journal, &format!("{id}.intent.json"))?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "reviewed intent not found"))?;
    let plan: Plan = serde_json::from_slice(&serialized).map_err(io::Error::other)?;
    verify_plan(&folder, &plan, id, operation)?;
    if operation == Operation::Quarantine
        && let Some(batch) = &plan.batch
    {
        batch::verify_hold_child(&folder, &journal, &plan, batch, id)?;
    }
    let observed = observe(&folder, &journal, &plan, id)?;
    let Some(approval) = undo else {
        return Ok(result(&folder, &plan, id, observed));
    };
    if observed.undo_approval.as_deref() != Some(approval) {
        return Err(invalid(format!(
            "cannot undo with this review ({}); no file moved. Check the receipt for the current state.",
            observed.state.name(plan.operation),
        )));
    }

    let execution = (|| {
        folder.verify_scope()?;
        folder.verify_journal(&journal)?;
        mark(&journal, &format!("{id}.undo"), approval)?;
        let before = observe(&folder, &journal, &plan, id)?;
        if before.state != State::UndoPending || before.undo_approval.as_deref() != Some(approval) {
            return Err(invalid("the reviewed undo no longer matches the current names"));
        }
        let held_in = proposed_dir(&folder, &journal, &plan);
        let current = payload(held_in, &plan.proposed)?;
        if fingerprint(&("pira-organizer-undo-v1", id, &current))? != approval {
            return Err(invalid("the reviewed file changed before undo"));
        }
        sync_payload(held_in, &plan.proposed, &current)?;
        folder.verify_journal(&journal)?;
        move_no_clobber(held_in, &plan.proposed, &folder.dir, &plan.original)?;
        if observe(&folder, &journal, &plan, id)?.state != State::RestoredRecovered {
            return Err(invalid("restored name does not match the reviewed file; no automatic rollback was attempted"));
        }
        sync_move_parents(&folder, &journal, &plan, true)?;
        mark(&journal, &format!("{id}.restored"), id)?;
        folder.verify_scope()?;
        folder.verify_journal(&journal)?;
        observe(&folder, &journal, &plan, id)
    })().map_err(|error| operation_error(&folder, &journal, &plan, id, error))?;
    if execution.state != State::Restored {
        return Err(operation_error(
            &folder,
            &journal,
            &plan,
            id,
            invalid("undo changed during completion"),
        ));
    }
    Ok(result(&folder, &plan, id, execution))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organize::Order;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn options() -> Options<'static> {
        Options {
            prefix: "مرتب",
            start: 7,
            digits: 3,
            order: Order::Selection,
        }
    }

    fn fixture() -> tempfile::TempDir {
        // /tmp may be tmpfs; these durability tests use the checkout's volume.
        let dir = tempfile::Builder::new()
            .prefix("pira-rename-fixture-")
            .tempdir_in(std::env::current_dir().unwrap())
            .unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.path().join("گزارش.tar.gz"), b"example bytes").unwrap();
        dir
    }

    const SOURCE: &str = "گزارش.tar.gz";
    const TARGET: &str = "مرتب-007.gz";

    fn field(value: &Value, key: &str) -> String {
        value[key].as_str().unwrap().to_owned()
    }

    fn preview(root: &Path) -> String {
        let review = rename_one(root, SOURCE, &options(), None).unwrap();
        assert_eq!(review["state"], "review_only");
        assert_eq!(review["proposed"], TARGET);
        field(&review, "approval")
    }

    fn contents(root: &Path, name: &str) -> Vec<u8> {
        fs::read(root.join(name)).unwrap()
    }

    fn assert_restored(root: &Path) {
        assert_eq!(contents(root, SOURCE), b"example bytes");
        assert!(!root.join(TARGET).exists());
    }

    #[test]
    fn indexed_hold_refuses_replaced_or_rewritten_file_before_review() {
        let root = fixture();
        crate::scan::assert_indexed_review_guard(&root.path().join(SOURCE), quarantine_indexed);
        assert!(!root.path().join(JOURNAL).exists());
    }

    #[test]
    fn explicit_review_then_round_trip_refuses_undo_collision_and_never_overwrites() {
        let root = fixture();
        let id = preview(root.path());
        assert!(!root.path().join(JOURNAL).exists()); // dropping review is a no-op
        assert_restored(root.path());

        let moved = rename_one(root.path(), SOURCE, &options(), Some(&id)).unwrap();
        assert_eq!(moved["state"], "renamed");
        assert!(!root.path().join(SOURCE).exists());
        assert_eq!(contents(root.path(), TARGET), b"example bytes");
        let undo = field(&receipt(root.path(), &id, None).unwrap(), "undo_approval");
        fs::write(root.path().join(SOURCE), b"new occupant").unwrap();
        assert_eq!(
            receipt(root.path(), &id, None).unwrap()["state"],
            "undo_blocked_original_occupied"
        );
        assert!(receipt(root.path(), &id, Some(&undo)).is_err());
        assert_eq!(contents(root.path(), SOURCE), b"new occupant");
        assert_eq!(contents(root.path(), TARGET), b"example bytes");
        let journal = root.path().join(JOURNAL);
        assert!(!journal.join(format!("{id}.undo")).exists());
        fs::rename(
            root.path().join(SOURCE),
            root.path().join("separate-occupant"),
        )
        .unwrap();

        let restored = receipt(root.path(), &id, Some(&undo)).unwrap();
        assert_eq!(restored["state"], "restored");
        assert_restored(root.path());
        assert_eq!(contents(root.path(), "separate-occupant"), b"new occupant");
        assert_eq!(
            receipt(root.path(), &id, None).unwrap()["state"],
            "restored"
        );
        assert!(receipt(root.path(), &id, Some(&undo)).is_err());
        for name in [
            format!("{id}.intent.json"),
            format!("{id}.renamed"),
            format!("{id}.undo"),
            format!("{id}.restored"),
        ] {
            assert_eq!(
                fs::metadata(journal.join(name)).unwrap().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn replays_all_durable_intent_and_missing_marker_windows_without_guessing() {
        let root = fixture();
        let id = preview(root.path());
        {
            let folder = Folder::open(root.path()).unwrap();
            let prepared = plan(&folder, SOURCE, &options()).unwrap();
            let journal = folder.journal(true).unwrap();
            save_record(
                &journal,
                &format!("{id}.intent.json"),
                &serde_json::to_vec(&prepared).unwrap(),
            )
            .unwrap();
        }
        assert_eq!(
            receipt(root.path(), &id, None).unwrap()["state"],
            "pending_rename"
        );
        assert_restored(root.path());

        // Crash after rename/dir sync, before its completion phase marker.
        {
            let folder = Folder::open(root.path()).unwrap();
            move_no_clobber(&folder.dir, SOURCE, &folder.dir, TARGET).unwrap();
            folder.dir.sync_all().unwrap();
        }
        let recovered = receipt(root.path(), &id, None).unwrap();
        assert_eq!(recovered["state"], "renamed_recovered");
        let undo = field(&recovered, "undo_approval");
        {
            let folder = Folder::open(root.path()).unwrap();
            let journal = folder.journal(false).unwrap();
            mark(&journal, &format!("{id}.undo"), &undo).unwrap();
        }
        let pending = receipt(root.path(), &id, None).unwrap();
        assert_eq!(pending["state"], "undo_pending");
        assert_eq!(field(&pending, "undo_approval"), undo);

        // Crash after undo move, before recording restored phase.
        {
            let folder = Folder::open(root.path()).unwrap();
            move_no_clobber(&folder.dir, TARGET, &folder.dir, SOURCE).unwrap();
            folder.dir.sync_all().unwrap();
        }
        let restored = receipt(root.path(), &id, None).unwrap();
        assert_eq!(restored["state"], "restored_recovered");
        assert!(restored["undo_approval"].is_null());
        assert!(receipt(root.path(), &id, Some(&undo)).is_err());
        assert_restored(root.path());
    }

    #[test]
    fn an_intent_without_a_move_can_be_explicitly_retried_or_left_alone() {
        let root = fixture();
        let id = preview(root.path());
        {
            let folder = Folder::open(root.path()).unwrap();
            let prepared = plan(&folder, SOURCE, &options()).unwrap();
            let journal = folder.journal(true).unwrap();
            save_record(
                &journal,
                &format!("{id}.intent.json"),
                &serde_json::to_vec(&prepared).unwrap(),
            )
            .unwrap();
            assert!(Folder::open(root.path()).is_err());
        }
        assert_eq!(
            receipt(root.path(), &id, None).unwrap()["state"],
            "pending_rename"
        );
        assert_restored(root.path());
        let applied = rename_one(root.path(), SOURCE, &options(), Some(&id)).unwrap();
        assert_eq!(applied["state"], "renamed");
        assert_eq!(contents(root.path(), TARGET), b"example bytes");
    }

    #[test]
    fn stale_source_and_new_destination_never_create_intent_or_move() {
        let root = fixture();
        let initial = preview(root.path());
        fs::write(root.path().join(SOURCE), b"example edits").unwrap();
        assert!(rename_one(root.path(), SOURCE, &options(), Some(&initial)).is_err());
        let fresh = preview(root.path());
        fs::write(root.path().join(TARGET), b"someone already here").unwrap();
        assert!(rename_one(root.path(), SOURCE, &options(), Some(&fresh)).is_err());
        assert!(!root.path().join(JOURNAL).exists());
        assert_eq!(contents(root.path(), SOURCE), b"example edits");
        assert_eq!(contents(root.path(), TARGET), b"someone already here");
    }

    #[test]
    fn rejects_permission_and_journal_namespace_failures_without_moving_files() {
        let root = fixture();
        let id = preview(root.path());
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(rename_one(root.path(), SOURCE, &options(), Some(&id)).is_err());
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let foreign = root.path().join("untouched");
        fs::create_dir(&foreign).unwrap();
        symlink(&foreign, root.path().join(JOURNAL)).unwrap();
        assert!(rename_one(root.path(), SOURCE, &options(), Some(&id)).is_err());
        assert!(fs::read_dir(&foreign).unwrap().next().is_none());
        fs::remove_file(root.path().join(JOURNAL)).unwrap();
        fs::write(
            root.path().join(JOURNAL),
            b"must not replace journal occupant",
        )
        .unwrap();
        assert!(rename_one(root.path(), SOURCE, &options(), Some(&id)).is_err());
        assert_eq!(
            contents(root.path(), JOURNAL),
            b"must not replace journal occupant"
        );
        assert_restored(root.path());
    }

    #[test]
    fn case_only_names_and_replaced_journal_directory_are_refused() {
        let root = fixture();
        let case_source = root.path().join("Batch-001.JPG");
        fs::write(&case_source, b"preserve case").unwrap();
        let case_opts = Options {
            prefix: "batch",
            start: 1,
            ..options()
        };
        assert!(rename_one(root.path(), "Batch-001.JPG", &case_opts, None).is_err());
        assert!(!root.path().join(JOURNAL).exists());
        let folder = Folder::open(root.path()).unwrap();
        let original_journal = folder.journal(true).unwrap();
        fs::rename(
            root.path().join(JOURNAL),
            root.path().join("different-name"),
        )
        .unwrap();
        fs::create_dir(root.path().join(JOURNAL)).unwrap();
        fs::set_permissions(root.path().join(JOURNAL), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(folder.verify_journal(&original_journal).is_err());
        assert_restored(root.path());
        assert_eq!(fs::read(case_source).unwrap(), b"preserve case");
    }

    #[test]
    fn treats_a_replaced_payload_as_conflict_and_refuses_equivalent_original_alias() {
        let root = fixture();
        let id = preview(root.path());
        rename_one(root.path(), SOURCE, &options(), Some(&id)).unwrap();
        let elsewhere = root.path().join("expected-bytes");
        fs::rename(root.path().join(TARGET), &elsewhere).unwrap();
        fs::write(root.path().join(TARGET), b"example bytes").unwrap();
        let conflict = receipt(root.path(), &id, None).unwrap();
        assert_eq!(conflict["state"], "conflict");
        assert!(conflict["undo_approval"].is_null());
        fs::rename(root.path().join(TARGET), root.path().join("foreign-bytes")).unwrap();
        fs::rename(&elsewhere, root.path().join(TARGET)).unwrap();
        let undo = field(&receipt(root.path(), &id, None).unwrap(), "undo_approval");
        let alias = SOURCE.replace(".gz", ".GZ");
        fs::write(root.path().join(&alias), b"alias occupant").unwrap();
        assert_eq!(
            receipt(root.path(), &id, None).unwrap()["state"],
            "undo_blocked_original_occupied"
        );
        assert!(receipt(root.path(), &id, Some(&undo)).is_err());
        assert_eq!(contents(root.path(), &alias), b"alias occupant");
    }
}

#[cfg(test)]
mod quarantine_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::Builder::new()
            .prefix("pira-hold-fixture-")
            .tempdir_in(std::env::current_dir().unwrap())
            .unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.path().join(SOURCE), BYTES).unwrap();
        dir
    }

    const SOURCE: &str = "یادداشت.tmp";
    const BYTES: &[u8] = b"not proven to be disposable\0\xff";

    #[test]
    fn private_hold_is_no_clobber_durable_and_never_reports_reclaimed_space() {
        let root = fixture();
        let review = quarantine(root.path(), SOURCE, None).unwrap();
        assert_eq!(review["state"], "review_only");
        assert_eq!(review["reclaimed_bytes"], 0);
        assert_eq!(review["cache_safe"], false);
        assert!(!root.path().join(JOURNAL).exists());
        let id = review["approval"].as_str().unwrap();
        let held = root.path().join(review["held_path"].as_str().unwrap());
        let result = quarantine(root.path(), SOURCE, Some(id)).unwrap();
        assert_eq!(result["state"], "quarantined");
        assert_eq!(result["reclaimed_bytes"], 0);
        assert_eq!(result["permanent_deletion"], false);
        assert!(!root.path().join(SOURCE).exists());
        assert_eq!(fs::read(&held).unwrap(), BYTES);
        assert!(receipt(root.path(), id, None).is_err());
        let reviewed = quarantine_receipt(root.path(), id, None).unwrap();
        let restore = reviewed["undo_approval"].as_str().unwrap();
        fs::write(root.path().join(SOURCE), b"new original-name occupant").unwrap();
        let blocked = quarantine_receipt(root.path(), id, None).unwrap();
        assert_eq!(blocked["state"], "undo_blocked_original_occupied");
        assert!(quarantine_receipt(root.path(), id, Some(restore)).is_err());
        assert_eq!(fs::read(&held).unwrap(), BYTES);
        assert_eq!(
            fs::read(root.path().join(SOURCE)).unwrap(),
            b"new original-name occupant"
        );
        fs::rename(
            root.path().join(SOURCE),
            root.path().join("replacement-saved"),
        )
        .unwrap();
        let result = quarantine_receipt(root.path(), id, Some(restore)).unwrap();
        assert_eq!(result["state"], "restored");
        assert_eq!(result["reclaimed_bytes"], 0);
        assert_eq!(fs::read(root.path().join(SOURCE)).unwrap(), BYTES);
        assert_eq!(
            fs::read(root.path().join("replacement-saved")).unwrap(),
            b"new original-name occupant"
        );
        assert!(!held.exists());
    }

    #[test]
    fn journal_replay_retains_both_cross_directory_move_phases() {
        let root = fixture();
        let id;
        {
            let folder = Folder::open(root.path()).unwrap();
            let prepared = manual_plan(&folder, SOURCE).unwrap();
            id = fingerprint(&prepared).unwrap();
            let journal = folder.journal(true).unwrap();
            save_record(
                &journal,
                &format!("{id}.intent.json"),
                &serde_json::to_vec(&prepared).unwrap(),
            )
            .unwrap();
        }
        assert_eq!(
            quarantine_receipt(root.path(), &id, None).unwrap()["state"],
            "pending_quarantine"
        );
        assert_eq!(fs::read(root.path().join(SOURCE)).unwrap(), BYTES);
        let target = {
            let folder = Folder::open(root.path()).unwrap();
            let prepared = manual_plan(&folder, SOURCE).unwrap();
            let journal = folder.journal(false).unwrap();
            move_no_clobber(&folder.dir, SOURCE, &journal, &prepared.proposed).unwrap();
            sync_move_parents(&folder, &journal, &prepared, false).unwrap();
            prepared.proposed
        };
        let held = quarantine_receipt(root.path(), &id, None).unwrap();
        assert_eq!(held["state"], "quarantined_recovered");
        let undo = held["undo_approval"].as_str().unwrap();
        {
            let folder = Folder::open(root.path()).unwrap();
            let journal = folder.journal(false).unwrap();
            mark(&journal, &format!("{id}.undo"), undo).unwrap();
        }
        assert_eq!(
            quarantine_receipt(root.path(), &id, None).unwrap()["state"],
            "undo_pending"
        );
        {
            let folder = Folder::open(root.path()).unwrap();
            let journal = folder.journal(false).unwrap();
            move_no_clobber(&journal, &target, &folder.dir, SOURCE).unwrap();
            folder.dir.sync_all().unwrap();
            journal.sync_all().unwrap();
        }
        assert_eq!(
            quarantine_receipt(root.path(), &id, None).unwrap()["state"],
            "restored_recovered"
        );
        assert_eq!(fs::read(root.path().join(SOURCE)).unwrap(), BYTES);
    }

    #[test]
    fn old_rename_receipt_serialization_and_operation_separation_are_preserved() {
        #[derive(Serialize)]
        struct OldPlan<'a> {
            schema: u8,
            folder: (u64, u64),
            original: &'a str,
            proposed: &'a str,
            payload: &'a Payload,
        }

        let root = fixture();
        let id = {
            let folder = Folder::open(root.path()).unwrap();
            let current = plan(
                &folder,
                SOURCE,
                &Options {
                    prefix: "renamed",
                    start: 1,
                    digits: 3,
                    order: super::super::Order::Selection,
                },
            )
            .unwrap();
            let old = OldPlan {
                schema: current.schema,
                folder: current.folder,
                original: &current.original,
                proposed: &current.proposed,
                payload: &current.payload,
            };
            assert_eq!(
                serde_json::to_vec(&current).unwrap(),
                serde_json::to_vec(&old).unwrap()
            );
            let id = fingerprint(&old).unwrap();
            assert_eq!(fingerprint(&current).unwrap(), id);
            let legacy: Plan = serde_json::from_slice(&serde_json::to_vec(&old).unwrap()).unwrap();
            assert_eq!(legacy.operation, Operation::Rename);
            let journal = folder.journal(true).unwrap();
            save_record(
                &journal,
                &format!("{id}.intent.json"),
                &serde_json::to_vec(&old).unwrap(),
            )
            .unwrap();
            id
        };
        assert_eq!(
            receipt(root.path(), &id, None).unwrap()["state"],
            "pending_rename"
        );
        assert!(quarantine_receipt(root.path(), &id, None).is_err());
    }

    #[test]
    fn stale_reviews_links_active_provider_scopes_and_occupied_hold_are_refused() {
        let root = fixture();
        let review = quarantine(root.path(), SOURCE, None).unwrap();
        fs::write(root.path().join(SOURCE), b"changed bytes").unwrap();
        assert!(quarantine(root.path(), SOURCE, review["approval"].as_str()).is_err());
        assert!(!root.path().join(JOURNAL).exists());
        fs::write(
            root.path().join("python.cpython-312.pyc"),
            b"only review Python caches",
        )
        .unwrap();
        assert!(quarantine(root.path(), "python.cpython-312.pyc", None).is_err());
        let cargo_target = root.path().join("target");
        fs::create_dir(&cargo_target).unwrap();
        fs::set_permissions(&cargo_target, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(
            cargo_target.join("debug.d"),
            b"dedicated Cargo lock required",
        )
        .unwrap();
        assert!(quarantine(&cargo_target, "debug.d", None).is_err());
        let review = quarantine(root.path(), SOURCE, None).unwrap();
        let occupied = root.path().join(review["held_path"].as_str().unwrap());
        fs::create_dir(root.path().join(JOURNAL)).unwrap();
        fs::set_permissions(root.path().join(JOURNAL), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(&occupied, b"hold destination belongs to another file").unwrap();
        assert!(quarantine(root.path(), SOURCE, review["approval"].as_str()).is_err());
        assert_eq!(
            fs::read(occupied).unwrap(),
            b"hold destination belongs to another file"
        );
        assert_eq!(
            fs::read(root.path().join(SOURCE)).unwrap(),
            b"changed bytes"
        );
    }
}
