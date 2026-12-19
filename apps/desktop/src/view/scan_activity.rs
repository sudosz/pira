use super::{Palette, action, heading, label, panel};
use crate::workspace::Workspace;
use gpui::{Animation, AnimationExt, Context, Role, div, prelude::*, px, relative, rgb};
use pira_core::{human_bytes, scan::ScanProgress};
use std::{sync::atomic::Ordering, time::Duration};

fn title(progress: ScanProgress, stopping: bool) -> &'static str {
    if stopping {
        "Stopping scan…"
    } else if progress.walk_finished {
        "Preparing scan results…"
    } else {
        "Scanning folder…"
    }
}

fn counts(progress: ScanProgress) -> String {
    let mut counts = format!(
        "{} {} · {} {} · {} found",
        progress.files,
        if progress.files == 1 { "file" } else { "files" },
        progress.directories,
        if progress.directories == 1 {
            "folder"
        } else {
            "folders"
        },
        human_bytes(progress.logical_bytes)
    );
    if progress.errors > 0 {
        let detail = if progress.errors == 1 {
            "issue"
        } else {
            "issues"
        };
        counts.push_str(&format!(" · {} {detail}", progress.errors));
    }
    counts
}

pub(super) fn render(
    this: &Workspace,
    progress: ScanProgress,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let stopping = this
        .cancel
        .as_ref()
        .is_some_and(|cancel| cancel.load(Ordering::Relaxed));
    // A looping activity indicator, not a completion fraction: total work is unknown.
    // Keep every control and counter still, including when reduced motion is enabled.
    let marker = div()
        .absolute()
        .top_0()
        .h_full()
        .w(relative(0.24))
        .rounded(px(2.))
        .bg(rgb(p.muted));
    let marker = if this.motion && !cx.reduce_motion() && !stopping {
        marker
            .with_animation(
                "scan-activity-marker",
                Animation::new(Duration::from_millis(1680))
                    .repeat()
                    .with_max_fps(20.0),
                |marker, phase| {
                    let offset = 0.38 * (1.0 - (phase * std::f32::consts::TAU).cos());
                    marker.left(relative(offset))
                },
            )
            .into_any_element()
    } else {
        marker.left(relative(0.38)).into_any_element()
    };
    let phase = title(progress, stopping);
    let observed = counts(progress);
    panel(p)
        .id("scan-activity")
        .role(Role::Group)
        .aria_label("Scan activity")
        .flex_none()
        .mx_4()
        .my_2()
        .gap_2()
        .px_3()
        .py_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .child(
                            heading(phase, p)
                                .id("scan-activity-phase")
                                .role(Role::Heading)
                                .aria_label(phase),
                        )
                        .child(
                            label(observed.clone(), p.muted)
                                .id("scan-activity-counts")
                                .role(Role::Group)
                                .aria_label(observed),
                        ),
                )
                .when(!stopping && !progress.walk_finished, |row| {
                    row.child(action(
                        "scan-activity-stop",
                        "Stop scan",
                        p,
                        false,
                        |this, _, _, cx| {
                            if this.scan_activity.is_some() {
                                this.stop(cx);
                            }
                        },
                        cx,
                    ))
                }),
        )
        .child(
            div()
                .relative()
                .w_full()
                .h(px(3.))
                .rounded(px(2.))
                .overflow_hidden()
                .bg(rgb(p.border))
                .child(marker),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_activity_stages_and_counts_describe_observed_work_not_a_percentage() {
        let walking = ScanProgress {
            files: 9,
            directories: 2,
            logical_bytes: 1024,
            errors: 1,
            walk_finished: false,
        };
        assert_eq!(title(walking, false), "Scanning folder…");
        assert_eq!(title(walking, true), "Stopping scan…");
        assert_eq!(
            title(
                ScanProgress {
                    walk_finished: true,
                    ..walking
                },
                false
            ),
            "Preparing scan results…"
        );
        assert_eq!(
            counts(walking),
            "9 files · 2 folders · 1.0 KiB found · 1 issue"
        );
        assert!(!counts(walking).contains('%'));
        assert!(!counts(ScanProgress::default()).contains("issue"));
    }
}
