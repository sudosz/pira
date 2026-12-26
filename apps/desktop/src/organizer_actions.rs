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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Rename,
    Hold,
}

impl Purpose {
    pub fn page(self) -> Page {
        match self {
            Self::Rename => Page::Organizer,
            Self::Hold => Page::Cleanup,
        }
    }
    pub fn hold(self) -> bool {
        self == Self::Hold
    }
    fn inspect(self, folder: &Path, id: &str, token: Option<&str>) -> io::Result<Value> {
        match self {
            Self::Rename => organize::rename_receipt(folder, id, token),
            Self::Hold => organize::quarantine_receipt(folder, id, token),
        }
    }
    pub fn display_destination(self, proposed: &str) -> String {
        if self.hold() {
            format!(".pira-organizer/{proposed}")
        } else {
            proposed.into()
        }
    }
}

fn hold_claims(raw: &Value, proposed: &str) -> bool {
    proposed
        .strip_prefix("hold-")
        .and_then(|name| name.strip_suffix(".payload"))
        .is_some_and(valid_id)
        && raw["operation"] == "manual_quarantine"
        && raw["held_path"] == Purpose::Hold.display_destination(proposed)
        && raw["reclaimed_bytes"].as_u64() == Some(0)
        && raw["cache_safe"] == false
        && raw["permanent_deletion"] == false
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptState {
    PendingRename,
    Renamed,
    RenamedRecovered,
    PendingQuarantine,
    Quarantined,
    QuarantinedRecovered,
    UndoPending,
    #[serde(rename = "undo_blocked_original_occupied")]
    UndoBlocked,
    Restored,
    RestoredRecovered,
    Conflict,
}

impl ReceiptState {
    pub fn description(self, purpose: Purpose) -> &'static str {
        match self {
            Self::PendingRename | Self::PendingQuarantine => {
                "Intent saved; the original name is still in place."
            }
            Self::Quarantined => {
                "The journal and file identity indicate the file is held privately."
            }
            Self::QuarantinedRecovered => {
                "The held file was found, but the completion marker is missing."
            }
            Self::Renamed => "The journal and current names indicate a completed rename.",
            Self::RenamedRecovered => {
                "The renamed file was found, but the completion marker is missing."
            }
            Self::UndoPending if purpose.hold() => {
                "Restore intent is recorded; the file is still held."
            }
            Self::UndoPending => "Undo intent is recorded; the renamed file is still in place.",
            Self::UndoBlocked if purpose.hold() => {
                "Restore is blocked because the original name is occupied."
            }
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
            Self::Renamed
                | Self::RenamedRecovered
                | Self::Quarantined
                | Self::QuarantinedRecovered
                | Self::UndoPending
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
    Hold {
        names: Names,
    },
    Undo {
        names: Names,
        approval: String,
        purpose: Purpose,
    },
}

impl Review {
    pub fn names(&self) -> &Names {
        match self {
            Self::Rename { names, .. } | Self::Hold { names } | Self::Undo { names, .. } => names,
        }
    }

    pub fn purpose(&self) -> Purpose {
        match self {
            Self::Rename { .. } => Purpose::Rename,
            Self::Hold { .. } => Purpose::Hold,
            Self::Undo { purpose, .. } => *purpose,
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
    pub hold_selection: Option<PathBuf>,
    pub indexed_hold: Option<pira_core::scan::Entry>,
    pub receipt_input: Entity<SearchInput>,
    pub open: bool,
    pub inspected: Option<Receipt>,
    pub inspected_group: Option<crate::organizer_group::GroupReport>,
    pub review: Option<Review>,
    pub notice: Option<Notice>,
    pub problem: Option<&'static str>,
    pub busy: Option<&'static str>,
    pub committing: bool,
    receipt_value: String,
    generation: u64,
}

impl Flow {
    pub fn new(dark: bool, purpose: Purpose, cx: &mut Context<Workspace>) -> Self {
        let receipt_input = cx.new(|cx| {
            SearchInput::with_path_placeholder(dark, "Paste a 64-character receipt ID", cx)
                .with_accessible_name("Receipt ID")
        });
        cx.observe(&receipt_input, move |this, field, cx| {
            let value = field.read(cx).query();
            let flow = this.file_flow_mut(purpose);
            if flow.receipt_value != value {
                value.clone_into(&mut flow.receipt_value);
                flow.clear_inspection();
                cx.notify();
            }
        })
        .detach();
        Self {
            receipt_folder: None,
            hold_selection: None,
            indexed_hold: None,
            receipt_input,
            open: false,
            inspected: None,
            inspected_group: None,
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
        self.inspected_group = None;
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

fn hold_review_problem(error: &io::Error, indexed: bool) -> &'static str {
    if indexed && error.kind() == io::ErrorKind::InvalidData {
        // The selected Entry intentionally retains its original identity.
        // A rescan alone cannot update that selection: the user must select
        // the fresh indexed file again.
        "The indexed file changed or its identity is unavailable. Rescan and select the file again from Files or Overview."
    } else {
        "Hold review unavailable. Use one eligible regular file up to 16 MiB in an owner-only private folder. Hidden folders, target directories and Python bytecode are excluded."
    }
}

fn hold_review(
    folder: &Path,
    source: &str,
    indexed: Option<&pira_core::scan::Entry>,
) -> io::Result<Review> {
    let reply = match indexed {
        Some(entry) if entry.path == folder.join(source) => {
            organize::manual_quarantine_indexed(entry)?
        }
        Some(_) => return Err(response_error()),
        None => organize::manual_quarantine(folder, source, None)?,
    };
    let proof: RenameProof = serde_json::from_value(reply.clone())?;
    if proof.state != "review_only"
        || !valid_id(&proof.receipt)
        || proof.approval != proof.receipt
        || proof.original != source
        || proof.folder != std::path::absolute(folder)?
        || !hold_claims(&reply, &proof.proposed)
    {
        return Err(response_error());
    }
    Ok(Review::Hold {
        names: Names {
            folder: proof.folder,
            original: proof.original,
            proposed: proof.proposed,
            id: proof.receipt,
        },
    })
}

fn decode_receipt(raw: Value, folder: &Path, id: &str, purpose: Purpose) -> io::Result<Receipt> {
    let receipt: Receipt = serde_json::from_value(raw.clone())?;
    let type_matches = match purpose {
        Purpose::Hold => {
            !matches!(
                receipt.state,
                ReceiptState::PendingRename
                    | ReceiptState::Renamed
                    | ReceiptState::RenamedRecovered
            ) && hold_claims(&raw, &receipt.proposed)
        }
        Purpose::Rename => {
            !matches!(
                receipt.state,
                ReceiptState::PendingQuarantine
                    | ReceiptState::Quarantined
                    | ReceiptState::QuarantinedRecovered
            ) && raw.get("operation").is_none()
        }
    };
    if !type_matches
        || !valid_id(&receipt.receipt)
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
        Review::Hold { .. } => {
            organize::manual_quarantine(&names.folder, &names.original, Some(&names.id))?
        }
        Review::Undo {
            approval, purpose, ..
        } => purpose.inspect(&names.folder, &names.id, Some(approval))?,
    };
    let proof = decode_receipt(raw, &names.folder, &names.id, review.purpose())?;
    confirmed(review, &proof)
}

fn confirmed(review: &Review, proof: &Receipt) -> io::Result<&'static str> {
    let names = review.names();
    if proof.original != names.original || proof.proposed != names.proposed {
        return Err(response_error());
    }
    match (review.purpose(), review.undo(), proof.state) {
        (Purpose::Rename, false, ReceiptState::Renamed) => Ok("Renamed one file"),
        (Purpose::Hold, false, ReceiptState::Quarantined) => Ok("Held one file; no space freed"),
        (_, true, ReceiptState::Restored) => Ok("Restored the original name"),
        _ => Err(response_error()),
    }
}

impl Workspace {
    pub fn file_flow(&self, purpose: Purpose) -> &Flow {
        match purpose {
            Purpose::Rename => &self.organizer.actions,
            Purpose::Hold => &self.manual_hold,
        }
    }

    pub fn file_flow_mut(&mut self, purpose: Purpose) -> &mut Flow {
        match purpose {
            Purpose::Rename => &mut self.organizer.actions,
            Purpose::Hold => &mut self.manual_hold,
        }
    }

    pub fn choose_native_hold(&mut self, cx: &mut Context<Self>) {
        let flow = &self.manual_hold;
        if self.page != Page::Cleanup || self.picker_open || flow.open || !flow.editable() {
            return;
        }
        let generation = flow.generation;
        self.picker_open = true;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose one file to hold without deleting".into()),
        });
        cx.spawn(async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update(cx, |this, cx| {
                this.picker_open = false;
                let flow = &mut this.manual_hold;
                if this.page == Page::Cleanup && !flow.open && flow.generation == generation {
                    match result {
                        Ok(Ok(Some(mut paths))) if paths.len() == 1 => {
                            flow.clear_inspection();
                            flow.hold_selection = paths.pop();
                            flow.indexed_hold = None;
                        }
                        Ok(Ok(None)) => {}
                        _ => flow.problem = Some("Could not choose one file. Try again or launch with --hold-file PATH."),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn prepare_native_hold(&mut self, cx: &mut Context<Self>) {
        let flow = &mut self.manual_hold;
        if self.page != Page::Cleanup || self.picker_open || flow.open || !flow.editable() {
            return;
        }
        let Some(path) = &flow.hold_selection else {
            return;
        };
        let (Some(folder), Some(source)) = (
            path.parent(),
            path.file_name().and_then(|value| value.to_str()),
        ) else {
            flow.problem = Some("Choose one regular file with a supported name.");
            cx.notify();
            return;
        };
        let folder = folder.to_owned();
        let source = source.to_owned();
        let indexed = flow.indexed_hold.clone();
        flow.clear_inspection();
        flow.busy = Some("Checking the private folder and the selected file…");
        let generation = flow.generation;
        let work =
            cx.background_spawn(async move { hold_review(&folder, &source, indexed.as_ref()) });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let flow = &mut this.manual_hold;
                flow.busy = None;
                if this.page == Page::Cleanup && flow.generation == generation {
                    match result {
                        Ok(review) => flow.review = Some(review),
                        Err(error) => {
                            flow.problem =
                                Some(hold_review_problem(&error, flow.indexed_hold.is_some()))
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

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

    pub fn open_native_receipt(
        &mut self,
        purpose: Purpose,
        previous: bool,
        cx: &mut Context<Self>,
    ) {
        if self.page != purpose.page()
            || self.picker_open
            || (purpose == Purpose::Rename && self.organizer.pending)
            || !self.file_flow(purpose).editable()
        {
            return;
        }
        if purpose == Purpose::Rename {
            self.organizer.batch_review = None;
        }
        let default_folder = match purpose {
            Purpose::Rename => self
                .organizer
                .selection
                .as_ref()
                .map(|selected| selected.folder.clone()),
            Purpose::Hold => self
                .manual_hold
                .hold_selection
                .as_deref()
                .and_then(Path::parent)
                .map(Path::to_owned),
        };
        let flow = self.file_flow_mut(purpose);
        let previous = previous
            .then(|| flow.notice.as_ref().map(|notice| notice.names.clone()))
            .flatten();
        flow.clear_inspection();
        flow.open = true;
        if let Some(names) = previous {
            flow.receipt_folder = Some(names.folder);
            flow.receipt_input
                .update(cx, |field, cx| field.set_exact_line(&names.id, cx));
        } else if flow.receipt_folder.is_none() {
            flow.receipt_folder = default_folder;
        }
        cx.notify();
    }

    pub fn choose_receipt_folder(&mut self, purpose: Purpose, cx: &mut Context<Self>) {
        let flow = self.file_flow(purpose);
        if self.page != purpose.page() || self.picker_open || !flow.open || !flow.editable() {
            return;
        }
        let generation = flow.generation;
        self.picker_open = true;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose the original private folder containing this receipt".into()),
        });
        cx.spawn(async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update(cx, |this, cx| {
                this.picker_open = false;
                let on_page = this.page == purpose.page();
                let flow = this.file_flow_mut(purpose);
                if on_page && flow.open && flow.generation == generation {
                    match result {
                        Ok(Ok(Some(paths))) => if let Some(path) = paths.into_iter().next() {
                            flow.clear_inspection();
                            flow.receipt_folder = Some(path);
                        },
                        Ok(Ok(None)) => {},
                        _ => flow.problem = Some(match purpose {
                            Purpose::Rename => "The folder picker is unavailable. Launch with --organize-receipt FOLDER.",
                            Purpose::Hold => "The folder picker is unavailable. Launch with --hold-receipt FOLDER.",
                        }),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn open_group_notice_receipt(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Organizer
            || self.picker_open
            || self.organizer.pending
            || self.organizer.actions.open
            || !self.organizer.actions.editable()
        {
            return;
        }
        let Some(notice) = &self.organizer.batch_notice else {
            return;
        };
        let folder = notice.reviewed.folder.clone();
        let id = notice.reviewed.batch_receipt.clone();
        self.organizer.batch_review = None;
        self.prefill_group_receipt(folder, &id, cx);
    }

    pub fn open_group_child_receipt(
        &mut self,
        batch_id: &str,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        if self.page != Page::Organizer
            || self.picker_open
            || self.organizer.pending
            || !self.organizer.actions.open
            || !self.organizer.actions.editable()
        {
            return;
        }
        let Some(report) = &self.organizer.actions.inspected_group else {
            return;
        };
        if report.batch_receipt != batch_id {
            return;
        }
        let Some(row) = report.rows.get(index).filter(|row| row.state.inspectable()) else {
            return;
        };
        let folder = report.folder.clone();
        let id = row.receipt.clone();
        self.prefill_group_receipt(folder, &id, cx);
    }

    fn prefill_group_receipt(&mut self, folder: PathBuf, id: &str, cx: &mut Context<Self>) {
        let flow = &mut self.organizer.actions;
        flow.clear_inspection();
        flow.open = true;
        flow.receipt_folder = Some(folder);
        flow.receipt_input
            .update(cx, |field, cx| field.set_exact_line(id, cx));
        cx.notify();
    }

    pub fn inspect_native_receipt(&mut self, purpose: Purpose, cx: &mut Context<Self>) {
        if self.page != purpose.page() || self.picker_open {
            return;
        }
        let flow = self.file_flow_mut(purpose);
        if !flow.open || !flow.editable() {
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
            match purpose
                .inspect(&folder, &id, None)
                .and_then(|raw| decode_receipt(raw, &folder, &id, purpose))
            {
                Ok(receipt) => Ok((Some(receipt), None)),
                Err(_) if purpose == Purpose::Rename => {
                    crate::organizer_group::GroupReport::inspect(&folder, &id)
                        .map(|report| (None, Some(report)))
                }
                Err(error) => Err(error),
            }
        });
        cx.spawn(async move |weak, cx| {
            let outcome = work.await;
            let _ = weak.update(cx, |this, cx| {
                let on_page = this.page == purpose.page();
                let flow = this.file_flow_mut(purpose);
                flow.busy = None;
                if on_page && flow.open && flow.generation == generation {
                    match outcome {
                        Ok((receipt, group)) => { flow.inspected = receipt; flow.inspected_group = group; },
                        Err(_) => flow.problem = Some("Could not verify this receipt. Check the exact ID and its original private folder. No move was attempted."),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn review_native_undo(&mut self, purpose: Purpose, cx: &mut Context<Self>) {
        if self.page != purpose.page() || self.picker_open {
            return;
        }
        let flow = self.file_flow_mut(purpose);
        if !flow.open || !flow.editable() {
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
            purpose,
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

    pub fn confirm_native_organizer(&mut self, purpose: Purpose, cx: &mut Context<Self>) {
        if self.page != purpose.page()
            || !self.native_organizer_can_commit()
            || self.file_flow(purpose).busy.is_some()
        {
            return;
        }
        let Some(review) = self.file_flow_mut(purpose).review.take() else {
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
        let flow = self.file_flow_mut(purpose);
        flow.busy = Some(if review.undo() {
            "Restoring the reviewed name…"
        } else if purpose.hold() {
            "Moving the reviewed file into the private hold…"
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
                // A write from Cleanup can also invalidate an older Organizer preview.
                this.organizer.clear_preview();
                this.organizer.selection = None;
                let flow = this.file_flow_mut(purpose);
                flow.hold_selection = None;
                flow.indexed_hold = None;
                flow.busy = None;
                flow.committing = false;
                flow.notice = Some(Notice {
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
    fn stale_indexed_hold_requires_reselecting_the_fresh_entry() {
        let changed = io::Error::new(io::ErrorKind::InvalidData, "indexed identity changed");
        assert!(
            hold_review_problem(&changed, true)
                .contains("Rescan and select the file again from Files or Overview.")
        );
        assert!(!hold_review_problem(&changed, false).contains("Rescan"));
        let unavailable = io::Error::new(io::ErrorKind::PermissionDenied, "permission denied");
        assert!(!hold_review_problem(&unavailable, true).contains("Rescan"));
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
            Purpose::Rename,
        )
        .unwrap();
        assert!(proof.can_undo());
        assert!(confirmed(&review, &proof).is_err());
        let proof = decode_receipt(
            report(&names, "renamed", Some("b".repeat(64))),
            &names.folder,
            &names.id,
            Purpose::Rename,
        )
        .unwrap();
        assert_eq!(confirmed(&review, &proof).unwrap(), "Renamed one file");
        assert!(
            decode_receipt(
                report(&names, "conflict", Some("b".repeat(64))),
                &names.folder,
                &names.id,
                Purpose::Rename,
            )
            .is_err()
        );
        assert!(
            decode_receipt(
                report(&names, "renamed", None),
                &names.folder,
                &"c".repeat(64),
                Purpose::Rename,
            )
            .is_err()
        );
        let mut mismatched = proof;
        mismatched.original = "a different file".into();
        assert!(confirmed(&review, &mismatched).is_err());
        let undo = Review::Undo {
            names: names.clone(),
            approval: "b".repeat(64),
            purpose: Purpose::Rename,
        };
        let proof = decode_receipt(
            report(&names, "restored_recovered", None),
            &names.folder,
            &names.id,
            Purpose::Rename,
        )
        .unwrap();
        assert!(!proof.can_undo());
        assert!(confirmed(&undo, &proof).is_err());
    }

    #[test]
    fn manual_hold_requires_exact_kind_and_zero_reclaim_before_claiming_success() {
        let mut names = names();
        names.proposed = format!("hold-{}.payload", "a".repeat(64));
        let review = Review::Hold {
            names: names.clone(),
        };
        let mut raw = report(&names, "quarantined", Some("b".repeat(64)));
        raw["operation"] = json!("manual_quarantine");
        raw["held_path"] = json!(Purpose::Hold.display_destination(&names.proposed));
        raw["reclaimed_bytes"] = json!(0);
        raw["cache_safe"] = json!(false);
        raw["permanent_deletion"] = json!(false);
        let receipt = decode_receipt(raw.clone(), &names.folder, &names.id, Purpose::Hold).unwrap();
        assert_eq!(
            confirmed(&review, &receipt).unwrap(),
            "Held one file; no space freed"
        );
        assert!(decode_receipt(raw.clone(), &names.folder, &names.id, Purpose::Rename).is_err());
        let mut wrong_path = raw.clone();
        wrong_path["held_path"] = json!("another location");
        assert!(decode_receipt(wrong_path, &names.folder, &names.id, Purpose::Hold).is_err());
        let mut wrong_bytes = raw.clone();
        wrong_bytes["reclaimed_bytes"] = json!(1);
        assert!(decode_receipt(wrong_bytes, &names.folder, &names.id, Purpose::Hold).is_err());
        raw["state"] = json!("quarantined_recovered");
        let interrupted = decode_receipt(raw, &names.folder, &names.id, Purpose::Hold).unwrap();
        assert!(interrupted.can_undo());
        assert!(confirmed(&review, &interrupted).is_err());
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
