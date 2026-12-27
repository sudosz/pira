use super::{Palette, action, heading, label, panel};
use crate::{
    typography,
    workspace::{Page, ScanActivitySnapshot, ScanStage, Workspace},
};
use gpui::{
    Animation, AnimationExt, Context, Div, FontWeight, Role, div, prelude::*, px, relative, rgb,
};
use pira_core::{human_bytes, scan::ScanProgress};
use std::{sync::atomic::Ordering, time::Duration};

/// Keep independent pages usable during a scan, with one compact activity
/// footer. Pages that depend on the pending inventory instead show live work.
pub(super) fn inline_on_page(page: Page, live_files: bool, hold_panel: bool) -> bool {
    match page {
        Page::Overview | Page::Duplicates | Page::Compare => true,
        Page::Files => !live_files,
        Page::Cleanup => !hold_panel,
        _ => false,
    }
}

fn title(snapshot: ScanActivitySnapshot, stopping: bool) -> &'static str {
    if stopping {
        if snapshot.progress.walk_finished {
            "Finishing captured results…"
        } else {
            "Stopping scan…"
        }
    } else {
        match snapshot.stage {
            ScanStage::Reading => "Scanning folder…",
            ScanStage::PreparingInventory => "Preparing inventory…",
            ScanStage::Analyzing => "Analyzing storage…",
            ScanStage::BuildingFolders => "Building folder summary…",
        }
    }
}

fn detail(snapshot: ScanActivitySnapshot, stopping: bool) -> &'static str {
    if stopping {
        if snapshot.progress.walk_finished {
            "Organizing the files already found. Final scan coverage will be reported."
        } else {
            "Stop requested. The current metadata read may finish before the scan stops."
        }
    } else {
        match snapshot.stage {
            ScanStage::Reading => "Reading file and folder metadata. The total is unknown.",
            ScanStage::PreparingInventory => "Preparing and sorting the captured inventory.",
            ScanStage::Analyzing => "Grouping files and preparing cleanup suggestions.",
            ScanStage::BuildingFolders => "Building folder and size summaries from the index.",
        }
    }
}

fn can_stop(snapshot: ScanActivitySnapshot, stopping: bool) -> bool {
    !stopping && !snapshot.progress.walk_finished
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

fn stopping(this: &Workspace) -> bool {
    this.cancel
        .as_ref()
        .is_some_and(|cancel| cancel.load(Ordering::Relaxed))
}

fn phase_heading(phase: &'static str, p: Palette) -> impl IntoElement {
    heading(phase, p)
        .id("scan-activity-phase")
        .role(Role::Heading)
        .aria_label(phase)
}

fn stop_button(p: Palette, cx: &Context<Workspace>) -> impl IntoElement {
    action(
        "scan-activity-stop",
        "Stop scan",
        p,
        false,
        |this, _, window, cx| {
            if this.scan_activity.is_some() {
                // The stop button disappears upon cancellation or walk end.
                // Preserve keyboard navigation in the workspace focus scope.
                window.focus(&this.focus, cx);
                this.stop(cx);
            }
        },
        cx,
    )
}

fn activity_track(
    this: &Workspace,
    stopping: bool,
    p: Palette,
    height: f32,
    cx: &Context<Workspace>,
) -> gpui::Stateful<Div> {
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
    div()
        .id("scan-metadata-progress")
        .role(Role::ProgressIndicator)
        .aria_label("Scan activity")
        .aria_description("Work in progress; completion amount unknown")
        .relative()
        .w_full()
        .h(px(height))
        .rounded(px(2.))
        .overflow_hidden()
        .bg(rgb(p.border))
        .child(marker)
}

fn metric_value(id: usize, name: &'static str, value: String, p: Palette) -> impl IntoElement {
    div()
        .id(("scan-live-metric", id))
        .role(Role::Group)
        .aria_label(name)
        .aria_description(value.clone())
        .flex_1()
        .min_w_0()
        .rounded(px(7.))
        .border_1()
        .border_color(rgb(p.border))
        .px_3()
        .py_2()
        .child(label(name, p.muted))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .font(typography::mono())
                .font_features(typography::tabular())
                .text_size(px(24.))
                .line_height(px(32.))
                .child(value),
        )
}

