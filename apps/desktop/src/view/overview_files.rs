use super::{
    FullPathTip, Palette, action, chart_button, file_properties, file_row, heading, label, panel,
    table_header,
};
#[cfg(target_os = "linux")]
use crate::workspace::Page;
use crate::{table_order, typography, workspace::Workspace};
use gpui::{Anchor, Context, Div, Edges, Role, anchored, canvas, div, point, prelude::*, px, rgb};
use pira_core::scan::{Entry, IssueKind, Scan};
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::path::{Component, Path};

const MENU_SIZE: f32 = 32.;

pub(super) fn largest(this: &Workspace, scan: &Scan, p: Palette, cx: &Context<Workspace>) -> Div {
    panel(p)
        .child(heading("Largest files", p))
        .child(table_header(p).child(div().w(px(MENU_SIZE)).flex_none()))
        .children(scan.files.iter().take(5).enumerate().map(|(index, entry)| {
            file_row(
                entry.path.strip_prefix(&scan.root).unwrap_or(&entry.path),
                table_order::category_label(entry.category).to_owned(),
                entry.bytes,
                p,
            )
            .child(options(this, index, entry, p, cx))
        }))
}

pub(super) fn options(
    this: &Workspace,
    index: usize,
    entry: &Entry,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let path = entry.path.clone();
    let single_target =
        this.page != crate::workspace::Page::Files || !this.file_selection.multiple();
    let active = this
        .largest_file_menu
        .as_ref()
        .is_some_and(|(selected, _)| selected == &path);
    let filename = path.file_name().map_or_else(
        || "file".into(),
        |name| typography::path_label(name.as_ref()),
    );
    let mut trigger = div()
        .id(("largest-file-options", index))
        .role(Role::Button)
        .aria_label(format!("Actions for {filename}"))
        .aria_expanded(active)
        .tab_index(0)
        .w(px(MENU_SIZE))
        .h(px(30.))
        .relative()
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(p.border))
        .when(active, |control| control.bg(rgb(p.active)))
        .hover(move |s| s.bg(rgb(p.active)))
        .focus_visible(move |s| s.border_color(rgb(p.focus)))
        .cursor_pointer()
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: "File actions".into(),
                palette: p,
            })
            .into()
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            this.largest_file_menu = if this
                .largest_file_menu
                .as_ref()
                .is_some_and(|(selected, _)| selected == &path)
            {
                None
            } else {
                Some((path.clone(), window.focused(cx)))
            };
            cx.notify();
        }));
    for _ in 0..3 {
        trigger = trigger.child(div().size(px(3.)).rounded_full().bg(rgb(p.text)));
    }
    if !active {
        return trigger;
    }

    let to_inspect = entry.clone();
    let to_reveal = entry.path.clone();
    let to_copy = entry.path.clone();
    let menu = div()
        .id("largest-file-actions")
        .block_mouse_except_scroll()
        .w(px(248.))
        .p_2()
        .flex()
        .flex_col()
        .gap_1()
        .border_1()
        .border_color(rgb(p.border))
        .rounded(px(9.))
        .bg(rgb(p.panel))
        .shadow_md()
        .child(action(
            "largest-file-inspect",
            "Properties",
            p,
            false,
            move |this, _, window, cx| {
                let return_focus = this.largest_file_menu.take().and_then(|(_, focus)| focus);
                file_properties::open(this, to_inspect.clone(), return_focus, window, cx);
            },
            cx,
        ))
        .when(file_properties::can_copy(&to_copy), |menu| {
            menu.child(action(
                "largest-file-copy-path",
                "Copy path",
                p,
                false,
                move |this, _, window, cx| {
                    let previous = this.largest_file_menu.take().and_then(|(_, focus)| focus);
                    if file_properties::copy_path(&to_copy, cx) {
                        this.message = "File path copied.".into();
                    }
                    window.focus(previous.as_ref().unwrap_or(&this.focus), cx);
                    cx.notify();
                },
                cx,
            ))
        })
        .child(action(
            "largest-file-reveal",
            "Show in file manager",
            p,
            false,
            move |this, _, _, cx| {
                this.largest_file_menu = None;
                cx.reveal_path(&to_reveal);
                cx.notify();
            },
            cx,
        ));
    #[cfg(target_os = "linux")]
    let menu = {
        let selected = entry.path.clone();
        let eligible = can_review_file_action(this) && can_offer_hold(&selected, entry.bytes);
        menu.when(eligible, |menu| {
            menu.child(action(
                "largest-file-hold-review",
                "Review reversible hold…",
                p,
                false,
                move |this, _, window, cx| stage_hold(this, selected.clone(), window, cx),
                cx,
            ))
            .child(label("Hold is not Trash and frees no space.", p.muted))
        })
    };
    #[cfg(target_os = "linux")]
    let menu = {
        let selected = entry.path.clone();
        let permanent = selected.clone();
        let size = entry.bytes;
        menu.when(can_review_file_action(this), |menu| {
            menu.child(action(
                "largest-file-trash-review",
                "Review move to Trash…",
                p,
                false,
                move |this, event, window, cx| {
                    let modifiers = event.modifiers();
                    if modifiers.shift && modifiers.number_of_modifiers() == 1 {
                        super::overview_delete::stage_review(
                            this,
                            selected.clone(),
                            size,
                            window,
                            cx,
                        );
                    } else {
                        super::overview_trash::stage(this, selected.clone(), size, window, cx);
                    }
                },
                cx,
            ))
            .child(action(
                "largest-file-delete-review",
                "Delete permanently…",
                p,
                false,
                move |this, _, window, cx| {
                    super::overview_delete::stage_review(this, permanent.clone(), size, window, cx)
                },
                cx,
            ))
            .child(label(
                "Shift+click Trash to review permanent deletion.",
                p.dim,
            ))
        })
    };
    let menu = menu.when(!single_target, |menu| {
        menu.child(label(
            "Clear the selection to review removing one file.",
            p.muted,
        ))
    });
    let close = cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
        if this.largest_file_menu.take().is_some() {
            cx.notify();
        }
    });
    trigger.child(
        canvas(
            move |bounds, window, cx| {
                let menu = menu.on_mouse_down_out(move |event, window, cx| {
                    if !bounds.contains(&event.position) {
                        close(event, window, cx);
                    }
                });
                let mut overlay = anchored()
                    .anchor(Anchor::TopRight)
                    .attach(bounds, Anchor::BottomRight)
                    .offset(point(px(0.), px(5.)))
                    .snap_to_window_with_margin(Edges::all(px(10.)))
                    .child(menu)
                    .into_any_element();
                overlay.layout_as_root(gpui::AvailableSpace::min_size(), window, cx);
                window.defer_draw(overlay, gpui::Point::default(), 1, None);
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
}

#[cfg(target_os = "linux")]
pub(super) fn can_review_file_action(this: &Workspace) -> bool {
    !this.picker_open
        && this.cancel.is_none()
        && (this.page == Page::Overview
            || (this.page == Page::Files
                && !this.browsing_live()
                && !this.file_selection.multiple()
                && !this.filter_pending
                && !this.file_order.pending))
}

#[cfg(target_os = "linux")]
fn can_offer_hold(path: &Path, bytes: u64) -> bool {
    bytes <= 16 * 1024 * 1024
        && path.is_absolute()
        && path.file_name().and_then(|name| name.to_str()).is_some()
}

#[cfg(target_os = "linux")]
fn stage_hold(
    this: &mut Workspace,
    path: PathBuf,
    window: &mut gpui::Window,
    cx: &mut Context<Workspace>,
) {
    if !can_review_file_action(this)
        || this
            .largest_file_menu
            .as_ref()
            .is_none_or(|(selected, _)| selected != &path)
    {
        return;
    }
    this.largest_file_menu = None;
    this.file_inspection = None;
    this.manual_hold.leave();
    this.manual_hold.hold_selection = Some(path);
    this.file_selection = Default::default();
    this.page = Page::Cleanup;
    this.motion_epoch = this.motion_epoch.wrapping_add(1);
    window.focus(&this.focus, cx);
    // Existing guarded review is read-only. The existing review panel owns
    // the independent, explicit confirmation and receipt-backed mutation.
    this.prepare_native_hold(cx);
}

fn scan_reasons(scan: &Scan) -> Vec<String> {
    let mut reasons = Vec::new();
    if scan.cancelled {
        reasons.push("stopped early".to_owned());
    }
    if scan.truncated {
        reasons.push("limit reached".to_owned());
    }
    let denied = scan.coverage.permission_denied;
    if denied > 0 {
        let issue = if denied == 1 { "issue" } else { "issues" };
        reasons.push(format!("{denied} folder-scan permission {issue}"));
    }
    // Older scan JSON may lack typed details for its read errors.
    let other = scan.error_count.saturating_sub(denied);
    if other > 0 {
        let error = if other == 1 { "error" } else { "errors" };
        reasons.push(format!("{other} other read {error}"));
    }
    reasons
}

fn issue_path_label(relative_path: Option<&Path>) -> String {
    match relative_path {
        Some(path) if path.as_os_str().is_empty() => "Scanned folder".to_owned(),
        Some(path)
            if path
                .components()
                .all(|part| matches!(part, Component::Normal(_))) =>
        {
            typography::path_label(path)
        }
        _ => "Path not reported".to_owned(),
    }
}

fn coverage_details(scan: &Scan, p: Palette) -> Div {
    let mut card = panel(p)
        .child(heading("Folder scan coverage", p))
        .child(label(
            "Files and totals include only what Pira could read. This is separate from drive health.",
            p.muted,
        ));
    if scan.coverage.permission_denied > 0 {
        card = card.child(label(
            "Protected app and system folders can be unreadable. To scan a specific folder, choose one your account can read and try again. Pira does not change folder permissions.",
            p.muted,
        ));
    }
    if !scan.coverage.samples.is_empty() {
        card = card.child(label(
            format!(
                "Showing {} of {} read issues · Paths relative to the scanned folder",
                scan.coverage.samples.len(),
                scan.error_count
            ),
            p.dim,
        ));
    }
    card.children(scan.coverage.samples.iter().map(|issue| {
        let reason = match issue.kind {
            IssueKind::PermissionDenied => "No read permission",
            IssueKind::ChangedDuringScan => "Path changed during scan",
            IssueKind::Other => "Could not read path",
        };
        let path = issue_path_label(issue.relative_path.as_deref());
        label(format!("{reason} · {path}"), p.muted)
            .min_w_0()
            .truncate()
    }))
}

pub(super) fn coverage_footer(
    this: &Workspace,
    scan: &Scan,
    p: Palette,
    cx: &Context<Workspace>,
) -> Option<Div> {
    let reasons = scan_reasons(scan);
    if reasons.is_empty() {
        return None;
    }
    let open = this.overview_scan_details;
    let toggle = chart_button(
        "overview-scan-details",
        p,
        |this, _, _, cx| {
            this.overview_scan_details = !this.overview_scan_details;
            cx.notify();
        },
        cx,
    )
    .aria_label("Folder scan details")
    .aria_expanded(open)
    .hover(move |style| style.bg(rgb(p.active)))
    .child(label(
        if open {
            "Hide scan details"
        } else {
            "Show scan details"
        },
        p.text,
    ));
    Some(
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(label(
                        format!("Partial scan · {}", reasons.join(" · ")),
                        p.muted,
                    ))
                    .child(toggle),
            )
            .when(open, |footer| footer.child(coverage_details(scan, p))),
    )
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use std::{collections::BTreeMap, path::PathBuf};

    fn scan_with_errors(total: u64, denied: u64) -> Scan {
        Scan {
            root: PathBuf::new(),
            files: Vec::new(),
            logical_bytes: 0,
            allocated_bytes: None,
            category_bytes: BTreeMap::new(),
            directories: 0,
            skipped_links: 0,
            excluded_directories: 0,
            errors: Vec::new(),
            error_count: total,
            coverage: pira_core::scan::ScanCoverage {
                permission_denied: denied,
                ..Default::default()
            },
            cancelled: false,
            truncated: false,
        }
    }

    #[test]
    fn separates_permission_issues_without_counting_them_twice() {
        assert_eq!(
            scan_reasons(&scan_with_errors(5, 5)),
            ["5 folder-scan permission issues"]
        );
        assert_eq!(
            scan_reasons(&scan_with_errors(2, 1)),
            ["1 folder-scan permission issue", "1 other read error"]
        );
        assert_eq!(
            scan_reasons(&scan_with_errors(2, 0)),
            ["2 other read errors"]
        );
        assert!(scan_reasons(&scan_with_errors(0, 0)).is_empty());
    }

    #[test]
    fn path_labels_keep_samples_relative_and_hide_unattributed_paths() {
        assert_eq!(issue_path_label(None), "Path not reported");
        assert_eq!(issue_path_label(Some(Path::new(""))), "Scanned folder");
        for unexpected in ["/some/absolute/path", "../outside", "inside/../../outside"] {
            assert_eq!(
                issue_path_label(Some(Path::new(unexpected))),
                "Path not reported"
            );
        }
        assert_eq!(
            issue_path_label(Some(Path::new("directory/file"))),
            typography::path_label(Path::new("directory/file"))
        );
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn hold_shortcut_is_not_offered_for_large_or_invalid_sources() {
        assert!(can_offer_hold(Path::new("/private/file"), 16 * 1024 * 1024));
        assert!(!can_offer_hold(
            Path::new("/private/large"),
            622 * 1024 * 1024
        ));
        assert!(!can_offer_hold(Path::new("relative"), 0));
        assert!(!can_offer_hold(Path::new("/"), 0));
    }
}
