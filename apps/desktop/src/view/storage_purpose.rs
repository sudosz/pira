use super::{Palette, heading, label, panel, sidebar_icon};
use crate::workspace::{Page, Workspace};
use crate::{
    storage_purpose::{PurposeState, ScopeOrigin, role_name, share_label},
    typography,
};
use gpui::{Context, Div, FontWeight, Role, Window, div, prelude::*, px, relative, rgb};
use pira_core::human_bytes;
use pira_core::storage_roles::StorageRole;

fn open_unclassified(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if this.page != Page::Overview || this.modal_open() || this.unclassified_membership().is_none()
    {
        return;
    }
    this.navigate_page(Page::Files, window, cx);
    if this.page == Page::Files {
        this.apply_unclassified_filter(window, cx);
    }
}

fn open_cleanup(
    this: &mut Workspace,
    role: StorageRole,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if this.page != Page::Overview
        || this.modal_open()
        || this.cancel.is_some()
        || !this
            .cleanup
            .as_ref()
            .is_some_and(|review| review.purpose_count(role) > 0)
    {
        return;
    }
    this.navigate_page(Page::Cleanup, window, cx);
    if this.page == Page::Cleanup
        && let Some(review) = &mut this.cleanup
        && review.select_purpose(role)
    {
        window.focus(&this.cleanup_purpose_clear_focus, cx);
        cx.notify();
    }
}

pub(super) fn active_filter(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let clear = div()
        .id("clear-file-unclassified")
        .aria_label("Clear purpose filter: Other / unclassified")
        .flex()
        .items_center()
        .rounded(px(6.))
        .px_2()
        .py_1()
        .border_1()
        .border_color(rgb(p.border))
        .hover(move |s| s.bg(rgb(p.active)))
        .focus_visible(move |s| s.border_color(rgb(p.focus)))
        .child(label("×", p.text));
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(label("Purpose: Other / unclassified", p.text).font_weight(FontWeight::MEDIUM))
        .child(super::size_distribution::activate(
            clear,
            &this.unclassified_clear_focus,
            |this, window, cx| this.clear_unclassified_filter(window, cx),
            cx,
        ))
}

