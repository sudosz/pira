use super::{Palette, empty, file_row, heading, label, panel};
use crate::{cleanup_review::FILTERS, workspace::Workspace};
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
            "Read-only. Sizes show file contents, not space you can reclaim.",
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
        return card.child(label("No suggestions in the scanned files.", p.muted));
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
            "{} of file contents · largest first",
            human_bytes(group.bytes)
        ),
        p.text,
    ));
    for &index in &group.rows {
        let c = &plan.candidates[index];
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .py_2()
                .border_b_1()
                .border_color(rgb(p.border))
                .child(file_row(
                    c.path.strip_prefix(&plan.root).unwrap_or(&c.path),
                    "Unverified".into(),
                    c.logical_bytes,
                    p,
                ))
                .child(label(c.reason, p.dim)),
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