/// Full live state in the pending inventory's body. The same coalesced worker
/// snapshot powers this card and the footer; no partial inventory is cloned,
/// processed or rendered on animation ticks.
pub(super) fn render_content(
    this: &Workspace,
    snapshot: ScanActivitySnapshot,
    compact: bool,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let stopping = stopping(this);
    let progress = snapshot.progress;
    let files = metric_value(0, "Files found", progress.files.to_string(), p);
    let folders = metric_value(1, "Folders visited", progress.directories.to_string(), p);
    let size = metric_value(
        2,
        "File sizes found",
        human_bytes(progress.logical_bytes),
        p,
    );
    let issues = metric_value(3, "Read issues", progress.errors.to_string(), p);
    let metrics = if compact {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().flex().gap_2().child(files).child(folders))
            .child(div().flex().gap_2().child(size).child(issues))
    } else {
        div()
            .flex()
            .gap_2()
            .child(files)
            .child(folders)
            .child(size)
            .child(issues)
    };
    panel(p)
        .id("scan-activity")
        .role(Role::Group)
        .aria_label("Scan activity")
        .flex_none()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(phase_heading(title(snapshot, stopping), p)),
                )
                .when(can_stop(snapshot, stopping), |row| {
                    row.child(stop_button(p, cx))
                }),
        )
        .when_some(
            (this.page == Page::Files)
                .then_some(this.root.as_ref())
                .flatten(),
            |card, root| card.child(label(typography::path_label(root), p.dim).truncate()),
        )
        .child(label(detail(snapshot, stopping), p.muted).whitespace_normal())
        .child(activity_track(this, stopping, p, 4., cx))
        .child(metrics)
        .child(
            label(
                "File names and sizes only. Files are unchanged; this is not space you can free.",
                p.dim,
            )
            .whitespace_normal(),
        )
}

pub(super) fn render(
    this: &Workspace,
    snapshot: ScanActivitySnapshot,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let stopping = stopping(this);
    let observed = counts(snapshot.progress);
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
                        .child(phase_heading(title(snapshot, stopping), p))
                        .child(
                            label(observed.clone(), p.muted)
                                .id("scan-activity-counts")
                                .role(Role::Group)
                                .aria_label(observed),
                        ),
                )
                .when(can_stop(snapshot, stopping), |row| {
                    row.child(stop_button(p, cx))
                }),
        )
        .child(activity_track(this, stopping, p, 3., cx))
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
        let snapshot = ScanActivitySnapshot {
            progress: walking,
            stage: ScanStage::Reading,
        };
        assert_eq!(title(snapshot, false), "Scanning folder…");
        assert_eq!(title(snapshot, true), "Stopping scan…");
        assert!(can_stop(snapshot, false));
        assert!(!can_stop(snapshot, true));
        for (stage, expected) in [
            (ScanStage::PreparingInventory, "Preparing inventory…"),
            (ScanStage::Analyzing, "Analyzing storage…"),
            (ScanStage::BuildingFolders, "Building folder summary…"),
        ] {
            let snapshot = ScanActivitySnapshot {
                progress: ScanProgress {
                    walk_finished: true,
                    ..walking
                },
                stage,
            };
            assert_eq!(title(snapshot, false), expected);
            assert_eq!(title(snapshot, true), "Finishing captured results…");
            assert!(!can_stop(snapshot, false));
            assert!(!detail(snapshot, false).contains('%'));
        }
        assert_eq!(
            counts(walking),
            "9 files · 2 folders · 1.0 KiB found · 1 issue"
        );
        assert!(!counts(walking).contains('%'));
        assert!(!counts(ScanProgress::default()).contains("issue"));
    }

    #[test]
    fn only_inventory_dependent_sections_replace_the_body_with_live_activity() {
        for page in [
            Page::Overview,
            Page::Files,
            Page::Cleanup,
            Page::Duplicates,
            Page::Compare,
        ] {
            assert!(inline_on_page(page, false, false));
        }
        for page in [
            Page::Health,
            Page::Tools,
            Page::Catalog,
            Page::Backups,
            Page::Remote,
            Page::Organizer,
            Page::History,
        ] {
            assert!(!inline_on_page(page, false, false));
        }
        assert!(!inline_on_page(Page::Files, true, false));
        assert!(!inline_on_page(Page::Cleanup, false, true));
    }
}
