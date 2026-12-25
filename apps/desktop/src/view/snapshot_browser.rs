use super::{Palette, action, heading, label, named_action, panel};
use crate::{
    saved_backup::snapshot_browser::{Action, Browser},
    typography,
    workspace::Workspace,
};
use gpui::{Context, Div, FocusHandle, Role, div, prelude::*, rgb};
use pira_core::{backup::BrowseKind, human_bytes};
use std::path::Path;

pub(super) fn browse(
    browser: &Browser,
    close_focus: &FocusHandle,
    p: Palette,
    animate: bool,
    cx: &Context<Workspace>,
) -> Div {
    let ready = browser.pending_folder().is_none();
    let mut card = panel(p)
        .child(named_action("snapshot-browse-close", "Back to snapshots", "Back to snapshots", p, false,
            |this, _, window, cx| this.close_snapshot_browser(window, cx), cx).track_focus(close_focus))
        .child(heading("Browse snapshot", p))
        .child(label("Snapshot metadata only. Files and links are not opened, and no restore or recovery verification is performed.", p.muted))
        .child(label(format!("Snapshot · {}", browser.snapshot), p.dim)
            .id("snapshot-browse-id").role(Role::Group).aria_label(format!("Snapshot ID: {}", browser.snapshot)));
    if let Some(folder) = browser.pending_folder() {
        card = card
            .child(
                label(format!("Reading snapshot folder: {folder}"), p.text)
                    .id("snapshot-browse-status")
                    .role(Role::Status)
                    .aria_label(format!("Reading snapshot folder: {folder}")),
            )
            .child(super::operation_progress::unknown(
                "snapshot-folder-progress",
                "Reading snapshot folder",
                p,
                animate,
            ))
            .child(label(
                "Leaving hides this result. The current metadata request may finish first.",
                p.muted,
            ));
    }
    if let Some((folder, error)) = browser.failure() {
        card = card
            .child(
                label(format!("{error} Requested: {folder}"), p.text)
                    .id("snapshot-browse-error")
                    .role(Role::Status)
                    .aria_label(format!("{error} Requested: {folder}")),
            )
            .child(action(
                "snapshot-browse-retry",
                "Retry folder",
                p,
                false,
                |this, _, window, cx| this.request_snapshot_browse(Action::Retry, window, cx),
                cx,
            ));
    }
    let Some(listing) = browser.listing() else {
        return card;
    };
    card = card
        .child(
            label(typography::path_label(Path::new(&listing.folder)), p.text)
                .id("snapshot-browse-folder")
                .role(Role::Heading)
                .aria_label(format!("Snapshot folder: {}", listing.folder)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .when(ready && browser.can_back(), |row| {
                    row.child(action(
                        "snapshot-browse-back",
                        "Back",
                        p,
                        false,
                        |this, _, window, cx| {
                            this.request_snapshot_browse(Action::Back, window, cx)
                        },
                        cx,
                    ))
                })
                .when(ready && listing.folder != "/", |row| {
                    row.child(action(
                        "snapshot-browse-up",
                        "Up one folder",
                        p,
                        false,
                        |this, _, window, cx| this.request_snapshot_browse(Action::Up, window, cx),
                        cx,
                    ))
                })
                .when(ready, |row| {
                    row.child(action(
                        "snapshot-browse-refresh",
                        "Refresh folder",
                        p,
                        false,
                        |this, _, window, cx| {
                            this.request_snapshot_browse(Action::Refresh, window, cx)
                        },
                        cx,
                    ))
                }),
        )
        .child(
            label(format!("{} entries", listing.entries.len()), p.muted)
                .id("snapshot-browse-count")
                .role(Role::Status)
                .aria_label(format!("{} snapshot entries", listing.entries.len())),
        );
    if listing.entries.is_empty() {
        card = card.child(
            label("This snapshot folder is empty.", p.muted)
                .id("snapshot-browse-empty")
                .role(Role::Status)
                .aria_label("This snapshot folder is empty."),
        );
    }
    for (index, row) in browser.visible() {
        let (kind, detail) = match row.kind {
            BrowseKind::Folder => ("Folder", "Folder".into()),
            BrowseKind::File => (
                "File",
                row.logical_bytes
                    .map_or_else(|| "Size unknown".into(), human_bytes),
            ),
            BrowseKind::SymbolicLink => ("Symbolic link", "Link not followed".into()),
            BrowseKind::Other => ("Other", "Not opened".into()),
        };
        let path = row.path.clone();
        card = card.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .border_t_1()
                .border_color(rgb(p.border))
                .pt_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .id(("snapshot-browse-row", index))
                        .role(Role::Group)
                        .aria_label(format!("{kind}: {} · {}", row.path, detail))
                        .child(
                            label(typography::path_label(Path::new(&row.name)), p.text).truncate(),
                        )
                        .child(label(detail, p.muted)),
                )
                .when(ready && row.kind == BrowseKind::Folder, |row| {
                    row.child(named_action(
                        ("snapshot-browse-child", index),
                        "Open folder",
                        format!("Open snapshot folder: {path}"),
                        p,
                        false,
                        move |this, _, window, cx| {
                            this.request_snapshot_browse(Action::Child(path.clone()), window, cx)
                        },
                        cx,
                    ))
                }),
        );
    }
    if browser.pages() > 1 {
        card = card.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .when(browser.page() > 0, |row| {
                    row.child(action(
                        "snapshot-browse-prev",
                        "Previous entries",
                        p,
                        false,
                        |this, _, _, cx| {
                            if let Some(browser) = &mut this.saved_backup.browser {
                                browser.move_page(-1);
                                cx.notify();
                            }
                        },
                        cx,
                    ))
                })
                .child(
                    label(
                        format!("Page {} of {}", browser.page() + 1, browser.pages()),
                        p.muted,
                    )
                    .id("snapshot-browse-page")
                    .role(Role::Status)
                    .aria_label(format!(
                        "Snapshot entries page {} of {}",
                        browser.page() + 1,
                        browser.pages()
                    )),
                )
                .when(browser.page() + 1 < browser.pages(), |row| {
                    row.child(action(
                        "snapshot-browse-next",
                        "Next entries",
                        p,
                        false,
                        |this, _, _, cx| {
                            if let Some(browser) = &mut this.saved_backup.browser {
                                browser.move_page(1);
                                cx.notify();
                            }
                        },
                        cx,
                    ))
                }),
        );
    }
    card
}
