//! Narrow Linux Organizer apply/undo. All file operations go through core's reviewed journal.
use crate::{
    search_input::SearchInput,
    workspace::{Page, Workspace},
};
use gpui::{AppContext, Context, Entity, PathPromptOptions};
use pira_core::organize::{self, Options, Order, Status};
use serde::Deserialize;
use serde_json::Value;
use std::{
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptState {
    PendingRename,
    Renamed,
    RenamedRecovered,
    UndoPending,
    #[serde(rename = "undo_blocked_original_occupied")]
    UndoBlocked,
    Restored,
    RestoredRecovered,
    Conflict,
}

impl ReceiptState {
    pub fn description(self) -> &'static str {
        match self {
            Self::PendingRename => "Intent saved; the original name is still in place.",
            Self::Renamed => "The journal and current names indicate a completed rename.",
            Self::RenamedRecovered => {
                "The renamed file was found, but the completion marker is missing."
            }
            Self::UndoPending => "Undo intent is recorded; the renamed file is still in place.",
            Self::UndoBlocked => "Undo is blocked because the original name is occupied.",
            Self::Restored => {
                "The journal and current names indicate the original name was restored."
            }
            Self::RestoredRecovered => {
                "The original file was found, but the undo completion marker is missing."
            }
            Self::Conflict => {
                "The names or file identity no longer match the receipt. Nothing was attempted by this inspection."
            }
        }
    }
    fn permits_undo(self) -> bool {
        matches!(
            self,
            Self::Renamed | Self::RenamedRecovered | Self::UndoPending
        )
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Receipt {
    pub state: ReceiptState,
    pub receipt: String,
    pub folder: PathBuf,
    pub original: String,
    pub proposed: String,
    undo_approval: Option<String>,
}

impl Receipt {
    pub fn can_undo(&self) -> bool {
        self.state.permits_undo() && self.undo_approval.as_deref().is_some_and(valid_id)
    }
}

#[derive(Deserialize)]
struct RenameProof {
    state: String,
    receipt: String,
    approval: String,
    folder: PathBuf,
    original: String,
    proposed: String,
}

#[derive(Clone)]
pub struct Names {
    pub folder: PathBuf,
    pub original: String,
    pub proposed: String,
    pub id: String,
}

pub enum Review {
    Rename {
        names: Names,
        prefix: String,
        start: u32,
    },
    Undo {
        names: Names,
        approval: String,
    },
}

impl Review {
    pub fn names(&self) -> &Names {
        match self {
            Self::Rename { names, .. } | Self::Undo { names, .. } => names,
        }
    }

    pub fn undo(&self) -> bool {
        matches!(self, Self::Undo { .. })
    }
}

pub struct Notice {
    pub names: Names,
    pub status: &'static str,
    pub confirmed: bool,
    pub undo: bool,
}

pub struct Flow {
    pub receipt_folder: Option<PathBuf>,
    pub receipt_input: Entity<SearchInput>,
    pub open: bool,
    pub inspected: Option<Receipt>,
    pub review: Option<Review>,
    pub notice: Option<Notice>,
    pub problem: Option<&'static str>,
    pub busy: Option<&'static str>,
    pub committing: bool,
    receipt_value: String,
    generation: u64,
}

impl Flow {
    pub fn new(dark: bool, cx: &mut Context<Workspace>) -> Self {
        let receipt_input = cx.new(|cx| {
            SearchInput::with_path_placeholder(dark, "Paste a 64-character receipt ID", cx)
        });
        cx.observe(&receipt_input, |this, field, cx| {
            let value = field.read(cx).query();
            let flow = &mut this.organizer.actions;
            if flow.receipt_value != value {
                value.clone_into(&mut flow.receipt_value);
                flow.clear_inspection();
                cx.notify();
            }
        })
        .detach();
        Self {
            receipt_folder: None,
            receipt_input,
            open: false,
            inspected: None,
            review: None,
            notice: None,
            problem: None,
            busy: None,
            committing: false,
            receipt_value: String::new(),
            generation: 0,
        }
    }
    pub fn clear_inspection(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.review = None;
        self.inspected = None;
        self.problem = None;
    }
    pub fn leave(&mut self) {
        self.clear_inspection();
        self.open = false;
    }
    pub fn editable(&self) -> bool {
        self.busy.is_none() && self.review.is_none()
    }
}

struct Invalidation {
    local: bool,
    compare: bool,
    catalog: bool,
}

fn may_overlap(folder: &Path, scope: Option<PathBuf>) -> bool {
    fn same_directory_or_ancestor(path: &Path, descendant: &Path) -> bool {
        let Ok(identity) = std::fs::metadata(path) else {
            return true;
        };
        descendant.ancestors().any(|ancestor| {
            std::fs::metadata(ancestor).map_or(true, |metadata| {
                metadata.dev() == identity.dev() && metadata.ino() == identity.ino()
            })
        })
    }
    scope.is_some_and(|scope| {
        std::fs::canonicalize(scope).map_or(true, |scope| {
            folder.starts_with(&scope)
                || scope.starts_with(folder)
                || same_directory_or_ancestor(folder, &scope)
                || same_directory_or_ancestor(&scope, folder)
        })
    })
}

pub fn valid_id(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn response_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Organizer returned an unexpected receipt",
    )
}

fn rename_review(
    folder: &Path,
    source: &str,
    proposed: &str,
    prefix: String,
    start: u32,
) -> io::Result<Review> {
    let reply = organize::rename_one(
        folder,
        source,
        &Options {
            prefix: &prefix,
            start,
            digits: 3,
            order: Order::Selection,
        },
        None,
    )?;
    let proof: RenameProof = serde_json::from_value(reply)?;
    if proof.state != "review_only"
        || !valid_id(&proof.receipt)
        || proof.approval != proof.receipt
        || proof.original != source
        || proof.proposed != proposed
        || proof.folder != std::path::absolute(folder)?
    {
        return Err(response_error());
    }
    Ok(Review::Rename {
        names: Names {
            folder: proof.folder,
            original: proof.original,
            proposed: proof.proposed,
            id: proof.receipt,
        },
        prefix,
        start,
    })
}

fn decode_receipt(raw: Value, folder: &Path, id: &str) -> io::Result<Receipt> {
    let receipt: Receipt = serde_json::from_value(raw)?;
    if !valid_id(&receipt.receipt)
        || receipt.receipt != id
        || receipt.folder != std::path::absolute(folder)?
        || receipt
            .undo_approval
            .as_deref()
            .is_some_and(|value| !valid_id(value) || !receipt.state.permits_undo())
    {
        return Err(response_error());
    }
    Ok(receipt)
}

fn apply_review(review: &Review) -> io::Result<&'static str> {
    let names = review.names();
    let raw = match review {
        Review::Rename { prefix, start, .. } => organize::rename_one(
            &names.folder,
            &names.original,
            &Options {
                prefix,
                start: *start,
                digits: 3,
                order: Order::Selection,
            },
            Some(&names.id),
        )?,
        Review::Undo { approval, .. } => {
            organize::rename_receipt(&names.folder, &names.id, Some(approval))?
        }
    };
    let proof = decode_receipt(raw, &names.folder, &names.id)?;
    confirmed(review, &proof)
}

