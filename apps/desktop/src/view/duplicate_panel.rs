//! Linux duplicate candidates and an explicitly selected live byte review.
use super::{FullPathTip, Palette, caption, empty, heading, label, panel};
use crate::{
    duplicate_review::{
        FILES_PER_PAGE, GROUPS_PER_PAGE, MAX_CANDIDATES, Outcome, Selection, eligible,
        relative_path,
    },
    typography,
    workspace::Workspace,
};
use gpui::{
    ClipboardItem, Context, Div, ElementId, FontWeight, Role, Stateful, Toggled, Window, div,
    prelude::*, px, rgb, transparent_black,
};
use pira_core::{duplicate::Group, human_bytes};
use std::path::Path;

fn control(
    id: impl Into<ElementId>,
    text: impl Into<gpui::SharedString>,
    name: impl Into<gpui::SharedString>,
    p: Palette,
    active: bool,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .when(!enabled, |button| button.aria_description("Unavailable"))
        .flex_none()
        .h(px(34.))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .border_1()
        .border_color(if enabled {
            transparent_black()
        } else {
            gpui::Hsla::from(rgb(p.border))
        })
        .bg(rgb(if active {
            p.button
        } else if enabled {
            p.active
        } else {
            p.panel
        }))
        .text_color(rgb(if active {
            p.button_text
        } else if enabled {
            p.text
        } else {
            p.muted
        }))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .when(enabled, |button| {
            button
                .tab_index(0)
                .cursor_pointer()
                .hover(|style| style.opacity(0.84))
                .focus_visible(move |style| style.border_color(rgb(p.focus)))
        })
        .child(text.into())
}

fn inline() -> Div {
    div().flex().flex_wrap().items_center().gap_2()
}

fn full_path(path: &Path, p: Palette) -> Stateful<Div> {
    let value = typography::path_label(path);
    label(value.clone(), p.text)
        .id("review-path")
        .max_w_full()
        .truncate()
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: value.clone(),
                palette: p,
            })
            .into()
        })
}

fn pager(
    page: usize,
    count: usize,
    per_page: usize,
    files: bool,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    let pages = count.div_ceil(per_page).max(1);
    let noun = if files { "files" } else { "groups" };
    let mut row = inline();
    if pages > 1 {
        row = row
            .child(
                control(
                    "review-prev",
                    "Previous",
                    format!("Previous {noun}"),
                    p,
                    false,
                    page > 0,
                )
                .when(page > 0, |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        change_page(this, files, page - 1, page == 1, window, cx)
                    }))
                }),
            )
            .child(
                control(
                    "review-next",
                    "Next",
                    format!("Next {noun}"),
                    p,
                    false,
                    page + 1 < pages,
                )
                .when(page + 1 < pages, |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        change_page(this, files, page + 1, page + 2 == pages, window, cx)
                    }))
                }),
            );
    }
    row.child(label(format!("Page {} of {pages}", page + 1), p.muted))
}

fn change_page(
    this: &mut Workspace,
    files: bool,
    page: usize,
    edge: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if files {
        if let Some(selection) = &mut this.duplicate_review.selection {
            selection.file_page = page;
        }
    } else {
        this.duplicate_review.group_page = page;
    }
    if edge {
        window.focus(&this.duplicate_review.focus, cx);
    }
    cx.notify();
}

