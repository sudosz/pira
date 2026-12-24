//! Whole-index file size histogram; no extra disk reads or per-render scan.
use super::{Palette, heading, label, panel};
use crate::{
    file_filter::SizeBand,
    folders::Folders,
    workspace::{Page, Workspace},
};
use gpui::{
    Context, Div, FocusHandle, FontWeight, Role, Window, div, prelude::*, px, relative, rgb,
};
use pira_core::{human_bytes, scan::Scan};

fn open_band(
    this: &mut Workspace,
    band: SizeBand,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if this.page != Page::Overview
        || this.scan.is_none()
        || this.picker_open
        || this.scan_coverage_dialog.is_some()
        || this.file_inspection.is_some()
        || this.navigation_palette.is_some()
        || this.quick_start.is_some()
    {
        return;
    }
    #[cfg(target_os = "linux")]
    if this.overview_delete.open() || this.overview_trash.open() {
        return;
    }
    this.navigate_page(Page::Files, window, cx);
    if this.page == Page::Files {
        this.apply_size_band(band, window, cx);
    }
}

pub(super) fn activate(
    row: gpui::Stateful<Div>,
    focus: &FocusHandle,
    handler: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + Clone + 'static,
    cx: &Context<Workspace>,
) -> gpui::Stateful<Div> {
    let click = handler.clone();
    let keyboard = handler.clone();
    let owner = cx.weak_entity();
    row.role(Role::Button)
        .track_focus(focus)
        .tab_index(0)
        .cursor_pointer()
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
            let _ = owner.update(app, |this, cx| handler(this, window, cx));
        })
}

pub(super) fn render(
    this: &Workspace,
    folders: &Folders,
    scan: &Scan,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    let card = panel(p)
        .child(heading("File size distribution", p))
        .child(label(
            "Whole indexed scan · Select a range to view its files.",
            p.muted,
        ))
        .when(
            scan.cancelled || scan.truncated || scan.error_count > 0,
            |card| {
                card.child(label(
                    "Partial results · Unvisited files are not counted.",
                    p.muted,
                ))
            },
        );
    if scan.files.is_empty() {
        return card.child(label("No indexed files to chart.", p.muted));
    }
    let mut rows = div().flex().flex_col().gap_1();
    for band in SizeBand::ALL {
        let index = band as usize;
        let counts = folders.size_bands()[index];
        let fraction = if scan.logical_bytes == 0 {
            0.
        } else {
            (counts.bytes as f64 / scan.logical_bytes as f64).clamp(0., 1.) as f32
        };
        let size = human_bytes(counts.bytes);
        let share = crate::folders::indexed_share(counts.bytes, scan.logical_bytes);
        let noun = if counts.files == 1 { "file" } else { "files" };
        let title = format!(
            "{} · {} indexed {noun} · {size} · {share} of indexed logical bytes",
            band.label(),
            counts.files
        );
        let row = div()
            .id(("size-band", index))
            .h(px(40.))
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .rounded(px(6.))
            .border_1()
            .border_color(gpui::transparent_black())
            .child(
                div()
                    .flex_none()
                    .w(px(122.))
                    .child(label(band.label(), p.text)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .h(px(7.))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(rgb(p.border))
                    .child(
                        div()
                            .h_full()
                            .w(relative(fraction))
                            .rounded(px(4.))
                            .bg(rgb(p.muted)),
                    ),
            )
            .child(
                div()
                    .w(px(90.))
                    .flex_none()
                    .text_right()
                    .child(label(size, p.text).font_weight(FontWeight::MEDIUM)),
            )
            .child(
                div()
                    .w(px(76.))
                    .flex_none()
                    .text_right()
                    .child(label(format!("{} {noun}", counts.files), p.muted)),
            );
        rows = if counts.files == 0 {
            rows.child(row.role(Role::Group).aria_label(title))
        } else {
            rows.child(activate(
                row.aria_label(format!("View {title}"))
                    .hover(move |style| style.bg(rgb(p.active)))
                    .focus_visible(move |style| style.border_color(rgb(p.focus))),
                &this.size_band_focus[index],
                move |this, window, cx| open_band(this, band, window, cx),
                cx,
            ))
        };
    }
    card.child(rows).child(label(
        "Bars show each range’s share of indexed logical bytes, not reclaimable space.",
        p.dim,
    ))
}

pub(super) fn active_filter(
    this: &Workspace,
    band: SizeBand,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    let row = div()
        .id("clear-file-size-band")
        .aria_label(format!("Clear size filter: {}", band.label()))
        .flex()
        .items_center()
        .gap_2()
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
        .child(label(format!("Size: {}", band.label()), p.text).font_weight(FontWeight::MEDIUM))
        .child(activate(
            row,
            &this.size_band_clear_focus,
            |this, window, cx| this.clear_size_band(window, cx),
            cx,
        ))
}
