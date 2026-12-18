use super::{
    Palette, chart_button, empty, explorer_name_cell, file_properties, file_row_with_name, heading,
    label, panel, reveal,
};
use crate::{cleanup_review::FILTERS, typography, workspace::Workspace};
use gpui::{Context, Div, FontWeight, Role, Toggled, div, prelude::*, px, rgb};
use pira_core::human_bytes;

pub(super) fn suggestions(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let Some(review) = &this.cleanup else {
        return empty("Choose a folder to look for cleanup suggestions.", p);
    };
    let plan = &review.plan;
    let group = &review.groups[review.selected];
    let mut card = panel(p)
        .child(heading("Cleanup suggestions", p))
        .child(label(
            "Read-only review of recognized build and package artifacts. Browser data is not suggested.",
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
        return card.child(label(
            "No recognized cleanup artifacts in the scanned files.",
            p.muted,
        ));
    }
    card =
        card.child(
            div().flex().flex_wrap().items_center().gap_2().children(
                FILTERS.iter().zip(&review.groups).enumerate().filter_map(
                    |(index, (name, group))| {
                        if group.count == 0 {
                            return None;
                        }
                        let selected = review.selected == index;
                        let title = format!("{name} · {}", group.count);
                        Some(
                            div()
                                .id(("cleanup-filter", index))
                                .role(Role::Button)
                                .aria_label(title.clone())
                                .aria_toggled(if selected {
                                    Toggled::True
                                } else {
                                    Toggled::False
                                })
                                .tab_index(0)
                                .h(px(34.))
                                .flex()
                                .items_center()
                                .px_3()
                                .rounded(px(7.))
                                .border_1()
                                .border_color(rgb(p.border))
                                .bg(rgb(if selected { p.button } else { p.panel }))
                                .text_color(rgb(if selected { p.button_text } else { p.text }))
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .hover(|style| style.opacity(0.85))
                                .focus_visible(move |style| style.border_color(rgb(p.focus)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(review) = &mut this.cleanup {
                                        review.select(index);
                                        cx.notify();
                                    }
                                }))
                                .child(title),
                        )
                    },
                ),
            ),
        );
    card = card.child(label(
        format!(
            "Showing {} of {} · largest first · {} in file contents (not guaranteed recoverable)",
            group.rows.len(),
            group.count,
            human_bytes(group.bytes)
        ),
        p.text,
    ));
    for &index in &group.rows {
        let c = &plan.candidates[index];
        let expanded = review.shown_path == Some(index);
        let relative = c.path.strip_prefix(&plan.root).unwrap_or(&c.path);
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
                .child(label(c.reason, p.dim))
                .when(expanded, |row| {
                    let path = c.path.clone();
                    let details = div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .rounded(px(7.))
                        .border_1()
                        .border_color(rgb(p.border))
                        .bg(rgb(p.bg))
                        .p_2()
                        .child(label(typography::path_label(&path), p.text).whitespace_normal())
                        .when(file_properties::can_copy(&path), |section| {
                            let copy = chart_button(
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
                            .hover(move |s| s.bg(rgb(p.active)))
                            .child(label(
                                if review.copied_path {
                                    "Copied"
                                } else {
                                    "Copy path"
                                },
                                p.text,
                            ));
                            section.child(div().flex().child(copy))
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
