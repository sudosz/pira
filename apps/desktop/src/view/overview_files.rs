use super::{
    FullPathTip, Palette, action, file_properties, file_row, heading, label, panel, table_header,
};
#[cfg(target_os = "linux")]
use crate::workspace::Page;
use crate::{table_order, typography, workspace::Workspace};
use gpui::{
    Anchor, ClipboardItem, Context, Div, Edges, FocusHandle, FontWeight, Pixels, Role,
    ScrollHandle, Window, anchored, canvas, div, point, prelude::*, px, rgb,
};
use pira_core::scan::{Entry, IssueKind, Scan};
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::path::{Component, Path};
use unicode_segmentation::UnicodeSegmentation;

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
        .border_color(if this.page == crate::workspace::Page::Files {
            gpui::transparent_black()
        } else {
            rgb(p.border).into()
        })
        .when(active, |control| {
            control.bg(rgb(p.active)).border_color(rgb(p.border))
        })
        .hover(move |s| s.bg(rgb(p.active)).border_color(rgb(p.border)))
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
    let changed = scan.coverage.changed_during_scan;
    if changed > 0 {
        reasons.push(format!("{changed} changed during scan"));
    }
    let other = scan
        .error_count
        .saturating_sub(denied)
        .saturating_sub(changed);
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

/// Keep the distinguishing leaf end visible even when several long paths share
/// almost the entire parent prefix. This is presentation only, never identity.
fn issue_path_preview(relative_path: Option<&Path>) -> String {
    let Some(path) = relative_path.filter(|path| {
        !path.as_os_str().is_empty()
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
    }) else {
        return issue_path_label(relative_path);
    };
    let name = path.to_string_lossy();
    let graphemes: Vec<_> = name.graphemes(true).collect();
    const HEAD: usize = 19;
    const TAIL: usize = 30;
    if graphemes.len() <= HEAD + 1 + TAIL {
        return typography::path_label(path);
    }
    let compact: String = graphemes[..HEAD]
        .iter()
        .copied()
        .chain(["…"])
        .chain(graphemes[graphemes.len() - TAIL..].iter().copied())
        .collect();
    typography::path_label(Path::new(&compact))
}

/// Keep the visible confirmation heading compact, while its accessible name
/// and the full reviewed path preserve the exact file identity.
#[cfg(target_os = "linux")]
pub(super) fn reviewed_file_subject(path: &Path) -> (String, String) {
    let leaf = path.file_name().map(Path::new).unwrap_or(path);
    let full = typography::path_label(leaf);
    let name = leaf.to_string_lossy();
    let graphemes: Vec<_> = name.graphemes(true).collect();
    const HEAD: usize = 10;
    const TAIL: usize = 15;
    let visible = if graphemes.len() <= HEAD + 1 + TAIL {
        full.clone()
    } else {
        let compact: String = graphemes[..HEAD]
            .iter()
            .copied()
            .chain(["…"])
            .chain(graphemes[graphemes.len() - TAIL..].iter().copied())
            .collect();
        typography::path_label(Path::new(&compact))
    };
    (visible, full)
}

/// Keep the provider's diagnostic after the next step. Used only for
/// outcomes that guarantee no file moved.
#[cfg(target_os = "linux")]
pub(super) fn file_review_error(error: &dyn std::fmt::Display) -> String {
    format!(
        "No file moved. Check the file and its permissions before reviewing again.\nDetails: {}",
        typography::path_label(Path::new(&error.to_string()))
    )
}

/// Only paths attributed to the selected root can be copied. No lookup or
/// canonicalization: clipboard contents describe the historical scan.
fn issue_full_path(root: &Path, relative: Option<&Path>) -> Option<std::path::PathBuf> {
    let relative = relative?;
    if !root.is_absolute()
        || !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let full = root.join(relative);
    full.to_str()?;
    Some(full)
}

