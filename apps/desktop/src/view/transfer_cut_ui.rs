//! Single-file Linux Cut, intentionally separate from Copy and Verify.
use super::{
    Palette, TransferWindow, button, heading, human_bytes, label, panel, selected_row,
    transfer_path_label,
};
use gpui::{ClipboardItem, Context, Div, PathPromptOptions, div, prelude::*};
use pira_core::transfer::{CutObservation, CutReceipt, CutReview, CutState};
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct CutPane {
    pub(super) selected: bool,
    pub(super) busy: bool,
    source: Option<PathBuf>,
    destination: Option<PathBuf>,
    reviewed: Option<CutReview>,
    receipt: Option<CutReceipt>,
    observation: Option<CutObservation>,
    undo_reviewed: bool,
    status: Option<&'static str>,
    error: Option<String>,
}

fn result_label(state: CutState) -> &'static str {
    match state {
        CutState::Moved => "File moved",
        CutState::Restored => "File restored",
        CutState::UndoBlockedOriginalOccupied => "Original location is occupied",
        CutState::PendingMove => "Move not applied",
        CutState::MoveUnconfirmed => "Move could not be confirmed",
        CutState::UndoPending => "Undo not confirmed",
        CutState::RestoreUnconfirmed => "Restore could not be confirmed",
        CutState::Conflict => "Receipt no longer matches the files",
    }
}

impl TransferWindow {
    pub(super) fn select_cut(&mut self, cx: &mut Context<Self>) {
        if !self.busy() {
            self.verify_mode = false;
            self.cut.selected = true;
            self.notice = None;
            cx.notify();
        }
    }

