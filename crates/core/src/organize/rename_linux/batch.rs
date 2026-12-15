//! Small numbered batches are ordered independent moves, not transactions.
use super::*;
use std::collections::BTreeSet;

const MAX_FILES: usize = 4;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    schema: u8,
    folder: (u64, u64),
    plans: Vec<Plan>,
}

fn prepare(folder: &Folder, selected: &[String], options: &Options<'_>) -> io::Result<Batch> {
    if !(2..=MAX_FILES).contains(&selected.len()) {
        return Err(invalid(
            "select 2 to 4 explicit same-folder files for batch rename",
        ));
    }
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
    })
}

fn child(plan: &Plan, batch: &str) -> io::Result<(Plan, String)> {
    let mut child = plan.clone();
    child.batch = Some(batch.to_owned());
    let id = fingerprint(&child)?;
    Ok((child, id))
}

fn verify(folder: &Folder, batch: &Batch, id: &str) -> io::Result<()> {
    if batch.schema != 1
        || batch.folder != folder.id
        || fingerprint(batch)? != id
        || !(2..=MAX_FILES).contains(&batch.plans.len())
    {
        return Err(invalid("batch receipt does not match this directory"));
    }
    let mut names = BTreeSet::new();
    for plan in &batch.plans {
        if plan.batch.is_some()
            || !names.insert(crate::organize::key(&plan.original))
            || !names.insert(crate::organize::key(&plan.proposed))
        {
            return Err(invalid("batch contains overlapping names"));
        }
        verify_plan(folder, plan, &fingerprint(plan)?, Operation::Rename)?;
    }
    Ok(())
}

fn receipt_name(id: &str) -> String {
    format!("{id}.batch.json")
}

fn report(folder: &Folder, id: &str, rows: Vec<Value>, state: &str) -> Value {
    json!({
        "state": state,
        "batch_receipt": id,
        "folder": folder.path,
        "atomic": false,
        "keeps": "final extension",
        "overwrite": false,
        "permanent_deletion": false,
        "saved_catalogs": "Refresh saved catalogs explicitly; no index was updated.",
        "rows": rows
    })
}

fn row_with_state(plan: &Plan, receipt: &str, state: &str) -> Value {
    json!({
        "state": state,
        "receipt": receipt,
        "original": plan.original,
        "proposed": plan.proposed,
        "logical_bytes": plan.payload.stamp.size,
    })
}

fn inspect_row(folder: &Folder, journal: &File, plan: &Plan, id: &str) -> io::Result<Value> {
    let Some(saved) = read_record(journal, &format!("{id}.intent.json"))? else {
        return Ok(row_with_state(plan, id, "not_attempted"));
    };
    let recorded: Plan = serde_json::from_slice(&saved).map_err(io::Error::other)?;
    if &recorded != plan {
        return Err(invalid("record differs from batch intent"));
    }
    Ok(result(
        folder,
        plan,
        id,
        observe(folder, journal, plan, id)?,
    ))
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
        apply_prepared(folder, journal, &plan, &receipt, || {
            revalidate_names(folder, &plan)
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
    let folder = Folder::open(path)?;
    let batch = prepare(&folder, selected, options).map_err(|error| match approval {
        Some(id) if valid_id(id) => io::Error::other(format!(
            "could not revalidate batch ({error}); no new move attempted; inspect batch receipt {id} if already attempted"
        )),
        _ => error,
    })?;
    let id = fingerprint(&batch)?;
    verify(&folder, &batch, &id)?;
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
        let mut value = report(&folder, &id, rows, "review_only");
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
    save_record(&journal, &receipt_name(&id), &bytes).map_err(|error| {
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
    let complete = execution.is_ok() && rows.iter().all(|row| row["state"] == "renamed");
    let mut value = report(
        &folder,
        &id,
        rows,
        if complete { "completed" } else { "stopped" },
    );
    if let Err(error) = execution {
        value["stop_reason"] = json!(error.to_string());
    }
    Ok((value, complete))
}

pub(in crate::organize) fn batch_receipt(path: &Path, id: &str) -> io::Result<Value> {
    if !valid_id(id) {
        return Err(invalid("use the lowercase 64-character batch receipt"));
    }
    let folder = Folder::open(path)?;
    let journal = folder.journal(false)?;
    let bytes = read_record(&journal, &receipt_name(id))?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "batch intent not found"))?;
    let batch = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    verify(&folder, &batch, id)?;
    let rows = inspect(&folder, &journal, &batch, id)?;
    Ok(report(&folder, id, rows, "observed"))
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
            &receipt_name(&id),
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
}
