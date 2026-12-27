use super::{
    Palette, chart_button, empty, explorer_name_cell, file_properties, file_row_with_name, heading,
    label, panel, reveal,
};
use crate::{
    cleanup_review::{self, FILTERS, Impact},
    typography,
    workspace::{Page, Workspace},
};
use gpui::{
    ClipboardItem, Context, Div, FontWeight, Role, Toggled, Window, div, prelude::*, px, relative,
    rgb,
};
use pira_core::{human_bytes, plan::CandidateKind};

fn removal_effect(kind: CandidateKind) -> &'static str {
    match kind {
        CandidateKind::Cargo => {
            "Removing this record could make Cargo check or rebuild dependencies."
        }
        CandidateKind::PythonBytecode => {
            "Python may have to compile the module again if its source is available."
        }
        CandidateKind::NpmContent => {
            "npm may need to download this again. Offline installs can lose access to it."
        }
        CandidateKind::VitePrebundle => {
            "Vite may rebundle dependencies. Stop the dev server before review. Pira does not offer removal for these files."
        }
        CandidateKind::RuffCache => {
            "Ruff may need to lint or format-check files again. Stop active checks before review. Pira does not offer removal for these files."
        }
        CandidateKind::PytestCache => {
            "External removal may reset pytest’s remembered test IDs and failed-first or last-failed behavior. Stop active tests before review. Pira does not offer removal for these files."
        }
        CandidateKind::FirefoxHttp | CandidateKind::CacheDirectory => {
            "Pira does not offer a cleanup action for this item."
        }
    }
}

fn select_group(
    this: &mut Workspace,
    index: usize,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if this.page != Page::Cleanup || this.modal_open() || this.cancel.is_some() {
        return;
    }
    if let Some(review) = &mut this.cleanup
        && review
            .groups
            .get(index)
            .is_some_and(|group| group.count > 0)
    {
        review.select(index);
        window.focus(&this.cleanup_group_focus[index], cx);
        cx.notify();
    }
}