fn group_list(
    this: &Workspace,
    groups: &[Group],
    root: &Path,
    partial: bool,
    p: Palette,
    cx: &mut Context<Workspace>,
) -> Div {
    let report = if partial {
        "Partial candidate search"
    } else {
        "Possible duplicates"
    };
    let mut result = panel(p)
        .child(
            heading(format!("{report} · {}", groups.len()), p)
                .id("duplicate-candidate-heading")
                .track_focus(&this.duplicate_review.focus)
                .tab_stop(false),
        )
        .child(label(
            if partial {
                "Some files could not be checked. These results do not rule out other duplicates."
            } else {
                "Fingerprints suggest matches. Open a group to choose exactly what to check."
            },
            p.muted,
        ));
    if groups.is_empty() {
        return result.child(label("No matches among the files checked.", p.text));
    }
    let page = this.duplicate_review.group_page;
    result = result.child(pager(page, groups.len(), GROUPS_PER_PAGE, false, p, cx));
    for (index, group) in groups
        .iter()
        .enumerate()
        .skip(page * GROUPS_PER_PAGE)
        .take(GROUPS_PER_PAGE)
    {
        let display = index + 1;
        let sample = relative_path(root, &group.paths[0]).unwrap_or(&group.paths[0]);
        result = result.child(
            div()
                .id(("candidate-group", index))
                .flex()
                .items_center()
                .gap_3()
                .py_2()
                .border_t_1()
                .border_color(rgb(p.border))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(label(
                            format!(
                                "Group {display:02} · {} paths · {} each",
                                group.paths.len(),
                                human_bytes(group.bytes_per_file)
                            ),
                            p.muted,
                        ))
                        .child(full_path(sample, p)),
                )
                .child(
                    control(
                        ("open-duplicate-group", index),
                        "Open group",
                        format!("Open candidate group {display}"),
                        p,
                        false,
                        true,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.open_duplicate_group(index, cx) {
                            window.focus(&this.duplicate_review.focus, cx);
                        }
                    })),
                ),
        );
    }
    result
}

fn file_row(
    this: &Workspace,
    group: &Group,
    selection: &Selection,
    root: &Path,
    index: usize,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let path = &group.paths[index];
    let relative = relative_path(root, path);
    let path = relative.unwrap_or(path);
    let keep = selection.keeper == Some(index);
    let selected = selection.candidates.contains(&index);
    let editable = relative.is_some() && eligible(group) && !this.duplicate_review.working();
    let candidate_enabled = editable
        && selection.keeper.is_some()
        && !keep
        && (selected || selection.candidates.len() < MAX_CANDIDATES);
    let group_index = selection.group;
    let keep_name = if keep { "File to keep" } else { "Keep file" };
    let candidate_name = if selected { "Selected" } else { "Check copy" };
    let safe = typography::path_label(path);
    let mut controls = inline();
    if let Some(raw) = path.to_str() {
        let value = raw.to_owned();
        controls = controls.child(
            control(
                ("review-copy-path", index),
                "Copy path",
                format!("Copy path: {safe}"),
                p,
                false,
                true,
            )
            .w(px(86.))
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(value.clone()))
            }),
        );
    }
    if eligible(group) && relative.is_some() {
        controls = controls
            .child(
                control(
                    ("review-keeper", index),
                    keep_name,
                    format!("{keep_name}: {safe}"),
                    p,
                    false,
                    editable,
                )
                .w(px(88.))
                .when(keep, |button| button.border_color(rgb(p.dim)))
                .role(Role::Button)
                .aria_toggled(if keep { Toggled::True } else { Toggled::False })
                .when(editable, |button| {
                    button.on_click(cx.listener(move |this, _, _, cx| {
                        this.select_duplicate_file(group_index, index, true, cx)
                    }))
                }),
            )
            .child(
                control(
                    ("review-candidate", index),
                    candidate_name,
                    format!(
                        "{}: {safe}",
                        if selected {
                            "Remove from check"
                        } else {
                            "Check copy"
                        }
                    ),
                    p,
                    false,
                    candidate_enabled,
                )
                .w(px(103.))
                .when(selected, |button| button.border_color(rgb(p.dim)))
                .role(Role::CheckBox)
                .aria_toggled(if selected {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .when(candidate_enabled, |button| {
                    button.on_click(cx.listener(move |this, _, _, cx| {
                        this.select_duplicate_file(group_index, index, false, cx)
                    }))
                }),
            );
    }
    let protected = pira_core::duplicate::protected_trash_candidate(&group.paths[index]);
    if !keep && eligible(group) && relative.is_some() {
        let enabled = this.duplicate_trash_request(group_index, index).is_some();
        controls = controls.child(
            control(
                ("duplicate-trash", index),
                if protected {
                    "Protected"
                } else {
                    "Move to Trash"
                },
                if protected {
                    format!("Protected path: {safe}")
                } else {
                    format!("Move to Trash: {safe}")
                },
                p,
                false,
                enabled,
            )
            .when(enabled, |button| {
                button.on_click(cx.listener(move |this, _, window, cx| {
                    super::overview_trash::stage_duplicate(this, group_index, index, window, cx);
                }))
            }),
        );
    }
    div()
        .id(("review-file", index))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .py_2()
        .border_t_1()
        .border_color(rgb(p.border))
        .child(
            div()
                .flex_1()
                .min_w(px(160.))
                .max_w_full()
                .child(full_path(path, p)),
        )
        .child(controls)
}

fn outcome(result: &Outcome, p: Palette, cx: &Context<Workspace>) -> impl IntoElement {
    let (title, detail) = match result {
        Outcome::Verified(_) => (
            "Selected files match",
            "These files matched the original fingerprint and keeper at check time. Nothing was changed or approved for removal.",
        ),
        Outcome::Changed => (
            "Not verified · files changed",
            "A selected path is missing or no longer matches. Compare file content again before relying on this group.",
        ),
        Outcome::Unsupported => (
            "Not verified · unsupported",
            "This environment cannot safely review the selected files.",
        ),
        Outcome::Unavailable => (
            "Not verified · could not open the selection safely",
            "Check that the files are yours, on a supported local Linux filesystem, and are not links or across a mount.",
        ),
        Outcome::Cancelled => (
            "Check cancelled",
            "No match was verified for this selection.",
        ),
    };
    let mut card = div()
        .id("duplicate-review-result")
        .role(Role::Status)
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .border_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.bg))
        .rounded(px(7.))
        .child(label(title, p.text).font_weight(FontWeight::SEMIBOLD))
        .child(label(detail, p.muted));
    if let Outcome::Verified(report) = result {
        card = card.child(label(
            format!(
                "{} checked against keeper · {} each",
                report.byte_equal_to_keeper.len(),
                human_bytes(report.bytes_per_file)
            ),
            p.text,
        ));
        card = card.child(
            inline().child(
                control(
                    "duplicate-copy-result",
                    "Copy check result",
                    "Copy point-in-time duplicate check as JSON, including paths",
                    p,
                    false,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(value) = this
                        .duplicate_review
                        .outcome
                        .as_ref()
                        .and_then(Outcome::copyable_report)
                    else {
                        return;
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(value));
                    this.message = "Duplicate check copied, including checked paths.".into();
                    cx.notify();
                })),
            ),
        );
    }
    card
}

