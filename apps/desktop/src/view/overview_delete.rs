use super::{Palette, heading, label, overview_trash::dialog_button, panel};
use crate::{search_input::SearchInput, typography, workspace::Workspace};
use gpui::{
    Context, FocusHandle, Focusable, IntoElement, Pixels, Role, Window, div, prelude::*, px, rgb,
};
use pira_core::{human_bytes, permanent_delete as backend};
use std::path::PathBuf;

#[derive(Default)]
pub(crate) struct OverviewDelete {
    state: State,
    generation: u64,
    prior: Option<FocusHandle>,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Reviewing(PathBuf),
    Ready(backend::Review),
    Running(PathBuf),
    Recoverable {
        staged: backend::Staged,
        reason: String,
    },
    Outstanding {
        journal: PathBuf,
        reason: String,
    },
    Failed(String),
    Deleted,
    Restored,
}

fn required_phrase(name: &str) -> String {
    format!("{name} DELETE")
}

impl OverviewDelete {
    pub fn open(&self) -> bool {
        !matches!(self.state, State::Idle)
    }

    fn busy(&self) -> bool {
        matches!(self.state, State::Running(_))
    }

    pub fn reset_for_scan(&mut self) {
        if matches!(self.state, State::Reviewing(_) | State::Ready(_)) {
            self.state = State::Idle;
            self.generation = self.generation.wrapping_add(1);
            self.prior = None;
        }
    }

