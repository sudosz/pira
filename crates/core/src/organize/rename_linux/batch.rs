//! Small rename and manual-hold batches are independent moves, not transactions.
use super::*;
use std::collections::BTreeSet;

const MAX_FILES: usize = 4;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    schema: u8,
    folder: (u64, u64),
    plans: Vec<Plan>,
    // Preserve existing rename JSON and IDs. A hold also binds the exact
    // approved folder path, independently of its filesystem identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hold_folder: Option<PathBuf>,
}

fn selection_size(selected: &[String]) -> io::Result<()> {
    if !(2..=MAX_FILES).contains(&selected.len()) {
        return Err(invalid(
            "select 2 to 4 explicit files in the same private folder",
        ));
    }
    Ok(())
}

fn prepare(folder: &Folder, selected: &[String], options: &Options<'_>) -> io::Result<Batch> {
    selection_size(selected)?;
    let review = preview_at(&fd_path(&folder.dir), &folder.path, selected, options)?;
    let mut plans = Vec::with_capacity(selected.len());
    for row in review.rows {
        if row.status != Status::Proposed {
            return Err(invalid(
                "every batch target must be unused; overlaps and no-op rows are not supported",
            ));
        }
        let payload = payload(&folder.dir, &row.source)?;
        plans.push(Plan {
            schema: 1,
            folder: folder.id,
            original: row.source,
            proposed: row.proposed_name,
            payload,
            operation: Operation::Rename,
            batch: None,
        });
    }
    Ok(Batch {
        schema: 1,
        folder: folder.id,
        plans,
        hold_folder: None,
    })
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

fn prepare_hold(folder: &Folder, selected: &[String]) -> io::Result<Batch> {
    selection_size(selected)?;
    if !hold_folder_allowed(folder) {
        return Err(invalid(
            "browser and profile locations are excluded from batch holds",
        ));
    }
    let mut plans = Vec::with_capacity(selected.len());
    let mut distinct = BTreeSet::new();
    for name in selected {
        if !hold_name_allowed(name) {
            return Err(invalid(
                "known browser profile files are excluded from batch holds",
            ));
        }
        if !distinct.insert(crate::organize::key(name)) {
            return Err(invalid("select each filename only once"));
        }
        plans.push(manual_plan(folder, name)?);
    }
    Ok(Batch {
        schema: 1,
        folder: folder.id,
        plans,
        hold_folder: Some(folder.path.clone()),
    })
}

fn child(plan: &Plan, batch: &str) -> io::Result<(Plan, String)> {
    let mut child = plan.clone();
    child.batch = Some(batch.to_owned());
    let id = fingerprint(&child)?;
    Ok((child, id))
}

fn verify(folder: &Folder, batch: &Batch, id: &str, op: Operation) -> io::Result<()> {
    if batch.schema != 1
        || batch.folder != folder.id
        || fingerprint(batch)? != id
        || !(2..=MAX_FILES).contains(&batch.plans.len())
    {
        return Err(invalid("batch receipt does not match this directory"));
    }
    match (op, &batch.hold_folder) {
        (Operation::Rename, None) => {}
        (Operation::Quarantine, Some(path))
            if path == &folder.path && hold_folder_allowed(folder) => {}
        _ => {
            return Err(invalid(
                "batch receipt does not match the reviewed folder and operation",
            ));
        }
    }
    let mut names = BTreeSet::new();
    for plan in &batch.plans {
        if plan.batch.is_some()
            || (op == Operation::Quarantine && !hold_name_allowed(&plan.original))
            || !names.insert(crate::organize::key(&plan.original))
            || !names.insert(crate::organize::key(&plan.proposed))
        {
            return Err(invalid("batch contains overlapping names"));
        }
        verify_plan(folder, plan, &fingerprint(plan)?, op)?;
    }
    Ok(())
}

fn receipt_name(id: &str, op: Operation) -> String {
    match op {
        Operation::Rename => format!("{id}.batch.json"),
        Operation::Quarantine => format!("{id}.hold-batch.json"),
    }
}

fn report(folder: &Folder, id: &str, op: Operation, rows: Vec<Value>, state: &str) -> Value {
    let mut value = json!({
        "state": state,
        "batch_receipt": id,
        "folder": folder.path,
        "atomic": false,
        "overwrite": false,
        "permanent_deletion": false,
        "saved_catalogs": "Refresh saved catalogs explicitly; no index was updated.",
        "rows": rows
    });
    if op == Operation::Rename {
        value["keeps"] = json!("final extension");
    } else {
        value["operation"] = json!("manual_batch_hold");
        value["reclaimed_bytes"] = json!(0);
        value["cache_safe"] = json!(false);
    }
    value
}

fn row_with_state(plan: &Plan, receipt: &str, state: &str) -> Value {
    with_quarantine_fields(
        json!({
            "state": state,
            "receipt": receipt,
            "original": plan.original,
            "proposed": plan.proposed,
            "logical_bytes": plan.payload.stamp.size,
        }),
        plan,
    )
}

fn inspect_row(folder: &Folder, journal: &File, plan: &Plan, id: &str) -> io::Result<Value> {
    let Some(saved) = read_record(journal, &format!("{id}.intent.json"))? else {
        if plan.operation == Operation::Quarantine
            && !matches!(
                relative(journal, &plan.proposed, OFlags::PATH),
                Err(error) if error.kind() == io::ErrorKind::NotFound
            )
        {
            // A missing intent alone is not evidence that a present staged
            // name belongs to this child or that it was never moved.
            return Ok(row_with_state(plan, id, "unknown"));
        }
        return Ok(row_with_state(plan, id, "not_attempted"));
    };
    let recorded: Plan = serde_json::from_slice(&saved).map_err(io::Error::other)?;
    if &recorded != plan {
        return Err(invalid("record differs from batch intent"));
    }
    let mut value = result(folder, plan, id, observe(folder, journal, plan, id)?);
    if plan.operation == Operation::Quarantine {
        // Inspect/restore each child through its existing one-file entry point.
        value["undo_approval"] = Value::Null;
    }
    Ok(value)
}

fn inspect(folder: &Folder, journal: &File, batch: &Batch, id: &str) -> io::Result<Vec<Value>> {
    folder.verify_scope()?;
    folder.verify_journal(journal)?;
    batch
        .plans
        .iter()
        .map(|p| {
            let (plan, child_id) = child(p, id)?;
            Ok(inspect_row(folder, journal, &plan, &child_id)
                .unwrap_or_else(|_| row_with_state(&plan, &child_id, "unknown")))
        })
        .collect()
}

fn revalidate_names(folder: &Folder, plan: &Plan) -> io::Result<()> {
    if equivalent_names(folder, &plan.original)?.as_slice() != [plan.original.as_str()]
        || !equivalent_names(folder, &plan.proposed)?.is_empty()
    {
        return Err(invalid(
            "batch source became ambiguous or destination became occupied",
        ));
    }
    Ok(())
}

fn execute(
    folder: &Folder,
    journal: &File,
    batch: &Batch,
    id: &str,
    before_child: impl Fn(usize) -> io::Result<()>,
) -> io::Result<()> {
    for (index, bare) in batch.plans.iter().enumerate() {
        before_child(index)?;
        let (plan, receipt) = child(bare, id)?;
        apply_prepared(folder, journal, &plan, &receipt, || match plan.operation {
            Operation::Rename => revalidate_names(folder, &plan),
            Operation::Quarantine => {
                if !hold_folder_allowed(folder) || manual_plan(folder, &plan.original)? != *bare {
                    return Err(invalid(
                        "the reviewed hold no longer matches the selected file",
                    ));
                }
                Ok(())
            }
        })?;
    }
    Ok(())
}

pub(in crate::organize) fn rename_batch(
    path: &Path,
    selected: &[String],
    options: &Options<'_>,
    approval: Option<&str>,
) -> io::Result<(Value, bool)> {
    apply_batch(path, Operation::Rename, approval, |folder| {
        prepare(folder, selected, options)
    })
}

pub(in crate::organize) fn quarantine_batch(
    path: &Path,
    selected: &[String],
    approval: Option<&str>,
) -> io::Result<(Value, bool)> {
    apply_batch(path, Operation::Quarantine, approval, |folder| {
        prepare_hold(folder, selected)
    })
}

fn apply_batch(
    path: &Path,
    op: Operation,
    approval: Option<&str>,
    prepare: impl FnOnce(&Folder) -> io::Result<Batch>,
) -> io::Result<(Value, bool)> {
    let folder = Folder::open(path)?;
    let batch = prepare(&folder).map_err(|error| match approval {
        Some(id) if valid_id(id) => io::Error::other(format!(
            "could not revalidate batch ({error}); no new move attempted; inspect batch receipt {id} if already attempted"
        )),
        _ => error,
    })?;
    let id = fingerprint(&batch)?;
    verify(&folder, &batch, &id, op)?;
    let bytes = serde_json::to_vec(&batch).map_err(io::Error::other)?;
    if bytes.len() as u64 > MAX_JOURNAL {
        return Err(invalid("batch receipt exceeds the journal size bound"));
    }
    let Some(approval) = approval else {
        let rows = batch
            .plans
            .iter()
            .map(|plan| {
                let (_, id) = child(plan, &id)?;
                Ok(row_with_state(plan, &id, "review_only"))
            })
            .collect::<io::Result<_>>()?;
        let mut value = report(&folder, &id, op, rows, "review_only");
        value["approval"] = json!(id);
        return Ok((value, true));
    };
    if approval != id {
        return Err(invalid(
            "the exact batch review is stale or does not match; no file moved",
        ));
    }

    folder.verify_scope()?;
    let journal = folder.journal(true)?;
    folder.verify_journal(&journal)?;
    // Never resume an old batch or replay a previously approved request. A
    // successful no-clobber durable manifest always precedes child intent.
    save_record(&journal, &receipt_name(&id, op), &bytes).map_err(|error| {
        io::Error::other(format!(
            "could not create new batch receipt {id} ({error}); no new move attempted; inspect before retrying"
        ))
    })?;

    let execution = execute(&folder, &journal, &batch, &id, |_| Ok(()));
    let rows = inspect(&folder, &journal, &batch, &id).map_err(|error| {
        io::Error::other(format!(
            "batch receipt {id}: outcome unknown ({error}); inspect after reopening"
        ))
    })?;
    let complete = execution.is_ok()
        && rows
            .iter()
            .all(|row| row["state"] == State::Renamed.name(op));
    let mut value = report(
        &folder,
        &id,
        op,
        rows,
        if complete { "completed" } else { "stopped" },
    );
    if let Err(error) = execution {
        value["stop_reason"] = json!(error.to_string());
    }
    Ok((value, complete))
}

pub(in crate::organize) fn batch_receipt(path: &Path, id: &str) -> io::Result<Value> {
    open_receipt(path, id, Operation::Rename)
}

pub(in crate::organize) fn quarantine_batch_receipt(path: &Path, id: &str) -> io::Result<Value> {
    open_receipt(path, id, Operation::Quarantine)
}

fn read_batch(folder: &Folder, journal: &File, id: &str, op: Operation) -> io::Result<Batch> {
    let bytes = read_record(journal, &receipt_name(id, op))?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "batch intent not found"))?;
    let batch = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    verify(folder, &batch, id, op)?;
    Ok(batch)
}

