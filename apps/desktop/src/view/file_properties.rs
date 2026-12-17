//! Shared metadata and opt-in plain-text preview for indexed local files.
use super::{FullPathTip, Palette, heading, indexed_modified, label, panel};
use crate::{
    table_order, typography,
    workspace::{FileInspection, FilePreview, Workspace},
};
use gpui::{
    ClipboardItem, Context, Div, FocusHandle, FontWeight, Role, Window, div, prelude::*, px, rgb,
    transparent_black,
};
use pira_core::{file_preview, human_bytes, scan::Entry};
use std::path::Path;

pub(super) fn open(
    this: &mut Workspace,
    entry: Entry,
    return_focus: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    this.file_inspection = Some(FileInspection {
        entry,
        return_focus,
        copied: false,
        preview: FilePreview::Idle,
    });
    this.inspector_epoch = this.inspector_epoch.wrapping_add(1);
    window.focus(&this.inspector_close_focus, cx);
    cx.notify();
}

pub(super) fn close(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if let Some(details) = this.file_inspection.take() {
        window.focus(details.return_focus.as_ref().unwrap_or(&this.focus), cx);
        cx.notify();
    }
}

fn exact_clipboard_text(path: &Path) -> Option<String> {
    path.to_str().map(str::to_owned)
}

pub(super) fn can_copy(path: &Path) -> bool {
    path.to_str().is_some()
}

pub(super) fn copy_path(path: &Path, cx: &mut Context<Workspace>) -> bool {
    if let Some(text) = exact_clipboard_text(path) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    } else {
        false
    }
}

fn preview(this: &mut Workspace, cx: &mut Context<Workspace>) {
    let Some(details) = this.file_inspection.as_mut() else {
        return;
    };
    if !matches!(details.preview, FilePreview::Idle)
        || file_preview::eligibility(&details.entry).is_err()
    {
        return;
    }
    let entry = details.entry.clone();
    details.preview = FilePreview::Loading;
    let epoch = this.inspector_epoch;
    let read = cx.background_spawn(async move { file_preview::read(&entry) });
    cx.spawn(async move |weak, cx| {
        let result = read.await;
        let _ = weak.update(cx, |this, cx| {
            if this.inspector_epoch == epoch
                && let Some(details) = this.file_inspection.as_mut()
            {
                details.preview = FilePreview::Finished(result);
                cx.notify();
            }
        });
    })
    .detach();
    cx.notify();
}

fn allow_preview_control(details: &FileInspection) -> bool {
    matches!(details.preview, FilePreview::Idle)
        && file_preview::eligibility(&details.entry).is_ok()
}

pub(super) fn cycle_focus(
    this: &Workspace,
    previous: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(details) = this.file_inspection.as_ref() else {
        return;
    };
    let mut controls = Vec::with_capacity(3);
    controls.push(&this.inspector_close_focus);
    if can_copy(&details.entry.path) {
        controls.push(&this.inspector_copy_focus);
    }
    if allow_preview_control(details) {
        controls.push(&this.inspector_preview_focus);
    }
    let next = match controls.iter().position(|handle| handle.is_focused(window)) {
        Some(index) if previous => (index + controls.len() - 1) % controls.len(),
        Some(index) => (index + 1) % controls.len(),
        None if previous => controls.len() - 1,
        None => 0,
    };
    window.focus(controls[next], cx);
}

fn control(
    id: &'static str,
    text: &'static str,
    focus: &FocusHandle,
    p: Palette,
    cx: &Context<Workspace>,
    handler: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut Window, &mut Context<Workspace>) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(text)
        .track_focus(focus)
        .tab_index(0)
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |s| s.border_color(rgb(p.focus)))
        .cursor_pointer()
        .rounded(px(7.))
        .px_3()
        .py_2()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(p.active))
        .text_color(rgb(p.text))
        .hover(|s| s.opacity(0.88))
        .active(|s| s.opacity(0.72))
        .on_click(cx.listener(handler))
        .child(text)
}

fn fact(name: &'static str, value: String, p: Palette) -> Div {
    div()
        .flex_1()
        .min_w(px(165.))
        .child(label(name, p.dim))
        .child(
            label(value, p.text)
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(typography::tabular()),
        )
}

