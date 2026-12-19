//! Actionable empty states. Rendering these cards never starts a scan.
use super::{Palette, action, caption, heading, label, panel, quick_start};
use crate::workspace::{Page, Workspace};
use gpui::{Context, Div, div, prelude::*, px};

pub(super) fn scan_card(page: Page, ready: bool, p: Palette, cx: &Context<Workspace>) -> Div {
    let (title, detail) = match page {
        Page::Files => (
            "Search and sort files",
            "Scan one folder to search by name and sort by size or category. Pira reads file metadata and leaves contents unchanged.",
        ),
        Page::Cleanup => (
            "Find cleanup candidates",
            "Scan a folder to see what you could clean up. Nothing is selected or removed automatically.",
        ),
        Page::Duplicates => (
            "Find matching files",
            "Scan a folder first. Then decide whether to compare file contents for duplicates.",
        ),
        Page::Compare => (
            "Compare two folders",
            "Scan the first folder, then choose a second one. Neither folder will be changed.",
        ),
        _ => (
            "See what’s taking up space",
            "Scan one folder for a breakdown by size and file type. Pira reads metadata without changing your files.",
        ),
    };

    panel(p)
        .child(caption("LOCAL SCAN", p))
        .child(
            heading(title, p)
                .id("start-scan-title")
                .role(gpui::Role::Heading)
                .aria_label(title),
        )
        .child(label(detail, p.muted))
        .when(ready, |card| {
            card.child(div().flex().child(action(
                "start-scan-folder",
                "Scan a folder",
                p,
                true,
                |this, _, _, cx| this.choose(cx),
                cx,
            )))
        })
}

fn route_button(
    page: Page,
    id: &'static str,
    title: &'static str,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    action(
        id,
        title,
        p,
        false,
        move |this, _, window, cx| this.navigate_page(page, window, cx),
        cx,
    )
}

pub(super) fn overview(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    panel(p)
        .child(heading("Start without scanning", p))
        .child(label(
            if cfg!(target_os = "linux") {
                "Browse one folder, see your devices, or open saved data."
            } else {
                "See your devices or open saved data."
            },
            p.muted,
        ))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .when(cfg!(target_os = "linux"), |row| {
                    row.child(route_button(
                        Page::Files,
                        "start-browse-files",
                        "Browse files",
                        p,
                        cx,
                    ))
                })
                .child(route_button(
                    Page::Health,
                    "start-open-health",
                    "Open Health",
                    p,
                    cx,
                ))
                .child(route_button(
                    Page::Catalog,
                    "start-open-catalog",
                    "Open Catalog",
                    p,
                    cx,
                ))
                .child(route_button(
                    Page::Backups,
                    "start-open-backups",
                    "Open Backups",
                    p,
                    cx,
                ))
                .when(this.intro_skipped, |row| {
                    row.child(action(
                        "start-try-sample",
                        "Open sample",
                        p,
                        false,
                        |this, _, window, cx| {
                            quick_start::open(this, quick_start::View::Sample, window, cx);
                        },
                        cx,
                    ))
                }),
        )
}

pub(super) fn files(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let ready = this.cancel.is_none() && !this.picker_open;
    let card = scan_card(Page::Files, ready, p, cx);
    let choices = div().flex().flex_wrap().gap_3();
    #[cfg(target_os = "linux")]
    let choices = choices.child(
        panel(p)
            .flex_1()
            .min_w(px(240.))
            .child(caption("ONE FOLDER AT A TIME", p))
            .child(heading("Browse directly", p))
            .child(label(
                "See names in one folder at a time. No recursive scan; file sizes and categories are not loaded.",
                p.muted,
            ))
            .child(super::live_browse::entry(this, p, cx)),
    );
    choices.child(card.flex_1().min_w(px(240.)))
}