pub(super) fn verify_hold_child(
    folder: &Folder,
    journal: &File,
    plan: &Plan,
    batch_id: &str,
    id: &str,
) -> io::Result<()> {
    folder.verify_scope()?;
    folder.verify_journal(journal)?;
    let batch = read_batch(folder, journal, batch_id, Operation::Quarantine)?;
    for item in &batch.plans {
        let (expected, child_id) = child(item, batch_id)?;
        if child_id == id && expected == *plan {
            return Ok(());
        }
    }
    Err(invalid("hold receipt is not part of the reviewed batch"))
}

fn open_receipt(path: &Path, id: &str, op: Operation) -> io::Result<Value> {
    if !valid_id(id) {
        return Err(invalid("use the lowercase 64-character batch receipt"));
    }
    let folder = Folder::open(path)?;
    let journal = folder.journal(false)?;
    let batch = read_batch(&folder, &journal, id, op)?;
    let rows = inspect(&folder, &journal, &batch, id)?;
    Ok(report(&folder, id, op, rows, "observed"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organize::Order;
    use std::os::unix::fs::PermissionsExt;

    fn fixture() -> tempfile::TempDir {
        let area = tempfile::Builder::new()
            .prefix("pira-batch-fixture-")
            .tempdir_in(std::env::current_dir().unwrap())
            .unwrap();
        fs::set_permissions(area.path(), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(area.path().join("الف.txt"), b"old one").unwrap();
        fs::write(area.path().join("B.txt"), b"old two").unwrap();
        fs::write(area.path().join("C.txt"), b"old three").unwrap();
        area
    }

    fn options() -> Options<'static> {
        Options {
            prefix: "مرتب",
            start: 1,
            digits: 2,
            order: Order::Selection,
        }
    }

    fn selection() -> Vec<String> {
        ["الف.txt", "B.txt", "C.txt"].map(str::to_owned).to_vec()
    }

    fn record_batch(folder: &Folder) -> (Batch, String, File) {
        let batch = prepare(folder, &selection(), &options()).unwrap();
        let id = fingerprint(&batch).unwrap();
        let journal = folder.journal(true).unwrap();
        save_record(
            &journal,
            &receipt_name(&id, Operation::Rename),
            &serde_json::to_vec(&batch).unwrap(),
        )
        .unwrap();
        (batch, id, journal)
    }

    #[test]
    fn stale_content_and_folded_destination_collision_do_not_write_intent() {
        let area = fixture();
        let path = area.path();
        let selected = selection();
        let (review, _) = rename_batch(path, &selected, &options(), None).unwrap();
        let approval = review["approval"].as_str().unwrap();
        fs::write(path.join("C.txt"), b"new three").unwrap();
        assert!(rename_batch(path, &selected, &options(), Some(approval)).is_err());
        assert!(!path.join(JOURNAL).exists());

        let (review, _) = rename_batch(path, &selected, &options(), None).unwrap();
        let approval = review["approval"].as_str().unwrap();
        // Full-width ３ normalizes to 3.
        fs::write(path.join("مرتب-0３.txt"), b"occupant").unwrap();
        assert!(rename_batch(path, &selected, &options(), Some(approval)).is_err());
        assert!(!path.join(JOURNAL).exists());
        assert_eq!(fs::read(path.join("مرتب-0３.txt")).unwrap(), b"occupant");
        assert_eq!(fs::read(path.join("الف.txt")).unwrap(), b"old one");
    }

    #[test]
    fn partial_batch_stops_on_late_collision_and_reopens_with_exact_undo() {
        let area = fixture();
        let path = area.path();
        let folder = Folder::open(path).unwrap();
        let (batch, id, journal) = record_batch(&folder);
        assert!(
            execute(&folder, &journal, &batch, &id, |index| {
                if index == 1 {
                    fs::write(path.join("مرتب-02.txt"), b"late occupant")?;
                }
                Ok(())
            })
            .is_err()
        );
        drop(journal);
        drop(folder);
        let reopened = batch_receipt(path, &id).unwrap();
        let rows = reopened["rows"].as_array().unwrap();
        assert_eq!(rows[0]["state"], "renamed");
        assert_eq!(rows[1]["state"], "conflict");
        assert_eq!(rows[2]["state"], "not_attempted");
        assert_eq!(fs::read(path.join("مرتب-01.txt")).unwrap(), b"old one");
        assert_eq!(
            fs::read(path.join("مرتب-02.txt")).unwrap(),
            b"late occupant"
        );
        assert_eq!(fs::read(path.join("B.txt")).unwrap(), b"old two");
        assert_eq!(fs::read(path.join("C.txt")).unwrap(), b"old three");
        let child_id = rows[0]["receipt"].as_str().unwrap();
        let token = rows[0]["undo_approval"].as_str().unwrap();
        let undone = receipt(path, child_id, Some(token)).unwrap();
        assert_eq!(undone["state"], "restored");
        assert_eq!(undone["batch_receipt"], id);
        assert_eq!(fs::read(path.join("الف.txt")).unwrap(), b"old one");
    }

    #[test]
    fn restart_after_move_without_forward_marker_does_not_resume_batch() {
        let area = fixture();
        let path = area.path();
        let folder = Folder::open(path).unwrap();
        let (batch, id, journal) = record_batch(&folder);
        let no_children = inspect(&folder, &journal, &batch, &id).unwrap();
        assert!(
            no_children
                .iter()
                .all(|row| row["state"] == "not_attempted")
        );
        drop(journal);
        drop(folder);
        // Same plan and approval still match current payloads, but durable
        // manifest forbids replay, even if the initial process moved nothing.
        assert!(rename_batch(path, &selection(), &options(), Some(&id)).is_err());
        assert!(!path.join("مرتب-01.txt").exists());

        let folder = Folder::open(path).unwrap();
        let journal = folder.journal(false).unwrap();
        let (plan, child_id) = child(&batch.plans[0], &id).unwrap();
        save_record(
            &journal,
            &format!("{child_id}.intent.json"),
            &serde_json::to_vec(&plan).unwrap(),
        )
        .unwrap();
        move_no_clobber(&folder.dir, &plan.original, &folder.dir, &plan.proposed).unwrap();
        drop(journal);
        drop(folder);

        let reopened = batch_receipt(path, &id).unwrap();
        assert_eq!(reopened["rows"][0]["state"], "renamed_recovered");
        assert_eq!(reopened["rows"][1]["state"], "not_attempted");
        assert_eq!(reopened["rows"][2]["state"], "not_attempted");
        assert!(!path.join("مرتب-02.txt").exists());
        let token = reopened["rows"][0]["undo_approval"].as_str().unwrap();
        assert_eq!(
            receipt(path, &child_id, Some(token)).unwrap()["state"],
            "restored"
        );
        assert_eq!(fs::read(path.join("الف.txt")).unwrap(), b"old one");
    }

    fn record_hold(folder: &Folder) -> (Batch, String, File) {
        let batch = prepare_hold(folder, &selection()).unwrap();
        let id = fingerprint(&batch).unwrap();
        let journal = folder.journal(true).unwrap();
        save_record(
            &journal,
            &receipt_name(&id, Operation::Quarantine),
            &serde_json::to_vec(&batch).unwrap(),
        )
        .unwrap();
        (batch, id, journal)
    }

    #[test]
    fn hold_recovers_after_first_move_without_completion_marker_and_never_resumes() {
        let area = fixture();
        let path = area.path();
        let selected = selection();
        let (review, true) = quarantine_batch(path, &selected, None).unwrap() else {
            panic!("hold review did not pass");
        };
        assert_eq!(review["state"], "review_only");
        assert!(!path.join(JOURNAL).exists());
        let folder = Folder::open(path).unwrap();
        let (batch, id, journal) = record_hold(&folder);
        let (first, child_id) = child(&batch.plans[0], &id).unwrap();
        assert_eq!(review["approval"], id);
        assert_eq!(review["rows"][0]["receipt"], child_id);
        assert!(
            inspect(&folder, &journal, &batch, &id)
                .unwrap()
                .iter()
                .all(|row| row["state"] == "not_attempted")
        );
        drop(journal);
        drop(folder);

        // An interrupted attempt is not a request to start the same batch again.
        assert!(quarantine_batch(path, &selected, Some(&id)).is_err());

        // Model process exit after the existing executor's exact durable
        // intent/rename steps, before its per-file confirmation marker.
        let folder = Folder::open(path).unwrap();
        let journal = folder.journal(false).unwrap();
        save_record(
            &journal,
            &format!("{child_id}.intent.json"),
            &serde_json::to_vec(&first).unwrap(),
        )
        .unwrap();
        move_no_clobber(&folder.dir, &first.original, &journal, &first.proposed).unwrap();
        sync_move_parents(&folder, &journal, &first, false).unwrap();
        drop(journal);
        drop(folder);

        let reopened = quarantine_batch_receipt(path, &id).unwrap();
        assert_eq!(reopened["rows"][0]["state"], "quarantined_recovered");
        assert_eq!(reopened["rows"][1]["state"], "not_attempted");
        assert_eq!(reopened["rows"][2]["state"], "not_attempted");
        assert_eq!(reopened["reclaimed_bytes"], 0);
        assert!(reopened["rows"][0]["undo_approval"].is_null());
        assert!(
            !path
                .join(JOURNAL)
                .join(format!("{child_id}.renamed"))
                .exists()
        );
        assert_eq!(
            fs::read(path.join(&first.original)).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(
            fs::read(path.join(JOURNAL).join(&first.proposed)).unwrap(),
            b"old one"
        );
        assert_eq!(fs::read(path.join("B.txt")).unwrap(), b"old two");
        assert_eq!(fs::read(path.join("C.txt")).unwrap(), b"old three");

        let child_review = quarantine_receipt(path, &child_id, None).unwrap();
        let approval = child_review["undo_approval"].as_str().unwrap();
        fs::write(path.join(&first.original), b"new original occupant").unwrap();
        assert!(quarantine_receipt(path, &child_id, Some(approval)).is_err());
        assert_eq!(
            fs::read(path.join(&first.original)).unwrap(),
            b"new original occupant"
        );
        assert_eq!(
            fs::read(path.join(JOURNAL).join(&first.proposed)).unwrap(),
            b"old one"
        );
        fs::rename(path.join(&first.original), path.join("occupant-preserved")).unwrap();
        let child_review = quarantine_receipt(path, &child_id, None).unwrap();
        let approval = child_review["undo_approval"].as_str().unwrap();
        assert_eq!(
            quarantine_receipt(path, &child_id, Some(approval)).unwrap()["state"],
            "restored"
        );
        assert_eq!(fs::read(path.join(first.original)).unwrap(), b"old one");
        assert_eq!(
            quarantine_batch_receipt(path, &id).unwrap()["rows"][0]["state"],
            "restored"
        );
        assert_eq!(
            fs::read(path.join("occupant-preserved")).unwrap(),
            b"new original occupant"
        );
    }

    #[test]
    fn hold_stops_at_a_changed_second_file_and_leaves_third_unattempted() {
        let area = fixture();
        let path = area.path();
        let folder = Folder::open(path).unwrap();
        let (batch, id, journal) = record_hold(&folder);
        assert!(
            execute(&folder, &journal, &batch, &id, |index| {
                if index == 1 {
                    fs::write(path.join("B.txt"), b"new second contents")?;
                }
                Ok(())
            })
            .is_err()
        );
        drop(journal);
        drop(folder);

        let reopened = quarantine_batch_receipt(path, &id).unwrap();
        assert_eq!(reopened["rows"][0]["state"], "quarantined");
        assert_eq!(reopened["rows"][1]["state"], "conflict");
        assert_eq!(reopened["rows"][2]["state"], "not_attempted");
        assert_eq!(
            fs::read(path.join("B.txt")).unwrap(),
            b"new second contents"
        );
        assert_eq!(fs::read(path.join("C.txt")).unwrap(), b"old three");
        assert_eq!(
            fs::read(path.join(reopened["rows"][0]["held_path"].as_str().unwrap())).unwrap(),
            b"old one"
        );
        assert!(reopened["rows"][1]["undo_approval"].is_null());
        assert!(
            !path
                .join(reopened["rows"][2]["held_path"].as_str().unwrap())
                .exists()
        );

        // An observed stage without its intent cannot be confirmed.
        let third_stage = path.join(reopened["rows"][2]["held_path"].as_str().unwrap());
        fs::write(&third_stage, b"unrelated existing journal file").unwrap();
        assert_eq!(
            quarantine_batch_receipt(path, &id).unwrap()["rows"][2]["state"],
            "unknown"
        );
        assert_eq!(
            fs::read(&third_stage).unwrap(),
            b"unrelated existing journal file"
        );
    }

    #[test]
    fn hold_rejects_unsafe_selection_and_browser_directories_without_a_journal() {
        let area = fixture();
        let folder = area.path();
        let unauthorised = [
            vec!["B.txt"],
            vec!["B.txt", "B.txt"],
            vec!["B.txt", "./C.txt"],
            vec!["B.txt", "C.txt", "D.txt", "E.txt", "F.txt"],
        ];
        for invalid in unauthorised {
            let selected: Vec<_> = invalid.into_iter().map(str::to_owned).collect();
            assert!(quarantine_batch(folder, &selected, None).is_err());
        }
        fs::write(folder.join("cache.pyc"), b"bytecode placeholder").unwrap();
        let pyc = ["B.txt".to_owned(), "cache.pyc".to_owned()];
        assert!(quarantine_batch(folder, &pyc, None).is_err());
        fs::write(folder.join("Cookies.sqlite"), b"fixture browser file").unwrap();
        let browser_file = ["B.txt".to_owned(), "Cookies.sqlite".to_owned()];
        assert!(quarantine_batch(folder, &browser_file, None).is_err());
        fs::hard_link(folder.join("C.txt"), folder.join("C-hardlink.txt")).unwrap();
        let second = ["B.txt".to_owned(), "C.txt".to_owned()];
        assert!(quarantine_batch(folder, &second, None).is_err());
        assert!(!folder.join(JOURNAL).exists());
        assert_eq!(fs::read(folder.join("B.txt")).unwrap(), b"old two");

        for component in ["Firefox", "User Data", "Ｃｈｒｏｍｉｕｍ", ".zen", "target"] {
            let protected = folder.join(component).join("work");
            fs::create_dir_all(&protected).unwrap();
            fs::set_permissions(&protected, fs::Permissions::from_mode(0o700)).unwrap();
            fs::write(protected.join("A.txt"), b"one").unwrap();
            fs::write(protected.join("B.txt"), b"two").unwrap();
            let selected = ["A.txt".to_owned(), "B.txt".to_owned()];
            assert!(
                quarantine_batch(&protected, &selected, None).is_err(),
                "{component}"
            );
            assert!(!protected.join(JOURNAL).exists(), "{component}");
            assert_eq!(fs::read(protected.join("A.txt")).unwrap(), b"one");
            assert_eq!(fs::read(protected.join("B.txt")).unwrap(), b"two");
        }
    }
}
