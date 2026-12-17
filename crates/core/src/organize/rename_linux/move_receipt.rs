//! Explicit durable Linux move of one bounded file between private directories.
use super::{
    Folder, MAX_FILE, MAX_JOURNAL, Payload, Presence, check_marker, fingerprint, invalid, mark,
    move_no_clobber, payload, portable, presence, read_record, save_record, sync_payload, valid_id,
};
use crate::transfer::{MOVE_RECEIPT_DIR, is_move_receipt_component};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs::File, io, path::Path};

const SCOPE_DOMAIN: &str = "pira-private-move-scope-v1";
const INTENT_DOMAIN: &str = "pira-private-move-intent-v1";
const UNDO_DOMAIN: &str = "pira-private-move-undo-v1";

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    schema: u8,
    scope: String,
    name: String,
    payload: Payload,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    PendingMove,
    Moved,
    MoveUnconfirmed,
    UndoBlockedOriginalOccupied,
    UndoPending,
    Restored,
    RestoreUnconfirmed,
    Conflict,
}

struct Observation {
    state: State,
    undo: Option<String>,
}

struct Scope {
    from: Folder,
    to: Folder,
    key: String,
}

impl Scope {
    fn open(from: &Path, to: &Path) -> io::Result<Self> {
        let from = Folder::open(from)?;
        let to = Folder::open(to)?;
        if [&from, &to].into_iter().any(|folder| {
            folder.path.components().any(|part| {
                is_move_receipt_component(part.as_os_str()) || part.as_os_str() == super::JOURNAL
            })
        }) {
            return Err(invalid("move cannot use a private recovery directory"));
        }
        if from.id.0 != to.id.0 || from.id == to.id {
            return Err(invalid(
                "select different private folders on the same supported local filesystem",
            ));
        }
        // Both directory paths are caller-provided and checked against the
        // receipt. Never open a path supplied by an untrusted journal record.
        let key = fingerprint(&(SCOPE_DOMAIN, &from.path, from.id, &to.path, to.id))?;
        Ok(Self { from, to, key })
    }

    fn verify(&self, journal: &File) -> io::Result<()> {
        self.from.verify_scope()?;
        self.to.verify_scope()?;
        self.from.verify_journal_in(MOVE_RECEIPT_DIR, journal)
    }

    fn sync_parents(&self, restoring: bool) -> io::Result<()> {
        let (destination, source) = if restoring {
            (&self.from, &self.to)
        } else {
            (&self.to, &self.from)
        };
        destination.dir.sync_all()?;
        source.dir.sync_all()
    }

    fn observe(&self, journal: &File, plan: &Plan, id: &str) -> io::Result<Observation> {
        self.verify(journal)?;
        let moved = check_marker(journal, &format!("{id}.moved"), id)?;
        let restored = check_marker(journal, &format!("{id}.restored"), id)?;
        let undo = read_record(journal, &format!("{id}.undo"))?
            .map(|bytes| {
                let token = String::from_utf8(bytes).map_err(io::Error::other)?;
                valid_id(&token)
                    .then_some(token)
                    .ok_or_else(|| invalid("invalid move undo marker"))
            })
            .transpose()?;
        if (restored && undo.is_none()) || (undo.is_some() && !moved) {
            return Err(invalid("move receipt markers are out of order"));
        }
        let from = presence(&self.from.dir, &plan.name, &plan.payload)?;
        let to = presence(&self.to.dir, &plan.name, &plan.payload)?;
        let mut token = None;
        let state = match (from, to) {
            (Presence::Match(value), Presence::Missing) if !moved && value == plan.payload => {
                State::PendingMove
            }
            (Presence::Match(_), Presence::Missing) if undo.is_some() => {
                if restored {
                    State::Restored
                } else {
                    State::RestoreUnconfirmed
                }
            }
            (Presence::Missing, Presence::Match(_)) if !moved => State::MoveUnconfirmed,
            (Presence::Other, Presence::Match(_)) if moved && !restored => {
                State::UndoBlockedOriginalOccupied
            }
            (Presence::Missing, Presence::Match(value)) if moved && !restored => {
                let approval = fingerprint(&(UNDO_DOMAIN, id, value))?;
                match undo.as_deref() {
                    Some(prior) if prior != approval => State::Conflict,
                    prior => {
                        token = Some(approval);
                        if prior.is_some() {
                            State::UndoPending
                        } else {
                            State::Moved
                        }
                    }
                }
            }
            _ => State::Conflict,
        };
        Ok(Observation { state, undo: token })
    }

    fn report(&self, plan: &Plan, id: &str, seen: Observation) -> Value {
        let durable_move = matches!(seen.state, State::Moved | State::Restored);
        json!({
            "operation": "recorded_move",
            "state": seen.state,
            "receipt": id,
            "source": self.from.path.join(&plan.name),
            "destination": self.to.path.join(&plan.name),
            "undo_approval": seen.undo,
            "same_file_identity_confirmed": durable_move,
            "both_directories_synced": durable_move,
            "overwrites": false,
        })
    }

