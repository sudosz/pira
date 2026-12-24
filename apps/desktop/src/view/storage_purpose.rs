use super::{Palette, heading, label, panel};
use crate::{
    storage_purpose::{PurposeState, role_name, share_label},
    typography,
};
use gpui::{Div, FontWeight, Role, div, prelude::*, px, relative, rgb};
use pira_core::human_bytes;

pub(super) fn render(state: Option<&PurposeState>, p: Palette) -> Div {
    let block = panel(p).child(heading("Space by purpose", p)).child(label(
        "Location and indexed artifact hints, not file ownership or cleanup advice.",
        p.dim,
    ));
    let summary = match state {
        Some(PurposeState::Ready(summary)) => summary,
        Some(PurposeState::Stopped) => {
            return block.child(label(
                "Purpose breakdown was not calculated for this stopped scan. Rescan to calculate it.",
                p.muted,
            ));
        }
        _ => {
            return block.child(label(
                "Purpose breakdown unavailable for this inventory. Other scan results are unchanged.",
                p.muted,
            ));
        }
    };
    let mut rows = div().flex().flex_col().gap_1();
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
                .h(px(34.))
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(154.))
                        .flex_none()
                        .child(label(role_name(row.role), p.text)),
                )
                .child(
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
                .child(
                    div()
                        .w(px(92.))
                        .flex_none()
                        .text_right()
                        .font_features(typography::tabular())
                        .child(label(size, p.text).font_weight(FontWeight::MEDIUM)),
                )
                .child(
                    div()
                        .w(px(65.))
                        .flex_none()
                        .text_right()
                        .font_features(typography::tabular())
                        .child(label(share, p.muted)),
                ),
        );
    }
    let coverage = summary.coverage;
    let mut block = block
        .child(label(
            format!("{}{} indexed logical size · share of this inventory",
                if summary.saturated { "At least " } else { "" },
                human_bytes(summary.logical_bytes)),
            p.muted,
        ))
        .child(rows)
        .child(label(
            "Other includes protected locations and files without a supported purpose hint. Sizes are not reclaimable space.",
            p.dim,
        ));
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
