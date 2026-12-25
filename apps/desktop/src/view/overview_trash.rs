use super::{Palette, heading, label, panel};
use crate::{typography, workspace::Workspace};
use gpui::{Context, FocusHandle, IntoElement, Pixels, Role, Window, div, prelude::*, px, rgb};
use pira_core::{duplicate, home_trash, human_bytes};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
pub(crate) struct OverviewTrash {
    state: State,
    generation: u64,
    focus_before: Option<FocusHandle>,
    duplicate_keeper: Option<PathBuf>,
    duplicate_review_cancel: Option<Arc<AtomicBool>>,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Reviewing(PathBuf),
    Ready(TrashReview),
    Committing(PathBuf),
    Rejected(String),
    Trashed(PathBuf),
    CheckTrash {
        item: PathBuf,
        reason: &'static str,
    },
}

enum TrashReview {
    File(home_trash::Review),
    Duplicate(duplicate::DuplicateTrashReview),
}

impl TrashReview {
    fn path(&self) -> &std::path::Path {
        match self {
            Self::File(review) => review.path(),
            Self::Duplicate(review) => review.path(),
        }
    }

    fn logical_bytes(&self) -> u64 {
        match self {
            Self::File(review) => review.logical_bytes(),
            Self::Duplicate(review) => review.logical_bytes(),
        }
    }

    fn apply(&self) -> std::io::Result<home_trash::Outcome> {
        match self {
            Self::File(review) => home_trash::apply(review, review.confirmation_token()),
            Self::Duplicate(review) => duplicate::apply_trash(review, review.confirmation_token()),
        }
    }
}

impl OverviewTrash {
    pub(crate) fn duplicate_review_pending(&self) -> bool {
        self.duplicate_review_cancel.is_some()
    }

    pub fn open(&self) -> bool {
        !matches!(self.state, State::Idle)
    }

    pub fn committing(&self) -> bool {
        matches!(self.state, State::Committing(_))
    }

    pub fn ready(&self) -> bool {
        matches!(self.state, State::Ready(_))
    }

    pub fn dismiss(
        &mut self,
        window: &mut Window,
        focus: &FocusHandle,
        cx: &mut Context<Workspace>,
    ) {
        if self.committing() {
            return;
        }
        if let Some(cancel) = &self.duplicate_review_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        self.generation = self.generation.wrapping_add(1);
        self.state = State::Idle;
        self.duplicate_keeper = None;
        window.focus(self.focus_before.take().as_ref().unwrap_or(focus), cx);
        cx.notify();
    }

    pub fn reset_for_scan(&mut self) {
        if !self.committing() {
            if let Some(cancel) = &self.duplicate_review_cancel {
                cancel.store(true, Ordering::Relaxed);
            }
            self.generation = self.generation.wrapping_add(1);
            self.state = State::Idle;
            self.focus_before = None;
            self.duplicate_keeper = None;
        }
    }
}