pub(super) fn suggestions(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let Some(review) = &this.cleanup else {
        return empty("Choose a folder to look for cleanup suggestions.", p);
    };
    let plan = &review.plan;
    let group = review.active_group();
    let identity = review.summary_identity();
    let feedback = "Summary copied without paths.";
    let mut card = panel(p)
        .child(div().flex().flex_wrap().items_center().justify_between().gap_2()
            .child(heading("Cleanup suggestions", p).id("cleanup-suggestions-heading").role(Role::Heading).aria_label("Cleanup suggestions"))
            .child(chart_button("cleanup-copy-summary", p,
                move |this, _, _, cx| {
                    if this.cancel.is_none()
                        && let Some(summary) = this.cleanup.as_mut().and_then(|review| review.copy_summary_if_current(&identity)) {
                        cx.write_to_clipboard(ClipboardItem::new_string(summary));
                        cx.notify();
                    }
                }, cx)
                .flex_none()
                .aria_label("Copy cleanup summary without paths")
                .aria_description("Copy counts and sizes for all suggestions without file names or paths.")
                .hover(move |style| style.bg(rgb(p.active)))
                .child(label("Copy summary", p.text))))
        .when(review.summary_copied, |card| card.child(label(feedback, p.muted).id("cleanup-summary-feedback").role(Role::Status).aria_label(feedback)))
        .child(label(
            "Review individual files, not entire folders. Nothing is selected or removed. Browser and protected folders are excluded.",
            p.muted,
        ));
    if !plan.scan_complete {
        card = card.child(label(
            "Partial scan. These suggestions only cover files the scan found.",
            p.text,
        ));
    }
    if plan.excluded_directories > 0 {
        card = card.child(label(
            format!("Excluded folders: {}", plan.excluded_directories),
            p.muted,
        ));
    }
    if group.count == 0 {
        return card
            .child(label("No cleanup suggestions in the files found.", p.muted))
            .when(this.cancel.is_none() && !this.picker_open, |card| {
                card.child(super::action(
                    "cleanup-scan-another",
                    "Scan folder",
                    p,
                    false,
                    |this, _, _, cx| this.choose(cx),
                    cx,
                ))
            });
    }
    // One compact, selectable row per existing group. No filesystem reads,
    // actions or candidate approval are introduced by the summary.
    let total = review.groups[0].bytes;
    let rows =
        FILTERS
            .iter()
            .zip(&review.groups)
            .enumerate()
            .filter_map(|(index, (name, group))| {
                if group.count == 0 {
                    return None;
                }
                let selected = review.selected == index;
                let title = format!("{name} · {}", group.count);
                let logical = if group.bytes == u64::MAX {
                    format!("≥ {}", human_bytes(group.bytes))
                } else {
                    human_bytes(group.bytes)
                };
                let (fraction, share) =
                    cleanup_review::group_share(group.bytes, total).unwrap_or((0., "—".into()));
                let byte_count = if group.bytes == u64::MAX {
                    format!("at least {}", group.bytes)
                } else {
                    group.bytes.to_string()
                };
                let share_description = if share == "—" {
                    "Share unavailable.".into()
                } else {
                    format!("{share} of all suggested logical bytes.")
                };
                let description = format!(
                    "{byte_count} logical bytes. {share_description} {} No removal approval.",
                    if selected {
                        "Currently viewing."
                    } else {
                        "Show these matches."
                    },
                );
                let focus = &this.cleanup_group_focus[index];
                let owner = cx.weak_entity();
                let row = div()
                    .id(("cleanup-filter", index))
                    .role(Role::Button)
                    .aria_label(title.clone())
                    .aria_description(description)
                    .aria_toggled(if selected {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .track_focus(focus)
                    .tab_index(0)
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(if selected { p.focus } else { p.border }))
                    .bg(rgb(if selected { p.active } else { p.panel }))
                    .hover(move |style| style.bg(rgb(p.active)))
                    .focus_visible(move |style| style.border_color(rgb(p.focus)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        select_group(this, index, window, cx);
                    }))
                    .on_key_down(cx.listener(
                        move |this, event: &gpui::KeyDownEvent, window, cx| {
                            if event.keystroke.modifiers.number_of_modifiers() == 0
                                && matches!(event.keystroke.key.as_str(), "enter" | "space")
                            {
                                select_group(this, index, window, cx);
                                cx.stop_propagation();
                            }
                        },
                    ))
                    .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, app| {
                        let _ = owner.update(app, |this, cx| select_group(this, index, window, cx));
                    })
                    .child(
                        label(title, p.text)
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .w(px(126.))
                            .flex_none()
                            .truncate(),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .h(px(6.))
                            .rounded(px(3.))
                            .overflow_hidden()
                            .bg(rgb(p.border))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(fraction))
                                    .rounded(px(3.))
                                    .bg(rgb(p.muted)),
                            ),
                    )
                    .child(
                        label(logical, p.text)
                            .font(typography::mono())
                            .font_weight(FontWeight::MEDIUM)
                            .font_features(typography::tabular())
                            .w(px(112.))
                            .flex_none()
                            .text_right(),
                    )
                    .child(
                        label(share, p.muted)
                            .font(typography::mono())
                            .font_features(typography::tabular())
                            .w(px(62.))
                            .flex_none()
                            .text_right(),
                    );
                Some(row)
            });
    if let Some(role) = review.purpose_filter {
        let action = div()
            .id("clear-cleanup-purpose")
            .aria_label("Clear cleanup purpose filter")
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(p.border))
            .px_2()
            .py_1()
            .hover(move |s| s.bg(rgb(p.active)))
            .focus_visible(move |s| s.border_color(rgb(p.focus)))
            .child(label("Clear filter", p.text));
        card = card
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        label(
                            format!("Purpose: {}", crate::storage_purpose::role_name(role)),
                            p.text,
                        )
                        .id("cleanup-purpose-caption")
                        .role(Role::Group)
                        .aria_label(format!(
                            "Purpose: {}",
                            crate::storage_purpose::role_name(role)
                        ))
                        .font_weight(FontWeight::MEDIUM),
                    )
                    .child(super::size_distribution::activate(
                        action,
                        &this.cleanup_purpose_clear_focus,
                        |this, window, cx| {
                            if this.page == Page::Cleanup
                                && !this.modal_open()
                                && this.cancel.is_none()
                                && let Some(review) = &mut this.cleanup
                            {
                                review.clear_purpose();
                                window.focus(&this.cleanup_group_focus[0], cx);
                                cx.notify();
                            }
                        },
                        cx,
                    )),
            )
            .child(label(
                "Showing cleanup suggestions only, not every file in this category.",
                p.muted,
            ));
    } else {
        card = card
            .child(label(
                "Share of all suggested logical bytes · Not a reclaim estimate",
                p.muted,
            ))
            .child(div().flex().flex_col().gap_1().children(rows));
    }
    let viewing = format!(
        "Viewing {} · {} of {} · largest first",
        review
            .purpose_filter
            .map(crate::storage_purpose::role_name)
            .unwrap_or(FILTERS[review.selected]),
        group.rows.len(),
        group.count,
    );
    card = card.child(
        label(viewing.clone(), p.text)
            .id("cleanup-viewing-caption")
            .role(Role::Status)
            .aria_label(viewing)
            .font_weight(FontWeight::MEDIUM),
    );
    for &index in &group.rows {
        let c = &plan.candidates[index];
        let expanded = review.shown_path == Some(index);
        let relative = c.path.strip_prefix(&plan.root).unwrap_or(&c.path);
        let evidence = cleanup_review::candidate_evidence(c);
        let toggle = chart_button(
            ("cleanup-show-path", index),
            p,
            move |this, _, _, cx| {
                if let Some(review) = &mut this.cleanup {
                    review.toggle_path(index);
                    cx.notify();
                }
            },
            cx,
        )
        .flex_none()
        .aria_label(if expanded {
            "Hide full path"
        } else {
            "Show full path"
        })
        .aria_description(format!(
            "{}. Match: {evidence} Unverified for removal.",
            typography::path_label(relative),
        ))
        .aria_expanded(expanded)
        .hover(move |s| s.bg(rgb(p.active)))
        .child(label(
            if expanded { "Hide path" } else { "Show path" },
            p.text,
        ));
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .py_2()
                .border_b_1()
                .border_color(rgb(p.border))
                .child(
                    file_row_with_name(
                        explorer_name_cell(relative, false, p),
                        "Unverified".into(),
                        c.logical_bytes,
                        p,
                    )
                    .border_color(gpui::transparent_black())
                    .child(toggle),
                )
                .child(label(format!("Match: {evidence}"), p.muted).whitespace_normal())
                .when(expanded, |row| {
                    let path = c.path.clone();
                    let description = typography::path_label(relative);
                    let actions = div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .when(file_properties::can_copy(&path), |controls| {
                            let copy_label = if review.copied_path { "Copied" } else { "Copy path" };
                            controls.child(chart_button(
                                ("cleanup-copy-path", index),
                                p,
                                move |this, _, _, cx| {
                                    let current = this.cleanup.as_ref().is_some_and(|review| {
                                        review.shown_path == Some(index)
                                            && review
                                                .plan
                                                .candidates
                                                .get(index)
                                                .is_some_and(|item| item.path == path)
                                    });
                                    if current && file_properties::copy_path(&path, cx) {
                                        if let Some(review) = &mut this.cleanup {
                                            review.copied_path = true;
                                        }
                                        cx.notify();
                                    }
                                },
                                cx,
                            )
                            .flex_none()
                            .aria_label(copy_label)
                            .aria_description(description.clone())
                            .hover(move |s| s.bg(rgb(p.active)))
                            .child(label(copy_label, p.text)))
                        })
                        .when(
                            cfg!(target_os = "linux") && matches!(review.impact, Impact::Idle),
                            |controls| {
                                controls.child(chart_button(
                                    ("cleanup-space-use", index),
                                    p,
                                    move |this, _, _, cx| cleanup_review::inspect_impact(this, index, cx),
                                    cx,
                                )
                                .flex_none()
                                .aria_label("Check disk space")
                                .aria_description(description)
                                .hover(move |style| style.bg(rgb(p.active)))
                                .child(label("Check disk space", p.text)))
                            },
                        );
                    let details = div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .rounded(px(7.))
                        .border_1()
                        .border_color(rgb(p.border))
                        .bg(rgb(p.bg))
                        .p_2()
                        .child(actions)
                        .child(label(typography::path_label(&c.path), p.text).whitespace_normal())
                        .child(label(c.reason, p.muted).whitespace_normal())
                        .child(label(removal_effect(c.kind), p.muted).whitespace_normal())
                        .when(cfg!(target_os = "linux"), |section| match review.impact {
                            Impact::Idle => section,
                            Impact::Loading => section.child(label("Reading file metadata…", p.muted)),
                            Impact::Finished(None) => section.child(label("Current allocation unavailable. The scan size is not a reclaim estimate.", p.muted)),
                            Impact::Finished(Some(sample)) => section
                                .child(label(format!("At this path now: {} logical · {} allocated by the filesystem",
                                    human_bytes(sample.logical_bytes), human_bytes(sample.allocated_bytes)), p.text))
                                .when(sample.hard_links > 1, |section| section.child(label(
                                    format!("This file has {} names. Removing one does not remove its data.", sample.hard_links), p.muted)))
                                .child(label("Allocated bytes are not guaranteed free space. Moving to Trash on the same volume retains the data.", p.muted)),
                        });
                    row.child(reveal(
                        details,
                        ("cleanup-path-details", review.path_epoch),
                        this.motion && !cx.reduce_motion(),
                        120,
                        0.0,
                    ))
                }),
        );
    }
    if group.count > group.rows.len() {
        card = card.child(label(
            format!(
                "Showing the largest {} of {}. The CLI lists every suggestion.",
                group.rows.len(),
                group.count
            ),
            p.dim,
        ));
    }
    card
}