    pub fn key(
        &mut self,
        controls: (
            &FocusHandle,
            &gpui::Entity<SearchInput>,
            &FocusHandle,
            &FocusHandle,
        ),
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> bool {
        if !self.open() {
            return false;
        }
        let (this_focus, field, dismiss_focus, action_focus) = controls;
        match event.keystroke.key.as_str() {
            "escape" => {
                self.dismiss(this_focus, window, cx);
                true
            }
            "tab" => {
                let field_focus = field.read(cx).focus_handle(cx);
                let allowed = match &self.state {
                    State::Ready(review)
                        if field.read(cx).query() == required_phrase(review.typed_filename()) =>
                    {
                        vec![field_focus, dismiss_focus.clone(), action_focus.clone()]
                    }
                    State::Ready(_) => vec![field_focus, dismiss_focus.clone()],
                    State::Recoverable { .. } => vec![dismiss_focus.clone(), action_focus.clone()],
                    State::Running(_) => Vec::new(),
                    _ => vec![dismiss_focus.clone()],
                };
                if !allowed.is_empty() {
                    let index = allowed.iter().position(|f| f.is_focused(window));
                    let next = match index {
                        None if event.keystroke.modifiers.shift => allowed.len() - 1,
                        None => 0,
                        Some(i) if event.keystroke.modifiers.shift => {
                            (i + allowed.len() - 1) % allowed.len()
                        }
                        Some(i) => (i + 1) % allowed.len(),
                    };
                    window.focus(&allowed[next], cx);
                }
                true
            }
            _ => false,
        }
    }

    fn dismiss(
        &mut self,
        fallback: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        // A recovery receipt stays visible until explicitly restored or left in place.
        if self.busy() || matches!(self.state, State::Recoverable { .. }) {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.state = State::Idle;
        window.focus(self.prior.take().as_ref().unwrap_or(fallback), cx);
        cx.notify();
    }

    fn keep(&mut self, fallback: &FocusHandle, window: &mut Window, cx: &mut Context<Workspace>) {
        if let State::Recoverable { staged, .. } = &self.state {
            self.state = State::Outstanding {
                journal: staged.journal().to_path_buf(),
                reason: "The file remains recoverable in the private holding folder. No final deletion was confirmed.".into(),
            };
        } else {
            self.dismiss(fallback, window, cx);
        }
        cx.notify();
    }
}

pub(super) fn stage_review(
    this: &mut Workspace,
    path: PathBuf,
    indexed: u64,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if !super::overview_files::can_review_file_action(this)
        || this.overview_delete.open()
        || this.overview_trash.open()
        || !this
            .largest_file_menu
            .as_ref()
            .is_some_and(|(selected, _)| selected == &path)
    {
        return;
    }
    this.overview_delete_input.update(cx, |input, cx| {
        input.set_exact_line("", cx);
    });
    let flow = &mut this.overview_delete;
    flow.prior = this.largest_file_menu.take().and_then(|(_, focus)| focus);
    flow.generation = flow.generation.wrapping_add(1);
    let generation = flow.generation;
    flow.state = State::Reviewing(path.clone());
    window.focus(&this.overview_delete_input.read(cx).focus_handle(cx), cx);
    let work = cx.background_spawn(async move { backend::review(&path) });
    cx.spawn(async move |weak, cx| {
        let result = work.await;
        let _ = weak.update(cx, |this, cx| {
            let state = &mut this.overview_delete;
            if state.generation != generation || !matches!(state.state, State::Reviewing(_)) {
                return;
            }
            state.state = match result {
                Ok(r) if r.logical_bytes() == indexed => State::Ready(r),
                Ok(_) => State::Failed(
                    "No file moved: its size changed since the scan. Close this review and rescan."
                        .into(),
                ),
                Err(e) => State::Failed(super::overview_files::file_review_error(&e)),
            };
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

// Called only after exact typed phrase + explicit destructive button.
// Staging and erasure remain separate guarded backend operations.
fn confirm(this: &mut Workspace, cx: &mut Context<Workspace>) {
    if !super::overview_files::can_review_file_action(this) {
        return;
    }
    let flow = &mut this.overview_delete;
    let State::Ready(view) = &flow.state else {
        return;
    };
    let typed = this.overview_delete_input.read(cx).query();
    let Some(typed_name) = typed.strip_suffix(" DELETE") else {
        return;
    };
    if typed_name != view.typed_filename() {
        return;
    }
    let typed_name = typed_name.to_owned();
    let State::Ready(view) = std::mem::take(&mut flow.state) else {
        return;
    };
    let generation = flow.generation;
    flow.state = State::Running(view.path().to_path_buf());
    let work = cx.background_spawn(async move {
        let outcome = backend::stage(&view, &typed_name, view.confirmation_token());
        let staged = match outcome {
            Ok(backend::StageOutcome::Staged(staged)) => staged,
            Ok(backend::StageOutcome::NeedsAttention { journal, reason }) => {
                return State::Outstanding {
                    journal,
                    reason: reason.into(),
                };
            }
            Err(e) => return State::Failed(super::overview_files::file_review_error(&e)),
        };
        match backend::commit(&staged, "DELETE", staged.confirmation_token()) {
            Ok(backend::EraseOutcome::ErasedSynced) => State::Deleted,
            Ok(backend::EraseOutcome::StagedRecoverable { reason, .. }) => State::Recoverable {
                staged,
                reason: reason.into(),
            },
            Ok(backend::EraseOutcome::UnlinkDurabilityUnknown { journal }) => State::Outstanding {
                journal,
                reason: "The removal could not be fully verified. Do not try again.".into(),
            },
            Err(e) => State::Recoverable {
                staged,
                reason: e.to_string(),
            },
        }
    });
    cx.spawn(async move |weak, cx| {
        let result = work.await;
        let _ = weak.update(cx, |this, cx| {
            let flow = &mut this.overview_delete;
            if generation == flow.generation && flow.busy() {
                flow.state = result;
                cx.notify();
            }
        });
    })
    .detach();
    cx.notify();
}

fn restore(this: &mut Workspace, cx: &mut Context<Workspace>) {
    let flow = &mut this.overview_delete;
    if !matches!(flow.state, State::Recoverable { .. }) {
        return;
    }
    let State::Recoverable { staged, .. } = std::mem::take(&mut flow.state) else {
        return;
    };
    let generation = flow.generation;
    flow.state = State::Running(staged.path().to_path_buf());
    let work = cx.background_spawn(async move {
        match backend::restore(&staged) {
            Ok(backend::RestoreOutcome::Restored) => State::Restored,
            Ok(backend::RestoreOutcome::NeedsAttention { journal, reason }) => State::Outstanding {
                journal,
                reason: reason.into(),
            },
            Err(e) => State::Recoverable {
                staged,
                reason: e.to_string(),
            },
        }
    });
    cx.spawn(async move |weak, cx| {
        let result = work.await;
        let _ = weak.update(cx, |this, cx| {
            let flow = &mut this.overview_delete;
            if generation == flow.generation && flow.busy() {
                flow.state = result;
                cx.notify();
            }
        });
    })
    .detach();
    cx.notify();
}

pub(super) fn dialog(
    this: &Workspace,
    height: Pixels,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let (title, detail, path) = match &this.overview_delete.state {
        State::Idle => ("Permanently delete file", String::new(), None),
        State::Reviewing(p) => (
            "Review permanent deletion",
            "Checking this file. Nothing has moved.".into(),
            Some(p.as_path()),
        ),
        State::Ready(r) => (
            "Permanently delete this file?",
            format!(
                "{} logical · This deletes the file without moving it to Trash. You can’t undo this.",
                human_bytes(r.logical_bytes())
            ),
            Some(r.path()),
        ),
        State::Running(p) => (
            "Finishing file operation",
            "Leave this file and its folder untouched until the operation reports its result."
                .into(),
            Some(p.as_path()),
        ),
        State::Recoverable { staged, reason } => (
            "File was not permanently deleted",
            format!("Restore the file, or leave it in the recovery folder.\nDetails: {reason}"),
            Some(staged.journal()),
        ),
        State::Outstanding { journal, reason } => (
            "Check the recovery folder",
            reason.clone(),
            Some(journal.as_path()),
        ),
        State::Failed(reason) => ("Could not delete file", reason.clone(), None),
        State::Deleted => (
            "File permanently deleted",
            "Rescan to update the indexed totals.".into(),
            None,
        ),
        State::Restored => (
            "File restored",
            "The file was returned to its original path.".into(),
            None,
        ),
    };
    let (visible_title, exact_title) = if let State::Ready(review) = &this.overview_delete.state {
        let (short, exact) = super::overview_files::reviewed_file_subject(review.path());
        (
            format!("Permanently delete “{short}”?"),
            format!("Permanently delete “{exact}”?"),
        )
    } else {
        (title.to_owned(), title.to_owned())
    };
    let mut body = panel(p)
        .shadow_lg()
        .w_full()
        .child(if matches!(this.overview_delete.state, State::Deleted) {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(super::motion::removal_receipt(
                    "permanent-removal-receipt",
                    this.overview_delete.generation,
                    p.text,
                    p.active,
                    this,
                    cx,
                ))
                .child(heading(visible_title, p))
                .into_any_element()
        } else {
            heading(visible_title, p).into_any_element()
        })
        .child(label(detail, p.muted));
    if let Some(path) = path {
        body = body.child(
            div()
                .id("overview-delete-path")
                .overflow_x_scroll()
                .child(label(typography::path_label(path), p.text).flex_none()),
        );
    }
    let ready = if let State::Ready(r) = &this.overview_delete.state {
        let phrase = required_phrase(r.typed_filename());
        let matches = this.overview_delete_input.read(cx).query() == phrase;
        body = body
            .child(label(format!("Type exactly: {phrase}"), p.muted))
            .child(this.overview_delete_input.clone());
        matches
    } else {
        false
    };
    let recoverable = matches!(this.overview_delete.state, State::Recoverable { .. });
    if !this.overview_delete.busy() {
        let dismiss = if recoverable {
            "Leave in recovery"
        } else if matches!(
            this.overview_delete.state,
            State::Reviewing(_) | State::Ready(_)
        ) {
            "Cancel"
        } else {
            "Close"
        };
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .flex_wrap()
                .child(dialog_button(
                    "overview-delete-dismiss",
                    dismiss,
                    p,
                    false,
                    &this.overview_delete_cancel_focus,
                    |this, _, window, cx| this.overview_delete.keep(&this.focus, window, cx),
                    cx,
                ))
                .when(ready, |row| {
                    row.child(dialog_button(
                        "overview-delete-final",
                        "Delete permanently",
                        p,
                        true,
                        &this.overview_delete_action_focus,
                        |this, _, _, cx| confirm(this, cx),
                        cx,
                    ))
                })
                .when(recoverable, |row| {
                    row.child(dialog_button(
                        "overview-delete-restore",
                        "Restore file",
                        p,
                        true,
                        &this.overview_delete_action_focus,
                        |this, _, _, cx| restore(this, cx),
                        cx,
                    ))
                }),
        );
    }
    div()
        .id("overview-delete-layer")
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgb(0x000000).alpha(if this.dark { 0.63 } else { 0.40 }))
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .child(
            div()
                .id("overview-delete-dialog")
                .role(Role::Dialog)
                .aria_label(exact_title)
                .w_full()
                .max_w(px(570.))
                .max_h((height - px(32.)).max(px(1.)))
                .overflow_y_scroll()
                .child(body),
        )
}

#[cfg(test)]
mod tests {
    use super::required_phrase;
    #[test]
    fn confirmation_preserves_the_exact_name() {
        assert_eq!(required_phrase("آزمون Q4.bin"), "آزمون Q4.bin DELETE");
        assert_eq!(required_phrase("file DELETE"), "file DELETE DELETE");
    }
}