fn issue_groups(scan: &Scan) -> [(IssueKind, &'static str, u64); 3] {
    let denied = scan.coverage.permission_denied;
    let changed = scan.coverage.changed_during_scan;
    [
        (IssueKind::PermissionDenied, "No read permission", denied),
        (
            IssueKind::ChangedDuringScan,
            "Path changed during scan",
            changed,
        ),
        (
            IssueKind::Other,
            "Other read errors",
            scan.error_count
                .saturating_sub(denied)
                .saturating_sub(changed),
        ),
    ]
}

/// Explicitly shared counts only; never filenames, paths or raw I/O errors.
fn shareable_scan_summary(scan: &Scan) -> String {
    let [(_, _, denied), (_, _, changed), (_, _, other)] = issue_groups(scan);
    format!(
        "Pira scan summary (paths omitted)\nFiles indexed: {}\nFolders visited: {}\nLogical bytes indexed: {}\nRead issues: {}\n  No read permission: {}\n  Path changed during scan: {}\n  Other read errors: {}\nLinks skipped: {}\nDirectories excluded: {}\nStopped early: {}\nScan limit reached: {}\nUnvisited paths and their contents are unknown.",
        scan.files.len(),
        scan.directories,
        scan.logical_bytes,
        scan.error_count,
        denied,
        changed,
        other,
        scan.skipped_links,
        scan.excluded_directories,
        if scan.cancelled { "yes" } else { "no" },
        if scan.truncated { "yes" } else { "no" },
    )
}

/// Transient, read-only presentation of the currently indexed snapshot.
pub(crate) struct ScanCoverageDialog {
    return_focus: FocusHandle,
    close: FocusHandle,
    copy_summary: FocusHandle,
    groups: [FocusHandle; 3],
    copies: Vec<FocusHandle>,
    scroll: ScrollHandle,
    copied: Option<usize>,
    summary_copied: bool,
}

fn coverage_control(
    id: impl Into<gpui::ElementId>,
    focus: &FocusHandle,
    p: Palette,
    handler: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + Clone + 'static,
    cx: &Context<Workspace>,
) -> gpui::Stateful<Div> {
    let click = handler.clone();
    let keyboard = handler.clone();
    let workspace = cx.weak_entity();
    super::chart_control()
        .id(id)
        .role(Role::Button)
        .track_focus(focus)
        .tab_index(0)
        .cursor_pointer()
        .focus_visible(move |style| style.border_color(rgb(p.focus)))
        .hover(move |style| style.bg(rgb(p.active)))
        .on_click(cx.listener(move |this, _, window, cx| click(this, window, cx)))
        .on_key_down(
            cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.number_of_modifiers() == 0
                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                {
                    keyboard(this, window, cx);
                    cx.stop_propagation();
                }
            }),
        )
        .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, app| {
            let _ = workspace.update(app, |this, cx| handler(this, window, cx));
        })
}

fn open_coverage(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if this.scan_coverage_dialog.is_some()
        || this.compare_scope_dialog.is_some()
        || this.cancel.is_some()
        || this.picker_open
        || this.quick_start.is_some()
        || this.navigation_palette.is_some()
        || this.file_inspection.is_some()
        || this.add_server_open()
    {
        return;
    }
    #[cfg(target_os = "linux")]
    if this.overview_trash.open() || this.overview_delete.open() {
        return;
    }
    let Some(scan) = this.scan.as_ref() else {
        return;
    };
    if scan_reasons(scan).is_empty() {
        return;
    }
    this.largest_file_menu = None;
    this.categories_open = false;
    let state = ScanCoverageDialog {
        return_focus: this.scan_coverage_trigger_focus.clone(),
        close: cx.focus_handle(),
        copy_summary: cx.focus_handle(),
        groups: std::array::from_fn(|_| cx.focus_handle()),
        copies: scan
            .coverage
            .samples
            .iter()
            .map(|_| cx.focus_handle())
            .collect(),
        scroll: ScrollHandle::new(),
        copied: None,
        summary_copied: false,
    };
    window.focus(&state.close, cx);
    this.begin_modal_motion();
    this.scan_coverage_dialog = Some(state);
    cx.notify();
}

pub(super) fn close_coverage(
    this: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if let Some(state) = this.scan_coverage_dialog.take() {
        window.focus(&state.return_focus, cx);
        cx.notify();
    }
}

pub(super) fn coverage_trigger(
    this: &Workspace,
    summary: String,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    coverage_control(
        "workspace-scan-coverage",
        &this.scan_coverage_trigger_focus,
        p,
        open_coverage,
        cx,
    )
    .h(px(26.))
    .min_w_0()
    .px_2()
    .gap_3()
    .aria_expanded(this.scan_coverage_dialog.is_some())
    .aria_label(format!("Folder scan details: {summary}"))
    .child(
        div()
            .size(px(6.))
            .rounded_full()
            .bg(rgb(p.muted))
            .flex_none(),
    )
    .child(label(summary, p.muted).text_size(px(12.)).truncate())
    .child(div().w(px(1.)).h(px(12.)).bg(rgb(p.border)).flex_none())
    .child(
        label("View details", p.text)
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .flex_none(),
    )
}