pub(super) fn stage(
    this: &mut Workspace,
    path: PathBuf,
    indexed_size: u64,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if !super::overview_files::can_review_file_action(this)
        || this.overview_trash.open()
        || this.overview_delete.open()
        || !this
            .largest_file_menu
            .as_ref()
            .is_some_and(|(selected, _)| selected == &path)
    {
        return;
    }
    let flow = &mut this.overview_trash;
    flow.focus_before = this.largest_file_menu.take().and_then(|(_, focus)| focus);
    flow.duplicate_keeper = None;
    flow.generation = flow.generation.wrapping_add(1);
    let generation = flow.generation;
    flow.state = State::Reviewing(path.clone());
    window.focus(&this.overview_trash_cancel_focus, cx);
    let work = cx.background_spawn(async move { home_trash::review(&path) });
    cx.spawn(async move |weak, cx| {
        let result = work.await;
        let _ = weak.update(cx, |this, cx| {
            let flow = &mut this.overview_trash;
            if flow.generation != generation || !matches!(flow.state, State::Reviewing(_)) {
                return;
            }
            flow.state = match result {
                Ok(review) if review.logical_bytes() == indexed_size => {
                    State::Ready(TrashReview::File(review))
                }
                Ok(_) => State::Rejected(
                    "No file moved: its size changed since the scan. Close this review and rescan."
                        .into(),
                ),
                Err(error) => State::Rejected(super::overview_files::file_review_error(&error)),
            };
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

pub(super) fn stage_duplicate(
    this: &mut Workspace,
    group: usize,
    index: usize,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(crate::duplicate_review::DuplicateTrashRequest {
        root,
        keeper,
        candidate,
        hash,
        bytes: indexed_size,
    }) = this.duplicate_trash_request(group, index)
    else {
        return;
    };
    let flow = &mut this.overview_trash;
    flow.focus_before = Some(this.duplicate_review.focus.clone());
    flow.duplicate_keeper = Some(root.join(&keeper));
    flow.generation = flow.generation.wrapping_add(1);
    let generation = flow.generation;
    flow.state = State::Reviewing(root.join(&candidate));
    window.focus(&this.overview_trash_cancel_focus, cx);
    let cancel = Arc::new(AtomicBool::new(false));
    flow.duplicate_review_cancel = Some(cancel.clone());
    let work_cancel = cancel.clone();
    let work = cx.background_spawn(async move {
        duplicate::review_trash(&root, &keeper, &candidate, &hash, &work_cancel)
    });
    cx.spawn(async move |weak, cx| {
        let result = work.await;
        let _ = weak.update(cx, |this, cx| {
            let flow = &mut this.overview_trash;
            if flow
                .duplicate_review_cancel
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, &cancel))
            {
                flow.duplicate_review_cancel = None;
                cx.notify();
            }
            if flow.generation != generation || !matches!(flow.state, State::Reviewing(_)) {
                return;
            }
            flow.state = match result {
                Ok(review) if review.logical_bytes() == indexed_size => {
                    State::Ready(TrashReview::Duplicate(review))
                }
                Ok(_) => State::Rejected(
                    "No file moved: its size changed since the scan. Rescan and review again."
                        .into(),
                ),
                Err(error) => State::Rejected(super::overview_files::file_review_error(&error)),
            };
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn confirm(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let duplicate = this.overview_trash.duplicate_keeper.is_some();
    if if duplicate {
        this.page != crate::workspace::Page::Duplicates
            || this.cancel.is_some()
            || this.picker_open
            || this.duplicate_review.working()
    } else {
        !super::overview_files::can_review_file_action(this)
    } {
        return;
    }
    let flow = &mut this.overview_trash;
    if !flow.ready() {
        return;
    }
    let State::Ready(review) = std::mem::take(&mut flow.state) else {
        return;
    };
    let moved_path = review.path().to_path_buf();
    flow.state = State::Committing(moved_path.clone());
    let generation = flow.generation;
    let work = cx.background_spawn(async move { review.apply() });
    window.focus(&this.overview_trash_cancel_focus, cx);
    cx.spawn(async move |weak, cx| {
        let result = work.await;
        let _ = weak.update(cx, |this, cx| {
            let flow = &mut this.overview_trash;
            if flow.generation != generation || !flow.committing() {
                return;
            }
            flow.state = match result {
                Ok(home_trash::Outcome::Trashed { item }) => State::Trashed(item),
                Ok(home_trash::Outcome::NeedsAttention { item, reason }) => {
                    State::CheckTrash { item, reason }
                }
                Err(error) => State::Rejected(super::overview_files::file_review_error(&error)),
            };
            if duplicate && matches!(flow.state, State::Trashed(_) | State::CheckTrash { .. }) {
                // Remove only the confirmed path; keep other matching groups.
                // If the result is uncertain, discard results instead of
                // inviting retry from a possibly stale path or group identity.
                if matches!(flow.state, State::Trashed(_)) {
                    if let Some(data) = this.duplicates.as_mut() {
                        let mut removed = false;
                        data.groups.retain_mut(|group| {
                            group.paths.retain(|path| {
                                let same = path == &moved_path;
                                removed |= same;
                                !same
                            });
                            group.paths.len() >= 2
                        });
                        if !removed {
                            this.duplicates = None;
                        }
                    }
                } else {
                    this.duplicates = None;
                }
                this.duplicate_offsets.clear();
                if let Some(data) = &this.duplicates {
                    this.duplicate_offsets.push(0);
                    for group in &data.groups {
                        let next = this.duplicate_offsets.last().copied().unwrap_or(0)
                            + 1
                            + group.paths.len();
                        this.duplicate_offsets.push(next);
                    }
                }
                this.duplicate_review.reset();
                this.duplicate_message = Some("Rescan to refresh the indexed totals.".into());
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

pub(super) fn dialog(
    this: &Workspace,
    viewport_height: Pixels,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let flow = &this.overview_trash;
    let mut body = panel(p).shadow_lg().w_full();
    let (title, description, path) = match &flow.state {
        State::Idle => ("Move to Trash", String::new(), None),
        State::Reviewing(path) => (
            "Review move to Trash",
            "Checking this file. Nothing has moved.".into(),
            Some(path.as_path()),
        ),
        State::Ready(review) => (
            "Move to Trash?",
            format!(
                "{} logical · Restore this file from your system Trash. Moving it to Trash does not free disk space.",
                human_bytes(review.logical_bytes())
            ),
            Some(review.path()),
        ),
        State::Committing(path) => (
            "Moving to Trash",
            "Finishing one file. Leave Trash untouched until this check completes.".into(),
            Some(path.as_path()),
        ),
        State::Rejected(problem) => ("Could not move file to Trash", problem.clone(), None),
        State::Trashed(item) => (
            "Moved to Trash",
            "Restore from your system Trash if needed. Rescan to update the indexed totals.".into(),
            Some(item.as_path()),
        ),
        State::CheckTrash { item, reason } => (
            "Check Trash before trying again",
            (*reason).to_owned(),
            Some(item.as_path()),
        ),
    };
    let (visible_title, exact_title) = if let State::Ready(review) = &flow.state {
        let (short, exact) = super::overview_files::reviewed_file_subject(review.path());
        (
            format!("Move “{short}” to Trash?"),
            format!("Move “{exact}” to Trash?"),
        )
    } else {
        (title.to_owned(), title.to_owned())
    };
    body = body
        .child(if matches!(flow.state, State::Trashed(_)) {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(super::motion::removal_receipt(
                    "trash-removal-receipt",
                    flow.generation,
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
        .child(label(description, p.muted))
        .when(
            matches!(flow.state, State::Reviewing(_) | State::Committing(_)),
            |card| {
                card.child(super::operation_progress::unknown(
                    "trash-operation-progress",
                    title,
                    p,
                    this.motion && !cx.reduce_motion(),
                ))
            },
        );
    if let Some(path) = path {
        let value = typography::path_label(path);
        body = body.child(
            div()
                .id("overview-trash-path")
                .role(Role::Group)
                .aria_label(format!("File path: {value}"))
                .overflow_x_scroll()
                .pb_1()
                .child(label(value, p.text).flex_none()),
        );
    }
    if let Some(keeper) = &flow.duplicate_keeper {
        let value = typography::path_label(keeper);
        body = body
            .child(label("Keep this copy", p.muted))
            .child(
                div()
                    .id("duplicate-trash-keeper-path")
                    .role(Role::Group)
                    .aria_label(format!("Keep this copy: {value}"))
                    .overflow_x_scroll()
                    .pb_1()
                    .child(label(value, p.text).flex_none()),
            )
            .child(label(
                "The selected copy and keeper are byte-checked again immediately before the move. Matching bytes do not establish independent backups. Never remove a backup or reference copy.",
                p.muted,
            ));
    }
    if !flow.committing() {
        let cancel_text = if matches!(flow.state, State::Reviewing(_) | State::Ready(_)) {
            "Cancel"
        } else {
            "Close"
        };
        let focus = this.overview_trash_cancel_focus.clone();
        let confirm_focus = this.overview_trash_confirm_focus.clone();
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .flex_wrap()
                .child(dialog_button(
                    "overview-trash-cancel",
                    cancel_text,
                    p,
                    false,
                    &focus,
                    |this, _, window, cx| this.overview_trash.dismiss(window, &this.focus, cx),
                    cx,
                ))
                .when(flow.ready(), |buttons| {
                    buttons.child(dialog_button(
                        "overview-trash-apply",
                        "Move to Trash",
                        p,
                        true,
                        &confirm_focus,
                        |this, _, window, cx| confirm(this, window, cx),
                        cx,
                    ))
                }),
        );
    }
    div()
        .id("overview-trash-layer")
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
                .id("overview-trash-dialog")
                .role(Role::Dialog)
                .aria_label(exact_title)
                .w_full()
                .max_w(px(570.))
                .max_h((viewport_height - px(32.)).max(px(1.)))
                .overflow_y_scroll()
                .child(body),
        )
}

pub(super) fn dialog_button(
    id: &'static str,
    text: &'static str,
    p: Palette,
    primary: bool,
    focus: &FocusHandle,
    handler: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    // Reserve the danger accent for the irreversible confirmation, not for opening a review.
    let irreversible = id == "overview-delete-final";
    let background = if irreversible {
        0x9b3932
    } else if primary {
        p.button
    } else {
        p.active
    };
    let foreground = if irreversible {
        0xffffff
    } else if primary {
        p.button_text
    } else {
        p.text
    };
    div()
        .id(id)
        .track_focus(focus)
        .tab_index(0)
        .role(Role::Button)
        .aria_label(text)
        .px_4()
        .py_2()
        .rounded(px(7.))
        .border_1()
        .border_color(rgb(p.border))
        .text_size(px(13.))
        .bg(rgb(background))
        .text_color(rgb(foreground))
        .focus_visible(move |style| style.border_color(rgb(p.focus)))
        .hover(|style| style.opacity(0.87))
        .cursor_pointer()
        .on_click(cx.listener(handler))
        .child(text)
}
