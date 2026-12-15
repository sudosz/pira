//! One-file rename/undo with a durable intent and exact no-clobber operations.
use super::{Options, Status, chosen_folder, invalid, portable, preview_at};
use rustix::fs::{self as nix, CWD, FlockOperation, Mode, OFlags, RenameFlags, ResolveFlags};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
};

const JOURNAL: &str = ".pira-organizer";
const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_JOURNAL: u64 = 4096;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    schema: u8,
    folder: (u64, u64),
    original: String,
    proposed: String,
    payload: Payload,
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
    fn name(self) -> &'static str {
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
        return Err(invalid(
            "choose an owner-only private directory (for example mode 0700)",
        ));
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
            return Err(invalid(
                "filesystem is not in the supported local rename set",
            ));
        }
        nix::flock(&dir, FlockOperation::NonBlockingLockExclusive)
            .map_err(|_| invalid("another Pira rename operation may be using this folder"))?;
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
        let live = relative(&self.dir, JOURNAL, OFlags::PATH | OFlags::DIRECTORY)?;
        let actual = private_dir(&live)?;
        let expected = private_dir(journal)?;
        if (actual.dev(), actual.ino()) != (expected.dev(), expected.ino()) {
            return Err(invalid("the private journal was replaced"));
        }
        Ok(())
    }

    fn journal(&self, create: bool) -> io::Result<File> {
        if create {
            match nix::mkdirat(&self.dir, JOURNAL, Mode::RWXU) {
                Ok(()) => {}
                Err(error) if error == rustix::io::Errno::EXIST => {}
                Err(error) => return Err(error.into()),
            }
            self.dir.sync_all()?;
        }
        let journal = relative(&self.dir, JOURNAL, OFlags::RDONLY | OFlags::DIRECTORY)?;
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
        return Err(invalid(
            "expected an owned supported regular file without extra links or shared writers",
        ));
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
        return Err(invalid("file changed while reading"));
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

fn move_no_clobber(folder: &Folder, from: &str, to: &str) -> io::Result<()> {
    nix::renameat_with(&folder.dir, from, &folder.dir, to, RenameFlags::NOREPLACE)?;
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
    })
}

fn verify_plan(folder: &Folder, plan: &Plan, id: &str) -> io::Result<()> {
    if plan.schema != 1
        || plan.folder != folder.id
        || fingerprint(plan)? != id
        || !portable(&plan.original)
        || !portable(&plan.proposed)
        || super::key(&plan.original) == super::key(&plan.proposed)
        || plan.proposed.contains('~')
        || Path::new(&plan.proposed).extension() != Path::new(&plan.original).extension()
    {
        return Err(invalid(
            "receipt does not match this directory or portable rename policy",
        ));
    }
    Ok(())
}

fn equivalent_occupant(folder: &Folder, name: &str) -> io::Result<bool> {
    let wanted = super::key(name);
    for (i, entry) in fs::read_dir(fd_path(&folder.dir))?.enumerate() {
        if i >= super::MAX_FOLDER_ENTRIES {
            return Err(invalid("too many folder entries to review undo safely"));
        }
        let entry = entry?
            .file_name()
            .into_string()
            .map_err(|_| invalid("folder contains an unscreenable name"))?;
        if super::key(&entry) == wanted {
            return Ok(true);
        }
    }
    Ok(false)
}