pub(super) fn cycle_coverage_focus(
    this: &Workspace,
    backwards: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let (Some(state), Some(scan)) = (&this.scan_coverage_dialog, &this.scan) else {
        return;
    };
    let mut controls = Vec::new();
    let mut row = 0;
    for (group_index, (kind, _, total)) in issue_groups(scan).into_iter().enumerate() {
        if total == 0 {
            continue;
        }
        controls.push((&state.groups[group_index], Some(row)));
        row += 1;
        if !this.overview_scan_issue_groups[group_index].unwrap_or(total <= 8) {
            continue;
        }
        let mut shown = 0;
        for (index, issue) in scan
            .coverage
            .samples
            .iter()
            .enumerate()
            .filter(|(_, issue)| issue.kind == kind)
        {
            if issue_full_path(&scan.root, issue.relative_path.as_deref()).is_some() {
                controls.push((&state.copies[index], Some(row)));
            }
            row += 1;
            shown += 1;
        }
        if total > shown {
            row += 1;
        }
    }
    controls.push((&state.copy_summary, None));
    controls.push((&state.close, None));
    let next = controls
        .iter()
        .position(|(handle, _)| handle.is_focused(window))
        .map(|i| {
            if backwards {
                (i + controls.len() - 1) % controls.len()
            } else {
                (i + 1) % controls.len()
            }
        })
        .unwrap_or(if backwards { controls.len() - 1 } else { 0 });
    let (handle, index) = controls[next];
    if let Some(index) = index {
        state.scroll.scroll_to_item(index);
    }
    window.focus(handle, cx);
    cx.notify();
}