pub(super) fn render(this: &Workspace, p: Palette, compact: bool, cx: &Context<Workspace>) -> Div {
    let title = || {
        heading("Space by purpose", p)
            .id("storage-purpose-heading")
            .role(Role::Heading)
            .aria_label("Space by purpose")
    };
    let block = panel(p);
    let summary = match this.storage_purpose.as_ref() {
        Some(PurposeState::Ready(summary)) => summary,
        Some(PurposeState::Stopped) => {
            return block.child(title()).child(label(
                "Purpose breakdown was not calculated for this stopped scan. Rescan to calculate it.",
                p.muted,
            ));
        }
        _ => {
            return block.child(title()).child(label(
                "Purpose breakdown unavailable for this inventory. Other scan results are unchanged.",
                p.muted,
            ));
        }
    };
    let mut rows = div().flex().flex_col().gap_1();
    let subtitle = label(
        "Grouped by location and file-use hints, not file formats or verified ownership.",
        p.dim,
    );
    for (index, row) in summary.rows.iter().enumerate() {
        let opens_files = row.role == StorageRole::Other && row.total.files > 0;
        let role = row.role;
        let suggestions = this
            .cleanup
            .as_ref()
            .map_or(0, |review| review.purpose_count(role));
        let opens_cleanup = suggestions > 0 && this.cancel.is_none();
        let share = share_label(row.share);
        let size = format!(
            "{}{}",
            if row.total.saturated { "≥ " } else { "" },
            human_bytes(row.total.logical_bytes)
        );
        let description = format!(
            "{}{} logical bytes across {} indexed files. {}.",
            if row.total.saturated { "At least " } else { "" },
            row.total.logical_bytes,
            row.total.files,
            row.share
                .map(|_| format!("{share} of indexed logical size"))
                .unwrap_or_else(|| "Share unavailable".into())
        );
        let rendered_row = div()
            .id(("storage-purpose-row", index))
            .role(Role::Group)
            .aria_label(role_name(row.role))
            .aria_description(if opens_files {
                format!("{description} Open the indexed files with no matching purpose.")
            } else if opens_cleanup {
                format!("{description} Review {suggestions} existing cleanup suggestions. Nothing selected or removed.")
            } else {
                description
            })
            .h(px(42.))
            .flex()
            .items_center()
            .gap_3()
            .rounded(px(6.))
            .border_1()
            .border_color(gpui::transparent_black())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .when(compact, |el| el.flex_1())
                    .when(!compact, |el| el.w(px(216.)).flex_none())
                    .child(
                        div()
                            .size(px(28.))
                            .flex_none()
                            .rounded(px(7.))
                            .bg(rgb(p.active))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(sidebar_icon::purpose(row.role, p.muted)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                label(
                                    if opens_files || opens_cleanup {
                                        format!("{} ›", role_name(row.role))
                                    } else {
                                        role_name(row.role).to_owned()
                                    },
                                    p.text,
                                )
                                .font_weight(FontWeight::MEDIUM),
                            )
                            .child(
                                label(
                                    if opens_cleanup {
                                        format!("Review {suggestions} suggestions · {} {}", row.total.files, if row.total.files == 1 { "file" } else { "files" })
                                    } else if opens_files {
                                        format!("Browse {} {}", row.total.files, if row.total.files == 1 { "file" } else { "files" })
                                    } else {
                                        format!("{} {}", row.total.files, if row.total.files == 1 { "file" } else { "files" })
                                    },
                                    p.dim,
                                )
                                .text_size(px(11.))
                                .line_height(px(14.)),
                            ),
                    ),
            )
            .when(!compact, |el| {
                el.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(6.))
                        .rounded(px(3.))
                        .overflow_hidden()
                        .bg(rgb(p.border))
                        .when_some(row.share, |track, fraction| {
                            track.child(
                                div()
                                    .h_full()
                                    .w(relative(fraction.clamp(0.0, 1.0) as f32))
                                    .rounded(px(3.))
                                    .bg(rgb(p.muted)),
                            )
                        }),
                )
            })
            .child(
                div()
                    .w(px(96.))
                    .flex_none()
                    .text_right()
                    .font(typography::mono()).font_features(typography::tabular())
                    .child(label(size, p.text).font_weight(FontWeight::SEMIBOLD)),
            )
            .child(
                div()
                    .w(px(64.))
                    .flex_none()
                    .text_right()
                    .font(typography::mono()).font_features(typography::tabular())
                    .child(label(share, p.muted)),
            );
        rows = if opens_files {
            rows.child(super::size_distribution::activate(
                rendered_row
                    .hover(move |s| s.bg(rgb(p.active)))
                    .focus_visible(move |s| s.border_color(rgb(p.focus))),
                &this.unclassified_focus,
                open_unclassified,
                cx,
            ))
        } else if opens_cleanup {
            rows.child(super::size_distribution::activate(
                rendered_row
                    .hover(move |s| s.bg(rgb(p.active)))
                    .focus_visible(move |s| s.border_color(rgb(p.focus))),
                &this.cleanup_purpose_focus[role.index()],
                move |this, window, cx| open_cleanup(this, role, window, cx),
                cx,
            ))
        } else {
            rows.child(rendered_row)
        };
    }
    let coverage = summary.coverage;
    let total = format!(
        "{}{}",
        if summary.saturated { "≥ " } else { "" },
        human_bytes(summary.logical_bytes)
    );
    let mut block = block
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap_3()
                .child(div().min_w_0().flex_1().flex().flex_col().gap_1().child(title()).child(subtitle))
                .child(div().flex_none().text_right().font(typography::mono()).font_features(typography::tabular())
                    .child(label(total, p.text).font_weight(FontWeight::SEMIBOLD).text_size(px(17.)).line_height(px(23.)))
                    .child(label("File sizes found", p.dim).text_size(px(11.)).line_height(px(14.)))),
        )
        .child(div().h(px(1.)).bg(rgb(p.border)))
        .child(rows)
        .child(label(
            "Review opens cleanup suggestions; Browse shows the files found. File sizes are logical, not space you can free.",
            p.dim,
        ));
    match summary.origin {
        ScopeOrigin::NativeProfile => {}
        #[cfg(target_os = "linux")]
        ScopeOrigin::AccountHomeDefaults => {
            block = block.child(label(
                "Account-home default locations used for analysis; isolated app profile unchanged.",
                p.dim,
            ));
        }
        #[cfg(target_os = "linux")]
        ScopeOrigin::AccountHomeUnavailable => {
            block = block.child(label(
                "Account-home locations unavailable. No user locations were guessed.",
                p.dim,
            ));
        }
    }
    if summary.unsupported > 0 {
        block = block.child(label(
            "Locations without matching native anchors or indexed evidence are omitted, not measured as zero.",
            p.dim,
        ));
    }
    if coverage.cancelled
        || coverage.truncated
        || coverage.errors > 0
        || coverage.excluded_directories > 0
        || coverage.skipped_links > 0
    {
        block = block.child(label(
            "Limited coverage · unvisited, excluded, and skipped entries are not included in these totals.",
            p.muted,
        ));
    }
    block
}
