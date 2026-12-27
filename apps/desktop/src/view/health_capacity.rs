//! Volume space belongs to the selected folder, not the highlighted physical disk.
use super::{Palette, action, heading, human_bytes, label, panel};
use crate::{typography, workspace::Workspace};
use gpui::{Context, Div, FontWeight, Role, div, prelude::*, px, relative, rgb};
use pira_core::health::Capacity;

fn used(sample: &Capacity) -> u64 {
    sample.total_bytes.saturating_sub(sample.free_bytes)
}

fn usage(sample: &Capacity) -> Option<f32> {
    (sample.total_bytes > 0).then(|| used(sample) as f32 / sample.total_bytes as f32)
}

pub(super) fn space_summary(sample: &Capacity, p: Palette) -> Div {
    let mut row = div().flex().flex_col().gap_2().child(
        div()
            .flex()
            .flex_wrap()
            .justify_between()
            .items_center()
            .gap_2()
            .child(
                label(
                    format!(
                        "{} used of {}",
                        human_bytes(used(sample)),
                        human_bytes(sample.total_bytes)
                    ),
                    p.text,
                )
                .font(typography::mono())
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(typography::tabular()),
            )
            .child(label(
                format!("{} available to you", human_bytes(sample.available_bytes)),
                p.muted,
            )),
    );
    if let Some(fraction) = usage(sample) {
        row = row.child(
            div()
                .w_full()
                .h(px(7.))
                .rounded(px(7.))
                .bg(rgb(p.active))
                .child(
                    div()
                        .w(relative(fraction))
                        .h_full()
                        .rounded(px(7.))
                        .bg(rgb(p.muted)),
                ),
        );
    }
    if sample.free_bytes != sample.available_bytes {
        row = row.child(label(
            format!(
                "{} free in total; some space may be reserved.",
                human_bytes(sample.free_bytes)
            ),
            p.dim,
        ));
    }
    row
}

fn inode_summary(sample: &Capacity, p: Palette) -> Div {
    let mut row = div().flex().flex_col().gap_1().child(
        label("File entries (inodes)", p.text)
            .id("inode-heading")
            .role(Role::Status)
            .aria_label("File entries (inodes)")
            .font_weight(FontWeight::SEMIBOLD),
    );
    let Some(inodes) = sample.inodes else {
        return row.child(
            label("Not reported by this filesystem.", p.muted)
                .id("inode-reading")
                .role(Role::Status)
                .aria_label("Not reported by this filesystem."),
        );
    };
    let reading = format!(
        "{} available of {} reported entries",
        inodes.available, inodes.total
    );
    row = row.child(
        label(reading.clone(), p.muted)
            .id("inode-reading")
            .role(Role::Status)
            .aria_label(reading)
            .font(typography::mono())
            .font_features(typography::tabular()),
    );
    if inodes.available == 0 {
        let warning = "No entries reported available. New files may fail even when bytes are free.";
        row.child(
            label(warning, p.text)
                .id("inode-exhausted")
                .role(Role::Status)
                .aria_label(warning),
        )
    } else {
        row.child(label(
            "Filesystem-wide accounting; this is not a folder file count.",
            p.dim,
        ))
    }
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let volume = &this.folder_volume;
    let selected = volume.path(this.root.as_deref());
    let location = selected.map_or_else(|| "No folder selected".into(), typography::path_label);
    let supported = pira_core::health::SUPPORTED;
    let allow_choose = supported && this.cancel.is_none() && !this.picker_open;
    let mut card = panel(p).p_5().child(
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .flex_1()
                    .min_w(px(210.))
                    .child(heading("Folder volume", p))
                    .child(
                        label(location.clone(), p.muted)
                            .id("volume-folder-location")
                            .role(Role::Status)
                            .aria_label("Folder used for space")
                            .aria_description(location)
                            .truncate(),
                    ),
            )
            .when(allow_choose, |row| {
                row.child(action(
                    "health-choose-folder",
                    "Choose folder for space",
                    p,
                    false,
                    |this, _, _, cx| this.choose_volume_folder(cx),
                    cx,
                ))
            })
            .when(
                supported && selected.is_some() && !volume.pending && !this.picker_open,
                |row| {
                    row.child(action(
                        "read-capacity",
                        match &volume.result {
                            Some(Ok(_)) => "Refresh space",
                            Some(Err(_)) => "Retry read",
                            None => "Read space",
                        },
                        p,
                        true,
                        |this, _, _, cx| this.read_capacity(cx),
                        cx,
                    ))
                },
            ),
    );
    if !supported {
        return card.child(label(
            "Volume space is not available on this platform yet.",
            p.muted,
        ));
    }
    if volume.picker_error {
        let error = "The folder picker could not open. Try again.";
        card = card.child(
            label(error, p.text)
                .id("volume-picker-error")
                .role(Role::Status)
                .aria_label(error),
        );
    }
    if selected.is_none() {
        return card.child(label(
            "Choose a folder to read space on its filesystem. No file scan.",
            p.muted,
        ));
    }
    card = card.child(label(
        "Space on this folder’s filesystem. No file scan or disk health check.",
        p.dim,
    ));
    if volume.pending {
        let status = if volume.result.is_some() {
            "Refreshing space… Showing the previous reading."
        } else {
            "Reading folder space…"
        };
        card = card
            .child(
                label(status, p.muted)
                    .id("volume-reading-status")
                    .role(Role::Status)
                    .aria_label(status),
            )
            .child(super::operation_progress::unknown(
                "health-capacity-progress",
                "Reading folder space",
                p,
                this.motion && !cx.reduce_motion(),
            ));
    }
    if let Some(result) = &volume.result {
        card = match result {
            Ok(sample) => card
                .child(space_summary(sample, p))
                .child(inode_summary(sample, p)),
            Err(error) => {
                let status = format!("Could not read space: {error}");
                card.child(
                    label(status.clone(), p.text)
                        .id("volume-read-error")
                        .role(Role::Status)
                        .aria_label(status),
                )
            }
        };
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn used_excludes_reserved_free_and_inconsistent_counts_do_not_overflow() {
        let sample = Capacity {
            total_bytes: 100,
            free_bytes: 75,
            available_bytes: 60,
            inodes: None,
        };
        assert_eq!(used(&sample), 25);
        assert_eq!(usage(&sample), Some(0.25));
        assert_eq!(
            usage(&Capacity {
                free_bytes: 110,
                ..sample
            }),
            Some(0.0)
        );
        assert_eq!(
            usage(&Capacity {
                total_bytes: 0,
                ..sample
            }),
            None
        );
    }
}