pub(super) fn coverage_dialog(
    this: &Workspace,
    state: &ScanCoverageDialog,
    scan: &std::sync::Arc<Scan>,
    height: Pixels,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let mut body = div()
        .id("scan-coverage-scroll")
        .track_scroll(&state.scroll)
        .flex_1()
        .min_w_0()
        .min_h_0()
        .max_h((height - px(245.)).max(px(120.)))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_1();
    for (group_index, (kind, title, total)) in issue_groups(scan).into_iter().enumerate() {
        if total == 0 {
            continue;
        }
        let expanded = this.overview_scan_issue_groups[group_index].unwrap_or(total <= 8);
        body = body.child(
            coverage_control(
                ("scan-issue-group", group_index),
                &state.groups[group_index],
                p,
                move |this, _, cx| {
                    if this.scan_coverage_dialog.is_some() {
                        this.overview_scan_issue_groups[group_index] = Some(!expanded);
                        cx.notify();
                    }
                },
                cx,
            )
            .aria_expanded(expanded)
            .aria_label(format!(
                "{title}: {total} {}",
                if total == 1 { "issue" } else { "issues" }
            ))
            .w_full()
            .h(px(34.))
            .gap_2()
            .px_3()
            .border_color(rgb(p.border))
            .bg(rgb(p.side))
            .child(
                label(title, p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .py_0p5()
                    .rounded(px(5.))
                    .bg(rgb(p.active))
                    .child(
                        label(total.to_string(), p.text)
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM),
                    ),
            )
            .child(label(if expanded { "▾" } else { "▸" }, p.muted).flex_none()),
        );
        if !expanded {
            continue;
        }
        let mut shown = 0_u64;
        for (index, issue) in scan
            .coverage
            .samples
            .iter()
            .enumerate()
            .filter(|(_, issue)| issue.kind == kind)
        {
            shown += 1;
            let caption = issue_path_label(issue.relative_path.as_deref());
            let preview = issue_path_preview(issue.relative_path.as_deref());
            let full = issue_full_path(&scan.root, issue.relative_path.as_deref());
            let tip = full
                .as_deref()
                .map(typography::path_label)
                .unwrap_or_else(|| caption.clone());
            let mut row = div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .h(px(34.))
                .pl_4()
                .pr_3()
                .border_b_1()
                .border_color(rgb(p.border))
                .child(
                    div()
                        .id(("scan-issue-path", index))
                        .role(Role::Group)
                        .aria_label(format!("{title}: {caption}"))
                        .flex_1()
                        .min_w_0()
                        .tooltip(move |_, cx| {
                            cx.new(|_| FullPathTip {
                                value: tip.clone(),
                                palette: p,
                            })
                            .into()
                        })
                        .child(label(preview, p.muted).truncate()),
                );
            if let Some(path) = full {
                let snapshot = std::sync::Arc::downgrade(scan);
                row = row.child(
                    coverage_control(
                        ("scan-issue-copy", index),
                        &state.copies[index],
                        p,
                        move |this, _, cx| {
                            if this.scan_coverage_dialog.is_some()
                                && let (Some(old), Some(current)) =
                                    (snapshot.upgrade(), this.scan.as_ref())
                                && std::sync::Arc::ptr_eq(&old, current)
                                && this.cancel.is_none()
                                && file_properties::copy_path(&path, cx)
                            {
                                if let Some(dialog) = &mut this.scan_coverage_dialog {
                                    dialog.copied = Some(index);
                                    dialog.summary_copied = false;
                                }
                                cx.notify();
                            }
                        },
                        cx,
                    )
                    .aria_label(format!("Copy path: {caption}"))
                    .flex_none()
                    .h(px(27.))
                    .w(px(82.))
                    .justify_center()
                    .px_2()
                    .border_color(rgb(p.border))
                    .child(
                        label(
                            if state.copied == Some(index) {
                                "Copied"
                            } else {
                                "Copy path"
                            },
                            p.text,
                        )
                        .text_size(px(12.)),
                    ),
                );
            }
            body = body.child(row);
        }
        if total > shown {
            body = body.child(label(
                format!(
                    "{} additional issues without retained path details",
                    total - shown
                ),
                p.dim,
            ));
        }
    }
    let caption = coverage_summary(scan).unwrap_or_else(|| "Folder scan details".into());
    let snapshot = std::sync::Arc::downgrade(scan);
    let feedback = if state.summary_copied {
        "Summary copied without paths."
    } else if state.copied.is_some() {
        "Path copied to clipboard."
    } else {
        "Read-only scan report"
    };
    let overlay = div().id("scan-coverage-layer").absolute().inset_0().occlude()
        .bg(rgb(0).alpha(if this.dark { 0.63 } else { 0.40 }))
        .flex().items_center().justify_center().p_4()
        .child(panel(p).id("scan-coverage-dialog").role(Role::Dialog)
            .aria_label("Folder scan details").w_full().max_w(px(660.)).max_h_full().shadow_lg()
            .child(heading("Scan details", p))
            .child(label(caption, p.text))
            .child(label("Only indexed files contribute to the totals. Unvisited paths and their contents are unknown.", p.muted))
            .when(scan.coverage.permission_denied > 0, |card| card.child(label(
                "Some locations need read permission. Pira has not changed permissions.", p.muted)))
            .when(scan.error_count > 0, |card| card.child(label(
                format!("{} path samples retained · up to 32 per cause", scan.coverage.samples.len()), p.dim)))
            .child(div().flex().min_h_0().child(body).child(
                super::files_interactions::named_scrollbar("scan-coverage-scrollbar", state.scroll.clone(), p)))
            .child(div().flex().items_center().justify_between().gap_2()
                .border_t_1().border_color(rgb(p.border)).pt_2()
                .child(label(feedback, p.muted).text_size(px(12.)).flex_1().min_w_0().truncate()
                    .id("scan-coverage-feedback").role(Role::Status).aria_label(feedback))
                .child(coverage_control("copy-scan-summary", &state.copy_summary, p, move |this, _, cx| {
                    if this.scan_coverage_dialog.is_some()
                        && this.cancel.is_none()
                        && let (Some(old), Some(current)) = (snapshot.upgrade(), this.scan.as_ref())
                        && std::sync::Arc::ptr_eq(&old, current)
                    {
                        let summary = shareable_scan_summary(current);
                        cx.write_to_clipboard(ClipboardItem::new_string(summary));
                        if let Some(dialog) = &mut this.scan_coverage_dialog {
                            dialog.copied = None;
                            dialog.summary_copied = true;
                        }
                        cx.notify();
                    }
                }, cx).aria_label("Copy scan summary without paths").flex_none().h(px(32.)).px_3().border_color(rgb(p.border))
                    .child(label("Copy summary", p.text)))
                .child(coverage_control("close-scan-coverage", &state.close, p, close_coverage, cx)
                    .aria_label("Close scan details").h(px(32.)).bg(rgb(p.button)).px_4().child(label("Close", p.button_text).font_weight(FontWeight::MEDIUM)))));
    super::motion::modal(overlay, "scan-coverage-enter", this, cx)
}

