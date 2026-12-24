use super::{Palette, heading, label, panel, sidebar_icon};
use crate::{
    storage_purpose::{PurposeState, ScopeOrigin, role_name, share_label},
    typography,
};
use gpui::{Div, FontWeight, Role, div, prelude::*, px, relative, rgb};
use pira_core::human_bytes;

pub(super) fn render(state: Option<&PurposeState>, p: Palette, compact: bool) -> Div {
    let title = || {
        heading("Space by purpose", p)
            .id("storage-purpose-heading")
            .role(Role::Heading)
            .aria_label("Space by purpose")
    };
    let block = panel(p);
    let summary = match state {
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
        "Location and artifact hints, not verified file ownership.",
        p.dim,
    );
    for (index, row) in summary.rows.iter().enumerate() {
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
        rows = rows.child(
            div()
                .id(("storage-purpose-row", index))
                .role(Role::Group)
                .aria_label(role_name(row.role))
                .aria_description(description)
                .h(px(42.))
                .flex()
                .items_center()
                .gap_3()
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
                                    label(role_name(row.role), p.text)
                                        .font_weight(FontWeight::MEDIUM),
                                )
                                .child(
                                    label(
                                        format!(
                                            "{} {}",
                                            row.total.files,
                                            if row.total.files == 1 {
                                                "file"
                                            } else {
                                                "files"
                                            }
                                        ),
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
                        .font_features(typography::tabular())
                        .child(label(size, p.text).font_weight(FontWeight::SEMIBOLD)),
                )
                .child(
                    div()
                        .w(px(64.))
                        .flex_none()
                        .text_right()
                        .font_features(typography::tabular())
                        .child(label(share, p.muted)),
                ),
        );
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
                .child(div().flex_none().text_right().font_features(typography::tabular())
                    .child(label(total, p.text).font_weight(FontWeight::SEMIBOLD).text_size(px(17.)).line_height(px(23.)))
                    .child(label("Indexed logical size", p.dim).text_size(px(11.)).line_height(px(14.)))),
        )
        .child(div().h(px(1.)).bg(rgb(p.border)))
        .child(rows)
        .child(label(
            "Protected locations are based on known names; Other has no matching role. Sizes are logical, not reclaimable-space estimates.",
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