    fn after_intent_error(
        &self,
        journal: &File,
        plan: &Plan,
        id: &str,
        error: io::Error,
    ) -> io::Error {
        let observed = self
            .observe(journal, plan, id)
            .ok()
            .map(|seen| format!("{:?}", seen.state))
            .unwrap_or_else(|| "unknown".into());
        io::Error::other(format!(
            "{error}; move receipt {id}; observed {observed}. Inspect the receipt before retrying. No automatic rollback was attempted."
        ))
    }
}

fn intent_id(plan: &Plan) -> io::Result<String> {
    fingerprint(&(INTENT_DOMAIN, plan))
}

pub(crate) fn review_or_move(
    source: &Path,
    destination: &Path,
    approve: Option<&str>,
) -> io::Result<Value> {
    let raw = source
        .to_str()
        .filter(|path| source.is_absolute() && !path.chars().any(char::is_control))
        .ok_or_else(|| invalid("select one absolute UTF-8 source path"))?;
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| portable(name) && raw.ends_with(name))
        .ok_or_else(|| {
            invalid("select one supported regular filename without a trailing separator")
        })?;
    let parent = source
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| invalid("select a path with a private source folder"))?;
    let scope = Scope::open(parent, destination)?;
    let plan = Plan {
        schema: 1,
        scope: scope.key.clone(),
        name: name.into(),
        payload: payload(&scope.from.dir, name)?,
    };
    if !matches!(
        presence(&scope.to.dir, name, &plan.payload)?,
        Presence::Missing
    ) {
        return Err(invalid("destination is occupied or unsafe; no file moved"));
    }
    let id = intent_id(&plan)?;
    let Some(approved) = approve else {
        return Ok(json!({
            "operation":"recorded_move", "state":"review", "approval":id, "receipt":id,
            "source":scope.from.path.join(name), "destination":scope.to.path.join(name),
            "bytes":plan.payload.stamp.size, "max_bytes":MAX_FILE, "overwrites":false
        }));
    };
    if approved != id {
        return Err(invalid(
            "move approval is stale or for another operation; no file moved",
        ));
    }
    let journal = scope.from.journal_in(MOVE_RECEIPT_DIR, true)?;
    scope.verify(&journal)?;
    let bytes = serde_json::to_vec(&plan).map_err(io::Error::other)?;
    if bytes.len() as u64 > MAX_JOURNAL {
        return Err(invalid("move receipt exceeds its size limit"));
    }
    let record = format!("{id}.intent.json");
    match read_record(&journal, &record)? {
        Some(existing) if existing == bytes => journal.sync_all()?,
        Some(_) => return Err(invalid("move receipt conflicts with the reviewed intent")),
        None => save_record(&journal, &record, &bytes)?,
    }
    let result = (|| {
        if scope.observe(&journal, &plan, &id)?.state != State::PendingMove {
            return Err(invalid("the saved move intent is no longer pending"));
        }
        sync_payload(&scope.from.dir, name, &plan.payload)?;
        scope.verify(&journal)?;
        move_no_clobber(&scope.from.dir, name, &scope.to.dir, name)?;
        if scope.observe(&journal, &plan, &id)?.state != State::MoveUnconfirmed {
            return Err(invalid(
                "moved file does not match reviewed content and identity",
            ));
        }
        scope.sync_parents(false)?;
        mark(&journal, &format!("{id}.moved"), &id)?;
        let observed = scope.observe(&journal, &plan, &id)?;
        if observed.state != State::Moved {
            return Err(invalid("move evidence changed before completion"));
        }
        Ok(scope.report(&plan, &id, observed))
    })();
    result.map_err(|error| scope.after_intent_error(&journal, &plan, &id, error))
}