pub(super) fn dialog(
    this: &Workspace,
    details: &FileInspection,
    window_height: gpui::Pixels,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let entry = &details.entry;
    let logical = format!("{} bytes", entry.bytes);
    let allocated = entry.allocated.map_or_else(
        || "Unavailable".into(),
        |n| format!("{} · {n} bytes", human_bytes(n)),
    );
    let path = typography::path_label(&entry.path);
    let tooltip = path.clone();
    div().id("file-properties-layer").absolute().inset_0().occlude()
        .bg(rgb(0x000000).alpha(if this.dark { 0.63 } else { 0.40 }))
        .flex().items_center().justify_center().p_4()
        .child(div().id("file-properties-dialog").role(Role::Dialog)
            .aria_label("File properties").w_full().max_w(px(580.))
            .max_h((window_height - px(32.)).max(px(1.))).overflow_y_scroll()
            .child(panel(p).w_full().shadow_lg()
                .child(div().flex().items_center().justify_between().gap_2()
                    .child(heading("File properties", p))
                    .child(control("close-file-details", "Close", &this.inspector_close_focus, p, cx,
                        |this, _, window, cx| close(this, window, cx))))
                .child(label("From last scan · category based on extension", p.muted))
                .child(div().flex().flex_col().gap_1()
                    .child(label("Path", p.dim))
                    .child(div().flex().gap_2().items_center()
                        .child(label(path, p.text).id("inspected-path").truncate()
                            .min_w_0().flex_1()
                            .tooltip(move |_, cx| cx.new(|_| FullPathTip { value: tooltip.clone(), palette: p }).into()))
                        .when(can_copy(&entry.path), |row| row.child(control(
                            "copy-inspected-path", if details.copied { "Copied" } else { "Copy path" },
                            &this.inspector_copy_focus, p, cx,
                            |this, _, _, cx| {
                                if let Some(details) = this.file_inspection.as_mut() {
                                    details.copied = copy_path(&details.entry.path, cx);
                                    cx.notify();
                                }
                            },
                        ))))
                    .when(!can_copy(&entry.path), |row| row.child(label(
                        "This path contains non-Unicode bytes and cannot be copied exactly as text.", p.muted,
                    ))))
                .child(div().flex().flex_wrap().gap_3()
                    .child(fact("Category", table_order::category_label(entry.category).into(), p))
                    .child(fact("Logical size", logical, p))
                    .child(fact("Allocated on disk", allocated, p))
                    .child(fact("Modified", indexed_modified(entry.modified_secs), p)))
                .child(preview_panel(this, details, p, cx))))
}

fn preview_panel(
    this: &Workspace,
    details: &FileInspection,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    let section = div()
        .flex()
        .flex_col()
        .gap_2()
        .pt_3()
        .border_t_1()
        .border_color(rgb(p.border))
        .child(label("Preview", p.text).font_weight(FontWeight::SEMIBOLD));
    match &details.preview {
        FilePreview::Idle => match file_preview::eligibility(&details.entry) {
            Ok(()) => section
                .child(label(
                    "Read this file only when you request a preview.",
                    p.muted,
                ))
                .child(div().flex().child(control(
                    "load-file-preview",
                    "Load text preview",
                    &this.inspector_preview_focus,
                    p,
                    cx,
                    |this, _, window, cx| {
                        window.focus(&this.inspector_close_focus, cx);
                        preview(this, cx);
                    },
                ))),
            Err(reason) => section.child(label(reason.message(), p.muted)),
        },
        FilePreview::Loading => section.child(label("Loading text preview…", p.muted)),
        FilePreview::Finished(Err(reason)) => section.child(label(reason.message(), p.muted)),
        FilePreview::Finished(Ok(output)) if output.text.is_empty() => {
            section.child(label("This file is empty.", p.muted))
        }
        FilePreview::Finished(Ok(output)) => section
            .child(
                div()
                    .id("file-preview-text")
                    .max_h(px(166.))
                    .overflow_y_scroll()
                    .p_2()
                    .rounded(px(7.))
                    .bg(rgb(p.active))
                    .child(
                        label(output.text.clone(), p.text)
                            .text_size(px(13.))
                            .line_height(px(19.)),
                    ),
            )
            .when(output.abbreviated, |section| {
                section.child(label("Preview shortened for display.", p.muted))
            }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_modification_is_utc_or_unavailable() {
        assert_eq!(indexed_modified(Some(0)), "1970-01-01 00:00 UTC");
        assert_eq!(indexed_modified(Some(1712345678)), "2024-04-05 19:34 UTC");
        assert_eq!(indexed_modified(Some(u64::MAX)), "Unavailable");
        assert_eq!(indexed_modified(None), "Unavailable");
    }

    #[test]
    fn clipboard_path_keeps_exact_unicode_and_rejects_lossy_conversion() {
        let s = "/synthetic/کوییز-۱-Cafe\u{301}-測.txt";
        assert_eq!(
            exact_clipboard_text(Path::new(s)).unwrap().as_bytes(),
            s.as_bytes()
        );
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let invalid = std::ffi::OsStr::from_bytes(b"/synthetic/\xff");
            assert!(exact_clipboard_text(Path::new(invalid)).is_none());
        }
    }
}