    fn pick_cut_path(&mut self, folder: bool, cx: &mut Context<Self>) {
        if self.busy() || !self.cut.selected || self.cut.receipt.is_some() {
            return;
        }
        self.cut.busy = true;
        self.cut.error = None;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(
                if folder {
                    "Choose destination folder"
                } else {
                    "Choose one file to move"
                }
                .into(),
            ),
        });
        cx.spawn(async move |weak, cx| {
            let result = dialog.await;
            let _ = weak.update(cx, |this, cx| {
                this.cut.busy = false;
                match result {
                    Ok(Ok(Some(paths))) if paths.len() == 1 => {
                        let selected = paths.into_iter().next();
                        if folder {
                            this.cut.destination = selected;
                        } else {
                            this.cut.source = selected;
                        }
                        this.cut.reviewed = None;
                    }
                    Ok(Ok(None)) => {}
                    Ok(Ok(Some(_))) => this.cut.error = Some("Choose exactly one item.".into()),
                    _ => this.cut.error = Some(
                        "The file picker didn’t open. Retry the selection in your desktop session."
                            .into(),
                    ),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn review_cut(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.cut.receipt.is_some() {
            return;
        }
        let (Some(source), Some(destination)) =
            (self.cut.source.clone(), self.cut.destination.clone())
        else {
            return;
        };
        self.cut.reviewed = None;
        self.cut.error = None;
        self.cut.busy = true;
        self.cut.status = Some("Reviewing without changes…");
        let work = cx.background_spawn(async move { CutReview::prepare(&source, &destination) });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                this.cut.busy = false;
                this.cut.status = None;
                match result {
                    Ok(review) => this.cut.reviewed = Some(review),
                    Err(error) => this.cut.error = Some(format!("Nothing moved. {error}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_cut(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.cut.receipt.is_some() {
            return;
        }
        let Some(review) = self.cut.reviewed.take() else {
            return;
        };
        self.cut.receipt = Some(review.receipt().clone());
        self.run_cut_receipt("Moving file…", async move { review.apply() }, cx);
    }

    fn inspect_cut(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(receipt) = self.cut.receipt.clone() else {
            return;
        };
        self.run_cut_receipt(
            "Checking the receipt…",
            async move { receipt.inspect() },
            cx,
        );
    }

    fn undo_cut(&mut self, cx: &mut Context<Self>) {
        if self.busy() || !self.cut.undo_reviewed {
            return;
        }
        let Some(review) = self.cut.observation.take().filter(CutObservation::can_undo) else {
            return;
        };
        self.run_cut_receipt("Restoring file…", async move { review.apply_undo() }, cx);
    }

    fn run_cut_receipt(
        &mut self,
        status: &'static str,
        action: impl Future<Output = std::io::Result<CutObservation>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.cut.busy = true;
        self.cut.error = None;
        self.cut.observation = None;
        self.cut.undo_reviewed = false;
        self.cut.status = Some(status);
        let work = cx.background_spawn(action);
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                this.cut.busy = false;
                this.cut.status = None;
                match result {
                    Ok(observation) => {
                        this.cut.undo_reviewed = status == "Checking the receipt…" && observation.can_undo();
                        this.cut.observation = Some(observation);
                    }
                    Err(error) => {
                        this.cut.error = Some(format!("Could not confirm the operation. {error} Check the receipt before starting another move."));
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn cut_footer(&self, row: Div, p: Palette, cx: &Context<Self>) -> Div {
        if self.busy() {
            return row;
        }
        if self.cut.reviewed.is_some() {
            row.child(button(
                "cut-edit",
                "Edit selection",
                p,
                false,
                |this, _, _, cx| {
                    this.cut.reviewed = None;
                    cx.notify();
                },
                cx,
            ))
            .child(button(
                "cut-approve",
                "Move file",
                p,
                true,
                |this, _, _, cx| this.apply_cut(cx),
                cx,
            ))
        } else if self.cut.undo_reviewed {
            row.child(button(
                "cut-undo",
                "Restore file",
                p,
                true,
                |this, _, _, cx| this.undo_cut(cx),
                cx,
            ))
        } else if self.cut.receipt.is_none()
            && self.cut.source.is_some()
            && self.cut.destination.is_some()
        {
            row.child(button(
                "cut-review",
                "Review move",
                p,
                true,
                |this, _, _, cx| this.review_cut(cx),
                cx,
            ))
        } else {
            row
        }
    }

    pub(super) fn cut_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let path = |value: &Option<PathBuf>| {
            value
                .as_deref()
                .map_or_else(|| "Not selected".into(), transfer_path_label)
        };
        let state = &self.cut;
        let mut content = div().flex().flex_col().gap_3().child(
            panel(p).child(heading("Move one file", p)).child(label(
                "Up to 16 MiB, between private folders on the same supported Linux filesystem.",
                p.muted,
            )),
        );
        if state.busy {
            content = content.child(super::super::operation_progress::unknown(
                "transfer-move-progress",
                "Processing reviewed move",
                p,
                self.appearance.motion && !cx.reduce_motion(),
            ));
        }
        if state.receipt.is_none() && state.reviewed.is_none() {
            content = content.child(
                panel(p)
                    .child(selected_row("FILE", path(&state.source), p))
                    .child(selected_row(
                        "DESTINATION FOLDER",
                        path(&state.destination),
                        p,
                    ))
                    .when(!state.busy, |body| {
                        body.child(
                            div()
                                .flex()
                                .gap_2()
                                .child(button(
                                    "cut-pick-file",
                                    "Choose file",
                                    p,
                                    false,
                                    |this, _, _, cx| this.pick_cut_path(false, cx),
                                    cx,
                                ))
                                .child(button(
                                    "cut-pick-folder",
                                    "Choose folder",
                                    p,
                                    false,
                                    |this, _, _, cx| this.pick_cut_path(true, cx),
                                    cx,
                                )),
                        )
                    }),
            );
        }
        if let Some(review) = &state.reviewed {
            content = content.child(
                panel(p)
                    .child(heading(
                        format!("Ready to move · {}", human_bytes(review.bytes())),
                        p,
                    ))
                    .child(selected_row(
                        "FROM",
                        transfer_path_label(review.source()),
                        p,
                    ))
                    .child(selected_row(
                        "TO",
                        transfer_path_label(review.destination()),
                        p,
                    ))
                    .child(label(
                        "The file will leave its original folder. No existing file is replaced.",
                        p.muted,
                    )),
            );
        }
        if let Some(observation) = &state.observation {
            let reviewing_undo = state.undo_reviewed;
            content = content.child(
                panel(p)
                    .child(heading(
                        if reviewing_undo {
                            "Review undo"
                        } else {
                            result_label(observation.state)
                        },
                        p,
                    ))
                    .child(selected_row(
                        if reviewing_undo {
                            "RESTORE FROM"
                        } else {
                            "ORIGINAL LOCATION"
                        },
                        transfer_path_label(if reviewing_undo {
                            &observation.destination
                        } else {
                            &observation.source
                        }),
                        p,
                    ))
                    .child(selected_row(
                        if reviewing_undo {
                            "RESTORE TO"
                        } else {
                            "DESTINATION"
                        },
                        transfer_path_label(if reviewing_undo {
                            &observation.source
                        } else {
                            &observation.destination
                        }),
                        p,
                    )),
            );
        }
        if state.receipt.is_some() && !state.busy && !state.undo_reviewed {
            let undo_available = state
                .observation
                .as_ref()
                .is_some_and(CutObservation::can_undo);
            let resolved = state
                .observation
                .as_ref()
                .is_some_and(|o| matches!(o.state, CutState::Restored | CutState::Moved));
            content = content.child(
                div()
                    .flex()
                    .gap_2()
                    .child(button(
                        "cut-inspect",
                        if undo_available {
                            "Review undo"
                        } else {
                            "Check receipt"
                        },
                        p,
                        false,
                        |this, _, _, cx| this.inspect_cut(cx),
                        cx,
                    ))
                    .child(button(
                        "cut-copy-receipt",
                        "Copy receipt ID",
                        p,
                        false,
                        |this, _, _, cx| {
                            if let Some(receipt) = &this.cut.receipt {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    receipt.id().to_owned(),
                                ));
                            }
                        },
                        cx,
                    ))
                    .when(resolved, |row| {
                        row.child(button(
                            "cut-reset",
                            "New move",
                            p,
                            false,
                            |this, _, _, cx| {
                                this.cut = CutPane {
                                    selected: true,
                                    ..Default::default()
                                };
                                cx.notify();
                            },
                            cx,
                        ))
                    }),
            );
        }
        if let Some(status) = state.status {
            content = content.child(panel(p).child(label(status, p.muted)));
        }
        if let Some(error) = &state.error {
            content = content.child(panel(p).child(label(error.clone(), p.text)));
        }
        content
    }
}