fn active_group(
    this: &Workspace,
    group: &Group,
    selection: &Selection,
    root: &Path,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    let state = &this.duplicate_review;
    let allowed = eligible(group);
    let keep = selection
        .keeper
        .and_then(|id| group.paths.get(id))
        .and_then(|path| relative_path(root, path));
    let candidates = selection.candidates.len();
    let can_start = allowed
        && keep.is_some()
        && candidates > 0
        && !state.working()
        && this.cancel.is_none()
        && !this.picker_open;
    let mut card = panel(p)
        .child(
            inline()
                .child(
                    control(
                        "duplicate-all-groups",
                        "All groups",
                        "Return to all candidate groups",
                        p,
                        false,
                        true,
                    )
                    .track_focus(&state.focus)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.duplicate_review.dismiss();
                        window.focus(&this.duplicate_review.focus, cx);
                        cx.notify();
                    })),
                )
                .child(heading(format!("Group {:02}", selection.group + 1), p))
                .child(label(
                    format!(
                        "{} paths · {} each",
                        group.paths.len(),
                        human_bytes(group.bytes_per_file)
                    ),
                    p.muted,
                )),
        )
        .child(label(
            "Paths below are relative to this scanned folder:",
            p.muted,
        ))
        .child(div().id("duplicate-root-path").child(full_path(root, p)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(caption("ORIGINAL BLAKE3 FINGERPRINT", p))
                .child(
                    label(group.hash.clone(), p.muted)
                        .text_size(px(11.))
                        .font(typography::mono())
                        .font_features(typography::tabular()),
                ),
        );
    if let Some(result) = &state.outcome {
        card = card.child(outcome(result, p, cx));
    }
    if !allowed {
        card = card.child(label("Candidate list only. Live byte checks require non-empty files no larger than 128 MiB each.", p.muted));
    } else {
        card = card.child(label("Choose a keeper first. Move one other copy to Trash, or add 1–7 candidates to a read-only byte check. Protected paths cannot be moved here.", p.muted));
        let mut summary = div()
            .id("review-summary")
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .border_1()
            .rounded(px(7.))
            .border_color(rgb(p.border));
        if let Some(keeper) = keep {
            summary = summary.child(
                div()
                    .id("summary-keeper")
                    .child(label("Keeper", p.muted))
                    .child(full_path(keeper, p)),
            );
        } else {
            summary = summary.child(label("No keeper chosen", p.muted));
        }
        if candidates == 0 {
            summary = summary.child(label("No candidates selected", p.muted));
        } else {
            summary = summary.child(label(
                format!("{candidates} of {MAX_CANDIDATES} candidates selected"),
                p.muted,
            ));
            for &index in &selection.candidates {
                if let Some(path) = group
                    .paths
                    .get(index)
                    .and_then(|path| relative_path(root, path))
                {
                    summary = summary.child(
                        div()
                            .id(("summary-candidate", index))
                            .child(full_path(path, p)),
                    );
                }
            }
        }
        let actions = if state.working() {
            if state.cancelling() {
                inline().child(label("Finishing cancellation…", p.muted))
            } else {
                inline()
                    .child(label("Checking selected bytes…", p.muted))
                    .child(
                        control(
                            "review-cancel",
                            "Cancel check",
                            "Cancel duplicate byte check",
                            p,
                            false,
                            true,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.cancel_duplicate_review(cx);
                            window.focus(&this.duplicate_review.focus, cx);
                        })),
                    )
            }
        } else {
            inline().child(
                control(
                    "start-duplicate-review",
                    "Check selected bytes",
                    "Check selected files against keeper",
                    p,
                    can_start,
                    can_start,
                )
                .when(can_start, |button| {
                    button.on_click(cx.listener(|this, _, window, cx| {
                        if this.start_duplicate_review(cx) {
                            window.focus(&this.duplicate_review.focus, cx);
                        }
                    }))
                }),
            )
        };
        let addable = selection.addable_on_page(root, group).len();
        let selects = inline()
            .when(addable > 0 && !state.working(), |bar| {
                bar.child(
                    control(
                        "duplicate-add-page",
                        format!("Add {addable} from this page"),
                        format!("Add {addable} eligible files from this page to the byte check"),
                        p,
                        false,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.add_duplicate_page(cx))),
                )
            })
            .when(candidates > 0 && !state.working(), |bar| {
                bar.child(
                    control(
                        "duplicate-clear-candidates",
                        "Clear candidates",
                        "Clear candidates without changing the keeper",
                        p,
                        false,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.clear_duplicate_candidates(cx))),
                )
            });
        card = card
            .child(actions)
            .when(state.working(), |card| {
                card.child(super::operation_progress::unknown(
                    "duplicate-byte-check-progress",
                    "Checking selected duplicate bytes",
                    p,
                    this.motion && !cx.reduce_motion() && !state.cancelling(),
                ))
            })
            .child(selects)
            .child(summary);
    }
    let page = selection.file_page;
    card = card.child(pager(page, group.paths.len(), FILES_PER_PAGE, true, p, cx));
    for index in page * FILES_PER_PAGE..((page + 1) * FILES_PER_PAGE).min(group.paths.len()) {
        card = card.child(file_row(this, group, selection, root, index, p, cx));
    }
    card
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &mut Context<Workspace>) -> Option<Div> {
    let data = this.duplicates.as_ref()?;
    let scan = this.scan.as_ref()?;
    if data.cancelled {
        return Some(empty("Search cancelled. No partial results shown.", p));
    }
    if let Some(selection) = &this.duplicate_review.selection
        && let Some(group) = data.groups.get(selection.group)
    {
        return Some(active_group(this, group, selection, &scan.root, p, cx));
    }
    Some(group_list(
        this,
        &data.groups,
        &scan.root,
        !data.scan_complete || !data.errors.is_empty(),
        p,
        cx,
    ))
}