pub(super) fn coverage_summary(scan: &Scan) -> Option<String> {
    if scan_reasons(scan).is_empty() {
        return None;
    }
    let mut summary = "Partial scan".to_owned();
    if scan.error_count > 0 {
        summary.push_str(&format!(
            " · {} read {}",
            scan.error_count,
            if scan.error_count == 1 {
                "issue"
            } else {
                "issues"
            }
        ));
    }
    if scan.cancelled {
        summary.push_str(" · stopped");
    } else if scan.truncated {
        summary.push_str(" · limit reached");
    }
    Some(summary)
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
        assert_eq!(
            coverage_summary(&scan_with_errors(5, 5)).as_deref(),
            Some("Partial scan · 5 read issues")
        );
    }

    #[test]
    fn groups_have_exact_counts_and_only_safe_paths_are_copyable() {
        let mut scan = scan_with_errors(10, 6);
        scan.coverage.changed_during_scan = 2;
        assert_eq!(issue_groups(&scan).map(|(_, _, count)| count), [6, 2, 2]);
        let root = std::env::temp_dir();
        assert_eq!(
            issue_full_path(&root, Some(Path::new("sample/file"))),
            Some(root.join("sample/file"))
        );
        assert_eq!(
            issue_full_path(&root, Some(Path::new(""))),
            Some(root.clone())
        );
        assert_eq!(issue_full_path(&root, Some(Path::new("../outside"))), None);
        assert_eq!(issue_full_path(&root, None), None);
        assert_eq!(
            issue_full_path(Path::new("relative"), Some(Path::new("file"))),
            None
        );
    }

    #[test]
    fn shared_summary_does_not_contain_paths_or_raw_errors() {
        let mut scan = scan_with_errors(10, 6);
        scan.root = PathBuf::from("/private/sensitive-root");
        scan.errors
            .push("sensitive error /private/sensitive-root".into());
        scan.coverage.changed_during_scan = 2;
        scan.coverage.samples.push(pira_core::scan::ScanIssue {
            kind: IssueKind::Other,
            relative_path: Some(PathBuf::from("sensitive-file")),
        });
        scan.logical_bytes = u64::MAX;
        scan.directories = 3;
        scan.skipped_links = 4;
        scan.excluded_directories = 5;
        scan.cancelled = true;
        let output = shareable_scan_summary(&scan);
        assert!(!output.contains("sensitive"));
        assert!(output.contains("paths omitted"));
        assert!(output.contains("Logical bytes indexed: 18446744073709551615"));
        assert!(output.contains("No read permission: 6"));
        assert!(output.contains("Path changed during scan: 2"));
        assert!(output.contains("Other read errors: 2"));
        assert!(output.contains("Links skipped: 4"));
        assert!(output.contains("Directories excluded: 5"));
        assert!(output.contains("Stopped early: yes"));
        assert!(output.contains("Scan limit reached: no"));
    }

    #[test]
    fn long_issue_path_preview_keeps_leaf_and_exact_identity_separate() {
        let relative = PathBuf::from(
            ".local/share/containers/storage/overlay/abc1234567890/deeper/very-long-folder/گزارش-final.txt",
        );
        let preview = issue_path_preview(Some(&relative));
        assert!(preview.starts_with("\u{2066}.local/share/contai"));
        assert!(preview.contains('…'));
        assert!(preview.ends_with("گزارش-final.txt\u{2069}"));
        assert_ne!(preview, issue_path_label(Some(&relative)));
        let root = std::env::temp_dir();
        assert_eq!(
            issue_full_path(&root, Some(&relative)),
            Some(root.join(&relative))
        );
        let short = Path::new("گزارش.txt");
        assert_eq!(
            issue_path_preview(Some(short)),
            issue_path_label(Some(short))
        );
        assert_eq!(
            issue_path_preview(Some(Path::new("../outside"))),
            "Path not reported"
        );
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
    fn reviewed_file_subject_distinguishes_names_and_keeps_exact_identity() {
        let path = Path::new("/fixture/مشاهده-very-long-reviewed-filename-final.zip");
        let (visible, exact) = reviewed_file_subject(path);
        assert!(visible.contains("…"));
        assert!(visible.contains("final.zip"));
        assert_eq!(
            exact,
            typography::path_label(Path::new("مشاهده-very-long-reviewed-filename-final.zip"))
        );
        let (short, exact) = reviewed_file_subject(Path::new("/fixture/گزارش.txt"));
        assert_eq!(short, exact);
        assert_eq!(exact, typography::path_label(Path::new("گزارش.txt")));
        let (_, escaped) = reviewed_file_subject(Path::new("/fixture/test\u{202e}.zip"));
        assert!(escaped.contains("<U+202E>"));
    }

    #[test]
    fn review_failure_preserves_diagnostic_and_next_step() {
        let message = file_review_error(&"fixture permission changed");
        assert!(message.starts_with(
            "No file moved. Check the file and its permissions before reviewing again."
        ));
        assert!(message.contains("Details:"));
        assert!(message.contains("fixture permission changed"));
    }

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