fn confirmed(review: &Review, proof: &Receipt) -> io::Result<&'static str> {
    let names = review.names();
    if proof.original != names.original || proof.proposed != names.proposed {
        return Err(response_error());
    }
    match (review.undo(), proof.state) {
        (false, ReceiptState::Renamed) => Ok("Renamed one file"),
        (true, ReceiptState::Restored) => Ok("Restored the original name"),
        _ => Err(response_error()),
    }
}

impl Workspace {
    pub fn prepare_native_rename(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.organizer;
        if self.page != Page::Organizer
            || self.picker_open
            || model.pending
            || !model.actions.editable()
            || model.actions.open
        {
            return;
        }
        let (Some(Ok(preview)), Some(selection)) = (&model.result, &model.selection) else {
            return;
        };
        let [row] = preview.rows.as_slice() else {
            return;
        };
        let [selected] = selection.files.as_slice() else {
            return;
        };
        if row.status != Status::Proposed || selected != &row.source {
            return;
        }
        let raw = model.first.read(cx).query();
        let Ok(start) = raw.parse::<u32>() else {
            return;
        };
        let prefix = model.prefix.read(cx).query().to_owned();
        let source = row.source.clone();
        let target = row.proposed_name.clone();
        let folder = selection.folder.clone();
        let generation = model.generation;
        model.actions.problem = None;
        model.actions.busy = Some("Checking the private folder and current file…");
        let work =
            cx.background_spawn(
                async move { rename_review(&folder, &source, &target, prefix, start) },
            );
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.organizer;
                model.actions.busy = None;
                if this.page == Page::Organizer && model.generation == generation {
                    match result {
                        Ok(review) => model.actions.review = Some(review),
                        Err(_) => model.actions.problem = Some("Rename review unavailable. Select one unchanged regular file up to 16 MiB in an owner-only private folder on a supported Linux filesystem. The destination must be unused."),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn open_native_receipt(&mut self, previous: bool, cx: &mut Context<Self>) {
        let model = &mut self.organizer;
        if self.page != Page::Organizer
            || self.picker_open
            || model.pending
            || !model.actions.editable()
        {
            return;
        }
        let previous = previous
            .then(|| {
                model
                    .actions
                    .notice
                    .as_ref()
                    .map(|notice| notice.names.clone())
            })
            .flatten();
        let flow = &mut model.actions;
        flow.clear_inspection();
        flow.open = true;
        if let Some(names) = previous {
            flow.receipt_folder = Some(names.folder);
            flow.receipt_input
                .update(cx, |field, cx| field.set_exact_line(&names.id, cx));
        } else if flow.receipt_folder.is_none() {
            flow.receipt_folder = model
                .selection
                .as_ref()
                .map(|selection| selection.folder.clone());
        }
        cx.notify();
    }

    pub fn choose_receipt_folder(&mut self, cx: &mut Context<Self>) {
        let flow = &self.organizer.actions;
        if self.page != Page::Organizer || self.picker_open || !flow.open || !flow.editable() {
            return;
        }
        self.picker_open = true;
        let generation = flow.generation;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose the private folder containing this rename receipt".into()),
        });
        cx.spawn(async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update(cx, |this, cx| {
                this.picker_open = false;
                let flow = &mut this.organizer.actions;
                if this.page == Page::Organizer && flow.open && flow.generation == generation {
                    match result {
                        Ok(Ok(Some(paths))) => if let Some(path) = paths.into_iter().next() {
                            flow.clear_inspection();
                            flow.receipt_folder = Some(path);
                        },
                        Ok(Ok(None)) => {},
                        _ => flow.problem = Some("The folder picker is unavailable. Launch with --organize-receipt FOLDER to choose the receipt folder."),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn inspect_native_receipt(&mut self, cx: &mut Context<Self>) {
        let flow = &mut self.organizer.actions;
        if self.page != Page::Organizer || self.picker_open || !flow.open || !flow.editable() {
            return;
        }
        let Some(folder) = flow.receipt_folder.clone() else {
            return;
        };
        let id = flow.receipt_input.read(cx).query().to_owned();
        if !valid_id(&id) {
            return;
        }
        flow.clear_inspection();
        flow.busy = Some("Inspecting the receipt and the two current names…");
        let generation = flow.generation;
        let work = cx.background_spawn(async move {
            organize::rename_receipt(&folder, &id, None)
                .and_then(|raw| decode_receipt(raw, &folder, &id))
        });
        cx.spawn(async move |weak, cx| {
            let outcome = work.await;
            let _ = weak.update(cx, |this, cx| {
                let flow = &mut this.organizer.actions;
                flow.busy = None;
                if this.page == Page::Organizer && flow.open && flow.generation == generation {
                    match outcome {
                        Ok(receipt) => flow.inspected = Some(receipt),
                        Err(_) => flow.problem = Some("Could not verify this receipt. Check the exact ID and its original private folder. No move was attempted."),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn review_native_undo(&mut self, cx: &mut Context<Self>) {
        let flow = &mut self.organizer.actions;
        if self.page != Page::Organizer || self.picker_open || !flow.open || !flow.editable() {
            return;
        }
        let Some(inspected) = &flow.inspected else {
            return;
        };
        if !inspected.can_undo() {
            return;
        }
        let Some(approval) = inspected.undo_approval.clone() else {
            return;
        };
        flow.review = Some(Review::Undo {
            names: Names {
                folder: inspected.folder.clone(),
                original: inspected.original.clone(),
                proposed: inspected.proposed.clone(),
                id: inspected.receipt.clone(),
            },
            approval,
        });
        cx.notify();
    }

    pub fn native_organizer_can_commit(&self) -> bool {
        self.cancel.is_none()
            && !self.recovery_pending
            && !self.picker_open
            && !self.saved_catalog.pending
            && self.saved_catalog.refreshing.is_none()
            && !self.saved_catalog.store_pending
            && self.saved_backup.busy.is_none()
            && !self.space_history.pending
    }

    pub fn confirm_native_organizer(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Organizer
            || !self.native_organizer_can_commit()
            || self.organizer.actions.busy.is_some()
        {
            return;
        }
        let Some(review) = self.organizer.actions.review.take() else {
            return;
        };
        let names = review.names().clone();
        let undo = review.undo();
        let local = self
            .scan
            .as_ref()
            .map(|scan| scan.root.clone())
            .or_else(|| self.root.clone());
        let compare_left = self.root.clone();
        let compare_right = self.compare_right.clone();
        let catalog = self.saved_catalog.root.clone();
        let flow = &mut self.organizer.actions;
        flow.busy = Some(if review.undo() {
            "Restoring the reviewed name…"
        } else {
            "Renaming the reviewed file…"
        });
        flow.committing = true;
        flow.problem = None;
        flow.notice = None;
        flow.inspected = None;
        let work = cx.background_spawn(async move {
            let directory = || {
                let path = std::fs::canonicalize(&names.folder).ok()?;
                let metadata = std::fs::metadata(&path).ok()?;
                Some((path, metadata.dev(), metadata.ino()))
            };
            let before = directory();
            let result = apply_review(&review);
            let folder = directory()
                .filter(|after| before.as_ref() == Some(after))
                .map(|(path, _, _)| path);
            let overlap = Invalidation {
                local: folder
                    .as_ref()
                    .is_none_or(|folder| may_overlap(folder, local)),
                compare: folder.as_ref().is_none_or(|folder| {
                    may_overlap(folder, compare_left) || may_overlap(folder, compare_right)
                }),
                catalog: folder
                    .as_ref()
                    .is_none_or(|folder| may_overlap(folder, catalog)),
            };
            (result, names, overlap)
        });
        cx.spawn(async move |weak, cx| {
            let (result, names, overlap) = work.await;
            let _ = weak.update(cx, |this, cx| {
                this.invalidate_organizer_paths(overlap.local, overlap.compare, overlap.catalog);
                let model = &mut this.organizer;
                model.clear_preview();
                model.selection = None;
                model.actions.busy = None;
                model.actions.committing = false;
                model.actions.notice = Some(Notice {
                    names,
                    confirmed: result.is_ok(),
                    undo,
                    status: result
                        .unwrap_or("Move not confirmed. Inspect the receipt before retrying."),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn names() -> Names {
        Names {
            folder: std::env::current_dir().unwrap(),
            original: "گزارش.JPG".into(),
            proposed: "Trip-001.JPG".into(),
            id: "a".repeat(64),
        }
    }

    fn report(names: &Names, state: &str, approval: Option<String>) -> Value {
        json!({
            "folder":names.folder, "original":names.original, "proposed":names.proposed,
            "receipt":names.id, "state":state, "undo_approval":approval,
        })
    }

    #[test]
    fn missing_completion_markers_are_inspectable_but_never_completion_success() {
        let names = names();
        let review = Review::Rename {
            names: names.clone(),
            prefix: "Trip".into(),
            start: 1,
        };
        let proof = decode_receipt(
            report(&names, "renamed_recovered", Some("b".repeat(64))),
            &names.folder,
            &names.id,
        )
        .unwrap();
        assert!(proof.can_undo());
        assert!(confirmed(&review, &proof).is_err());
        let proof = decode_receipt(
            report(&names, "renamed", Some("b".repeat(64))),
            &names.folder,
            &names.id,
        )
        .unwrap();
        assert_eq!(confirmed(&review, &proof).unwrap(), "Renamed one file");
        assert!(
            decode_receipt(
                report(&names, "conflict", Some("b".repeat(64))),
                &names.folder,
                &names.id
            )
            .is_err()
        );
        assert!(
            decode_receipt(
                report(&names, "renamed", None),
                &names.folder,
                &"c".repeat(64)
            )
            .is_err()
        );
        let mut mismatched = proof;
        mismatched.original = "a different file".into();
        assert!(confirmed(&review, &mismatched).is_err());
        let undo = Review::Undo {
            names: names.clone(),
            approval: "b".repeat(64),
        };
        let proof = decode_receipt(
            report(&names, "restored_recovered", None),
            &names.folder,
            &names.id,
        )
        .unwrap();
        assert!(!proof.can_undo());
        assert!(confirmed(&undo, &proof).is_err());
    }

    #[test]
    fn affected_scope_matches_components_and_fail_closed_for_unresolved_scopes() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().canonicalize().unwrap();
        let folder = root.join("photos");
        let similar = root.join("photostat");
        for p in [&folder, &similar] {
            std::fs::create_dir(p).unwrap();
        }
        assert!(may_overlap(&folder, Some(root.clone())));
        assert!(may_overlap(&folder, Some(folder.clone())));
        assert!(!may_overlap(&folder, Some(similar)));
        assert!(may_overlap(&folder, Some(root.join("missing"))));
        assert!(!may_overlap(&folder, None));
    }
}