fn observe(folder: &Folder, journal: &File, plan: &Plan, id: &str) -> io::Result<Observation> {
    let markers = phases(journal, id)?;
    let original = presence(&folder.dir, &plan.original, &plan.payload)?;
    let proposed = presence(&folder.dir, &plan.proposed, &plan.payload)?;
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
            if equivalent_occupant(folder, &plan.original)? {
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

fn result(folder: &Folder, plan: &Plan, id: &str, observed: Observation) -> Value {
    json!({
        "state": observed.state.name(),
        "receipt": id,
        "folder": folder.path,
        "original": plan.original,
        "proposed": plan.proposed,
        "undo_approval": observed.undo_approval,
        "saved_catalogs": "Refresh saved catalogs explicitly; no index was updated.",
        "overwrite": false,
        "permanent_deletion": false,
    })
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
        .map_or("unknown", |seen| seen.state.name());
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
    let folder = Folder::open(path)?;
    let prepared = plan(&folder, source, options).map_err(|error| match approval {
        Some(id) if valid_id(id) => io::Error::other(format!(
            "could not revalidate rename ({error}); no new move attempted; inspect receipt {id} if this action was already attempted",
        )),
        _ => error,
    })?;
    let id = fingerprint(&prepared)?;
    let Some(approval) = approval else {
        return Ok(json!({
            "state": "review_only",
            "receipt": id,
            "approval": id,
            "folder": folder.path,
            "original": prepared.original,
            "proposed": prepared.proposed,
            "logical_bytes": prepared.payload.stamp.size,
            "keeps": "final extension",
            "overwrite": false,
            "permanent_deletion": false,
        }));
    };
    if approval != id {
        return Err(invalid(
            "the exact rename review is stale or does not match; no file moved",
        ));
    }

    // No bulk, overwrite or fallback rename exists. Record the intent before
    // taking any step that changes a user file's name.
    let journal = folder.journal(true).map_err(|error| {
        io::Error::other(format!(
            "could not open a private durable journal ({error}); receipt {id}; no file moved",
        ))
    })?;
    let intent_name = format!("{id}.intent.json");
    let bytes = serde_json::to_vec(&prepared).map_err(io::Error::other)?;
    (|| match read_record(&journal, &intent_name)? {
        Some(found) if found == bytes => journal.sync_all(),
        Some(_) => Err(invalid("intent conflicts with the existing receipt")),
        None => save_record(&journal, &intent_name, &bytes),
    })()
    .map_err(|error| {
        io::Error::other(format!(
            "could not make rename intent durable ({error}); receipt {id}; no file moved",
        ))
    })?;
    let execution = (|| {
        let observed = observe(&folder, &journal, &prepared, &id)?;
        if observed.state != State::PendingRename {
            return Err(invalid("existing receipt is not pending a fresh rename"));
        }
        folder.verify_scope()?;
        folder.verify_journal(&journal)?;
        if plan(&folder, source, options)? != prepared
            || payload(&folder.dir, &prepared.original)? != prepared.payload {
            return Err(invalid("source or destination changed after preparing the intent"));
        }
        sync_payload(&folder.dir, &prepared.original, &prepared.payload)?;
        folder.verify_journal(&journal)?;
        move_no_clobber(&folder, &prepared.original, &prepared.proposed)?;
        if observe(&folder, &journal, &prepared, &id)?.state != State::RenamedRecovered {
            return Err(invalid("renamed name does not match the reviewed file; no automatic rollback was attempted"));
        }
        folder.dir.sync_all()?;
        mark(&journal, &format!("{id}.renamed"), &id)?;
        folder.verify_scope()?;
        folder.verify_journal(&journal)?;
        observe(&folder, &journal, &prepared, &id)
    })().map_err(|error| operation_error(&folder, &journal, &prepared, &id, error))?;
    if execution.state != State::Renamed {
        return Err(operation_error(
            &folder,
            &journal,
            &prepared,
            &id,
            invalid("rename changed during completion"),
        ));
    }
    Ok(result(&folder, &prepared, &id, execution))
}

pub(super) fn receipt(path: &Path, id: &str, undo: Option<&str>) -> io::Result<Value> {
    if !valid_id(id) {
        return Err(invalid("use the lowercase 64-character rename receipt"));
    }
    let folder = Folder::open(path)?;
    let journal = folder.journal(false)?;
    let serialized = read_record(&journal, &format!("{id}.intent.json"))?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "rename intent not found"))?;
    let plan: Plan = serde_json::from_slice(&serialized).map_err(io::Error::other)?;
    verify_plan(&folder, &plan, id)?;
    let observed = observe(&folder, &journal, &plan, id)?;
    let Some(approval) = undo else {
        return Ok(result(&folder, &plan, id, observed));
    };
    if observed.undo_approval.as_deref() != Some(approval) {
        return Err(invalid(format!(
            "cannot undo with this review ({}); no file moved. Check the receipt for the current state.",
            observed.state.name(),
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
        let current = payload(&folder.dir, &plan.proposed)?;
        if fingerprint(&("pira-organizer-undo-v1", id, &current))? != approval {
            return Err(invalid("the reviewed file changed before undo"));
        }
        sync_payload(&folder.dir, &plan.proposed, &current)?;
        folder.verify_journal(&journal)?;
        move_no_clobber(&folder, &plan.proposed, &plan.original)?;
        if observe(&folder, &journal, &plan, id)?.state != State::RestoredRecovered {
            return Err(invalid("restored name does not match the reviewed file; no automatic rollback was attempted"));
        }
        folder.dir.sync_all()?;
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
            move_no_clobber(&folder, SOURCE, TARGET).unwrap();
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
            move_no_clobber(&folder, TARGET, SOURCE).unwrap();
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