pub(crate) fn inspect(from: &Path, to: &Path, id: &str, undo: Option<&str>) -> io::Result<Value> {
    if !valid_id(id) {
        return Err(invalid("use the lowercase 64-character move receipt"));
    }
    let scope = Scope::open(from, to)?;
    let journal = scope.from.journal_in(MOVE_RECEIPT_DIR, false)?;
    let bytes = read_record(&journal, &format!("{id}.intent.json"))?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "recorded move intent not found"))?;
    let plan: Plan = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    if plan.schema != 1
        || plan.scope != scope.key
        || !portable(&plan.name)
        || intent_id(&plan)? != id
    {
        return Err(invalid(
            "move receipt does not match the supplied directories",
        ));
    }
    let seen = scope.observe(&journal, &plan, id)?;
    let Some(approved) = undo else {
        return Ok(scope.report(&plan, id, seen));
    };
    if seen.undo.as_deref() != Some(approved) {
        return Err(invalid("move undo is stale or blocked; no file moved"));
    }
    let result = (|| {
        scope.verify(&journal)?;
        mark(&journal, &format!("{id}.undo"), approved)?;
        let observed = scope.observe(&journal, &plan, id)?;
        if observed.state != State::UndoPending || observed.undo.as_deref() != Some(approved) {
            return Err(invalid("move undo changed after preparing its intent"));
        }
        let current = payload(&scope.to.dir, &plan.name)?;
        if fingerprint(&(UNDO_DOMAIN, id, &current))? != approved {
            return Err(invalid("moved file changed before undo"));
        }
        sync_payload(&scope.to.dir, &plan.name, &current)?;
        scope.verify(&journal)?;
        move_no_clobber(&scope.to.dir, &plan.name, &scope.from.dir, &plan.name)?;
        if scope.observe(&journal, &plan, id)?.state != State::RestoreUnconfirmed {
            return Err(invalid(
                "restored file does not match reviewed content and identity",
            ));
        }
        scope.sync_parents(true)?;
        mark(&journal, &format!("{id}.restored"), id)?;
        let restored = scope.observe(&journal, &plan, id)?;
        if restored.state != State::Restored {
            return Err(invalid("restored file changed before completion"));
        }
        Ok(scope.report(&plan, id, restored))
    })();
    result.map_err(|error| scope.after_intent_error(&journal, &plan, id, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::{self, FileTimes, OpenOptions},
        os::unix::fs::DirBuilderExt,
        path::PathBuf,
    };

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let fixture = tempfile::Builder::new()
            .prefix("pira-receipt-fixture-")
            .tempdir_in(std::env::current_dir().unwrap())
            .unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let from = root.join("old");
        let to = root.join("new");
        for folder in [&from, &to] {
            fs::DirBuilder::new().mode(0o700).create(folder).unwrap();
        }
        let source = from.join("گزارش.txt");
        fs::write(&source, b"exact reviewed bytes").unwrap();
        (fixture, from, to, source)
    }

    fn move_synthetic(source: &Path, to: &Path) -> String {
        let reviewed = review_or_move(source, to, None).unwrap();
        let approval = reviewed["approval"].as_str().unwrap();
        let ret = review_or_move(source, to, Some(approval)).unwrap();
        assert_eq!(ret["state"], "moved");
        ret["receipt"].as_str().unwrap().to_owned()
    }

    #[test]
    fn interruption_is_reported_without_guessing_or_automatically_undoing() {
        let (_fixture, from, to, source) = fixture();
        let id = move_synthetic(&source, &to);
        let forward = from.join(MOVE_RECEIPT_DIR).join(format!("{id}.moved"));
        let seen = inspect(&from, &to, &id, None).unwrap();
        let undo = seen["undo_approval"].as_str().unwrap();

        // A disposable fixture for "rename happened, marker not durable".
        fs::remove_file(&forward).unwrap();
        let seen = inspect(&from, &to, &id, None).unwrap();
        assert_eq!(seen["state"], "move_unconfirmed");
        assert!(seen["undo_approval"].is_null());
        assert!(inspect(&from, &to, &id, Some(undo)).is_err());
        assert!(!source.exists());

        // Simulate reappearance of the completed forward marker, perform
        // explicit undo, then simulate interruption before its final marker.
        fs::write(&forward, &id).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&forward, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            inspect(&from, &to, &id, Some(undo)).unwrap()["state"],
            "restored"
        );
        fs::remove_file(from.join(MOVE_RECEIPT_DIR).join(format!("{id}.restored"))).unwrap();
        let seen = inspect(&from, &to, &id, None).unwrap();
        assert_eq!(seen["state"], "restore_unconfirmed");
        assert!(seen["undo_approval"].is_null());
        assert_eq!(fs::read(source).unwrap(), b"exact reviewed bytes");
        assert_eq!(fs::read_dir(to).unwrap().count(), 0);
    }

    #[test]
    fn modified_bytes_cannot_be_undone_even_with_same_size_and_mtime() {
        let (_fixture, from, to, source) = fixture();
        let id = move_synthetic(&source, &to);
        let seen = inspect(&from, &to, &id, None).unwrap();
        let undo = seen["undo_approval"].as_str().unwrap();
        let moved = to.join(source.file_name().unwrap());
        let old_time = fs::metadata(&moved).unwrap().modified().unwrap();
        fs::write(&moved, b"other differing text").unwrap();
        OpenOptions::new()
            .write(true)
            .open(&moved)
            .unwrap()
            .set_times(FileTimes::new().set_modified(old_time))
            .unwrap();
        assert_eq!(
            fs::metadata(&moved).unwrap().len(),
            b"exact reviewed bytes".len() as u64
        );
        assert_eq!(fs::metadata(&moved).unwrap().modified().unwrap(), old_time);
        assert_eq!(inspect(&from, &to, &id, None).unwrap()["state"], "conflict");
        assert!(inspect(&from, &to, &id, Some(undo)).is_err());
        assert!(!source.exists());
        assert_eq!(fs::read(moved).unwrap(), b"other differing text");
    }

    #[test]
    fn symlinked_journal_is_refused_before_move() {
        let (_fixture, from, to, source) = fixture();
        let review = review_or_move(&source, &to, None).unwrap();
        let approval = review["approval"].as_str().unwrap();
        std::os::unix::fs::symlink(&to, from.join(MOVE_RECEIPT_DIR)).unwrap();
        assert!(review_or_move(&source, &to, Some(approval)).is_err());
        assert_eq!(fs::read(source).unwrap(), b"exact reviewed bytes");
        assert_eq!(fs::read_dir(to).unwrap().count(), 0);
    }
}
