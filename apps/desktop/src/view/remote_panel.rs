use super::{Palette, action, heading, label, named_action, panel};
use crate::{
    remote_browser::{Browse, LocalFile, PAGE_SIZE, RemoteBrowser, Selection, Setup},
    typography,
    workspace::Workspace,
};
use gpui::{Context, Div, FocusHandle, Focusable, Role, Window, div, prelude::*, px, rgb};
use pira_core::human_bytes;
use std::path::Path;

// GPUI won't wrap an unbroken hostname or filename. Never truncate a reviewed
// endpoint or directory to a prefix: its distinguishing part may be at the end.
fn full_label(text: &str, color: u32) -> Div {
    let escaped = text
        .replace('\u{2028}', "<U+2028>")
        .replace('\u{2029}', "<U+2029>");
    let chars: Vec<char> = escaped.chars().collect();
    let lines = chars
        .chunks(40)
        .map(|chunk| typography::path_label(Path::new(&chunk.iter().collect::<String>())))
        .collect::<Vec<_>>();
    label(lines.join("\n"), color)
}

fn file_label(path: Option<&Path>, color: u32) -> Div {
    let display = path
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Not selected".into());
    full_label(&display, color)
}

fn pager(page: usize, count: usize, p: Palette, cx: &Context<Workspace>) -> Div {
    let pages = count.div_ceil(PAGE_SIZE);
    div()
        .flex()
        .gap_2()
        .items_center()
        .when(page > 0, |row| {
            row.child(action(
                "remote-prev",
                "Previous",
                p,
                false,
                |this, _, _, cx| {
                    this.remote.page = this.remote.page.saturating_sub(1);
                    cx.notify();
                },
                cx,
            ))
        })
        .child(label(format!("Page {} of {pages}", page + 1), p.muted))
        .when(page + 1 < pages, |row| {
            row.child(action(
                "remote-next",
                "Next",
                p,
                false,
                move |this, _, _, cx| {
                    this.remote.page = (this.remote.page + 1).min(pages - 1);
                    cx.notify();
                },
                cx,
            ))
        })
}

fn sources(state: &RemoteBrowser, p: Palette, cx: &Context<Workspace>, ready: bool) -> Div {
    let mut section = panel(p)
        .child(heading("Local connection files", p))
        .child(label("Choose a trusted rclone config and a known_hosts file verified separately. Listing profiles and reviewing a host stay offline.", p.muted));
    for (id, title, file, kind) in [
        (
            "remote-config",
            "Choose rclone config",
            state.config.as_deref(),
            LocalFile::Config,
        ),
        (
            "remote-pins",
            "Choose host keys",
            state.pins.as_deref(),
            LocalFile::Pins,
        ),
    ] {
        section = section.child(
            div()
                .flex()
                .gap_3()
                .items_center()
                .when(ready, |row| {
                    row.child(action(
                        id,
                        title,
                        p,
                        false,
                        move |this, _, _, cx| this.choose_remote_file(kind, cx),
                        cx,
                    ))
                })
                .child(div().flex_1().min_w_0().child(file_label(file, p.text))),
        );
    }
    section.when(
        ready && state.config.is_some() && state.pins.is_some(),
        |panel| {
            panel.child(div().flex().child(action(
                "remote-profiles",
                "List profiles",
                p,
                true,
                |this, _, _, cx| this.list_remote_profiles(cx),
                cx,
            )))
        },
    )
}

fn profiles(state: &RemoteBrowser, p: Palette, cx: &Context<Workspace>) -> Div {
    let mut section = panel(p)
        .child(heading(
            format!("SFTP profiles ({})", state.profiles.len()),
            p,
        ))
        .child(label(
            "Start at / or enter an absolute folder before reviewing a profile.",
            p.muted,
        ))
        .child(state.input.clone());
    let count = state.profiles.len();
    if count > PAGE_SIZE {
        section = section.child(pager(state.page, count, p, cx));
    }
    for (index, name) in state
        .profiles
        .iter()
        .enumerate()
        .skip(state.page * PAGE_SIZE)
        .take(PAGE_SIZE)
    {
        section = section.child(
            div()
                .flex()
                .gap_3()
                .items_center()
                .border_t_1()
                .border_color(rgb(p.border))
                .pt_2()
                .child(div().flex_1().min_w_0().child(full_label(name, p.text)))
                .child(action(
                    ("remote-review", index),
                    "Review connection",
                    p,
                    false,
                    move |this, _, _, cx| this.review_remote(index, cx),
                    cx,
                )),
        );
    }
    section
}

fn bookmarks(state: &RemoteBrowser, p: Palette, cx: &Context<Workspace>, ready: bool) -> Div {
    let mut section = panel(p)
        .child(heading("Saved hosts", p))
        .child(label("Bookmarks store a name, local references, a reviewed trust fingerprint and a starting folder on this computer. Opening one stays offline.", p.muted))
        .when(ready, |section| section.child(div().flex().child(action(
            "remote-bookmarks-load",
            if state.bookmarks.is_some() { "Reload bookmarks" } else { "Load bookmarks" },
            p, false, |this, _, _, cx| this.load_remote_bookmarks(cx), cx,
        ))));
    if let Some(items) = &state.bookmarks {
        if items.is_empty() {
            section = section.child(label(
                "No saved bookmarks. Add a server and save its bookmark.",
                p.muted,
            ));
        }
        for (index, item) in items.iter().enumerate() {
            let confirming = state.remove_bookmark == Some(index);
            section = section.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(p.border))
                    .pt_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(full_label(&item.label, p.text))
                            .child(full_label(&item.root, p.muted))
                            .when(confirming, |details| details.child(label(
                                "Remove this bookmark from Pira? Server files and connection files stay unchanged.",
                                p.muted,
                            ))),
                    )
                    .when(ready, |row| {
                        row.child(action(
                            ("remote-bookmark-open", index),
                            "Review saved host",
                            p,
                            false,
                            move |this, _, _, cx| this.open_remote_bookmark(index, cx),
                            cx,
                        ))
                        .child(named_action(
                            ("remote-bookmark-remove", index),
                            if confirming {
                                "Remove bookmark"
                            } else {
                                "Remove bookmark…"
                            },
                            format!("{} {}", if confirming { "Remove bookmark" } else { "Remove bookmark…" }, typography::path_label(Path::new(&item.label))),
                            p,
                            false,
                            move |this, _, _, cx| this.remove_remote_bookmark(index, cx),
                            cx,
                        ))
                        .when(confirming, |row| {
                            row.child(action(
                                ("remote-bookmark-cancel", index),
                                "Cancel",
                                p,
                                false,
                                |this, _, _, cx| {
                                    if this.add_server_open() {
                                        return;
                                    }
                                    this.remote.remove_bookmark = None;
                                    cx.notify();
                                },
                                cx,
                            ))
                        })
                    }),
            );
        }
    }
    section
}

fn form_action(
    id: &'static str,
    text: &'static str,
    focus: &FocusHandle,
    p: Palette,
    primary: bool,
    handler: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(text)
        .track_focus(focus)
        .tab_index(0)
        .h(px(34.))
        .flex()
        .items_center()
        .px_3()
        .rounded(px(7.))
        .border_1()
        .border_color(gpui::transparent_black())
        .text_size(px(13.))
        .text_color(rgb(if primary { p.button_text } else { p.text }))
        .bg(rgb(if primary { p.button } else { p.active }))
        .focus_visible(move |style| style.border_color(rgb(p.focus)))
        .hover(|style| style.opacity(0.88))
        .active(|style| style.opacity(0.72))
        .cursor_pointer()
        .on_click(cx.listener(handler))
        .child(text)
}

pub(super) fn add_server_dialog(
    this: &Workspace,
    window_height: gpui::Pixels,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let state = &this.remote;
    let ready = state.busy.is_none() && !this.picker_open;
    div()
        .id("remote-modal-layer")
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgb(0x000000).alpha(if this.dark { 0.63 } else { 0.40 }))
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .child(
            div()
                .id("add-server-dialog")
                .role(Role::Dialog)
                .aria_label("Add server")
                .w_full()
                .max_w(px(580.))
                .max_h((window_height - px(32.)).max(px(1.)))
                .overflow_y_scroll()
                .child(direct_server(
                    state,
                    p,
                    cx,
                    ready,
                    this.motion && !cx.reduce_motion(),
                )),
        )
}

fn direct_server(
    state: &RemoteBrowser,
    p: Palette,
    cx: &Context<Workspace>,
    ready: bool,
    animate: bool,
) -> Div {
    let fields = |fields: [(&str, &gpui::Entity<crate::search_input::SearchInput>); 2]| {
        div()
            .flex()
            .flex_wrap()
            .gap_3()
            .children(fields.into_iter().map(|(title, input)| {
                div()
                    .min_w(px(180.))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(label(title.to_owned(), p.text))
                    .child(input.clone())
            }))
    };
    let advanced = state.server_advanced;
    panel(p)
        .shadow_lg()
        .w_full()
        .child(heading("Add server", p))
        .child(label(
            "Browse files over SFTP using your SSH agent.",
            p.muted,
        ))
        .child(fields([
            ("Hostname or IP", &state.server_host),
            ("SSH username", &state.server_user),
        ]))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .when(ready, |section| {
                    section.child(
                        div().flex().child(
                            div()
                                .id("server-advanced")
                                .role(Role::Button)
                                .aria_label("Advanced connection options")
                                .aria_expanded(advanced)
                                .track_focus(&state.advanced_focus)
                                .tab_index(0)
                                .flex()
                                .items_center()
                                .gap_2()
                                .h(px(34.))
                                .px_2()
                                .rounded(px(7.))
                                .border_1()
                                .border_color(gpui::transparent_black())
                                .text_size(px(13.))
                                .text_color(rgb(p.muted))
                                .cursor_pointer()
                                .hover(move |style| style.bg(rgb(p.active)))
                                .focus_visible(move |style| style.border_color(rgb(p.focus)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.remote.server_advanced = !this.remote.server_advanced;
                                    cx.notify();
                                }))
                                .child(if advanced { "▾" } else { "▸" })
                                .child("Advanced"),
                        ),
                    )
                })
                .when(advanced, |section| {
                    section.child(fields([
                        ("Port (optional)", &state.server_port),
                        ("Starting folder (optional)", &state.input),
                    ]))
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(label("Server identity", p.text))
                .child(label(
                    "Use a known_hosts file with a key you verified independently.",
                    p.muted,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .when(ready, |row| {
                            row.child(form_action(
                                "server-pins",
                                "Choose host keys",
                                &state.keys_focus,
                                p,
                                false,
                                |this, _, _, cx| this.choose_remote_file(LocalFile::DirectPins, cx),
                                cx,
                            ))
                        })
                        .when_some(state.server_pins.as_deref(), |row, pins| {
                            row.child(file_label(pins.file_name().map(Path::new), p.muted))
                        }),
                ),
        )
        .when_some(state.busy.or(state.notice), |section, message| {
            section.child(
                label(message, p.text)
                    .id("remote-server-status")
                    .role(Role::Status)
                    .aria_label(message),
            )
        })
        .when_some(state.busy, |section, work| {
            section.child(super::operation_progress::unknown(
                "remote-connect-progress",
                work,
                p,
                animate,
            ))
        })
        .when(ready, |section| {
            section.child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .flex_wrap()
                    .gap_2()
                    .child(form_action(
                        "cancel-add-server",
                        "Cancel",
                        &state.cancel_server_focus,
                        p,
                        false,
                        |this, _, window, cx| this.close_add_server(window, cx),
                        cx,
                    ))
                    .child(form_action(
                        "review-direct-server",
                        "Review server",
                        &state.review_server_focus,
                        p,
                        true,
                        |this, _, _, cx| this.review_direct_server(cx),
                        cx,
                    )),
            )
        })
}

fn endpoint(review: &Selection, p: Palette, cx: &Context<Workspace>, ready: bool) -> Div {
    let host = review.connection.host();
    let port = review.connection.port();
    let endpoint = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let listed = review.items.is_some();
    panel(p)
        .child(heading(if listed { "Read-only directory" } else { "Review connection" }, p))
        .child(full_label(&format!("Profile: {}", review.profile), p.muted))
        .when_some(review.bookmark_label.as_deref(), |section, saved| section.child(full_label(&format!("Saved host: {saved}"), p.muted)))
        .child(full_label(&format!("Host: {endpoint}"), p.text))
        .child(full_label(&format!("Username: {}", review.connection.user()), p.text))
        .child(full_label(&format!("Folder: {}", review.folder), p.text))
        .when(!listed && !review.imported() && review.bookmark_label.is_none(), |section| section.child(label(
            "Reviewed offline. Connect to list files, or save this host for later.",
            p.muted,
        )))
        .child(label("Each request lists one folder using the reviewed configuration and host keys. Go back and review again to load changed settings.", p.muted))
        .when(ready, |section| section.child(div().flex().flex_wrap().gap_2()
            .child(action("remote-list", if listed { "Refresh folder" } else { "Connect and browse" }, p, true,
                |this, _, _, cx| this.browse_remote(Browse::Current, cx), cx))
            .when(review.can_go_back(), |row| row.child(action("remote-history-back", "Back", p, false,
                |this, _, _, cx| this.browse_remote(Browse::Back, cx), cx)))
            .when(review.can_go_forward(), |row| row.child(action("remote-history-forward", "Forward", p, false,
                |this, _, _, cx| this.browse_remote(Browse::Forward, cx), cx)))
            .when(review.can_go_up(), |row| row.child(action("remote-up", "Parent folder", p, false,
                |this, _, _, cx| this.browse_remote(Browse::Parent, cx), cx)))
            .child(action("remote-change", "Back to servers", p, false, |this, _, _, cx| {
                this.remote.change_profile(cx);
                this.remote.setup = None;
                cx.notify();
            }, cx))))
}

fn known_bytes(value: Option<u64>, files: usize, unknown: usize) -> String {
    if files == 0 {
        return "0 B".into();
    }
    if unknown == files {
        return "Unknown".into();
    }
    value
        .map(human_bytes)
        .unwrap_or_else(|| "Exceeds supported range".into())
}

fn folder_summary(items: &[crate::remote_browser::Item], p: Palette) -> Div {
    let summary = crate::remote_browser::loaded_summary(items);
    let totals = &summary.totals;
    let description = format!(
        "{} {} · {} {} · {} unknown sizes",
        summary.folders,
        if summary.folders == 1 {
            "folder"
        } else {
            "folders"
        },
        totals.files,
        if totals.files == 1 { "file" } else { "files" },
        totals.unknown
    );
    let size = format!(
        "Known logical size: {}",
        known_bytes(totals.known_bytes, totals.files, totals.unknown)
    );
    let mut card = div().flex().flex_col().gap_2().px_3().py_2()
        .border_1().border_color(rgb(p.border)).rounded(px(8.))
        .child(heading("This folder", p))
        .child(label(description.clone(), p.text).id("remote-summary-count")
            .role(Role::Status).aria_label(description))
        .child(label(size.clone(), p.text).id("remote-summary-size").role(Role::Status).aria_label(size))
        .child(label("Immediate entries from the last listing, including all loaded pages; no folder contents, allocated capacity, or cleanup estimates.", p.muted));
    if summary.excluded > 0 {
        card = card.child(label(
            format!(
                "{} invalid or ambiguous names excluded from these totals.",
                summary.excluded
            ),
            p.muted,
        ));
    }
    if !summary.categories.is_empty() {
        card = card.child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(label("Type (filename hint)", p.dim).flex_1())
                .child(label("Files", p.dim).w(px(66.)))
                .child(label("Known size", p.dim).w(px(135.))),
        );
        for (category, row) in summary.categories {
            let type_name = crate::table_order::category_label(category);
            let bytes = known_bytes(row.known_bytes, row.files, row.unknown);
            let count = format!("{}", row.files);
            card = card.child(
                div()
                    .id(("remote-summary-category", category as usize))
                    .role(Role::Group)
                    .aria_label(format!(
                        "{type_name}: {count} {}, known size {bytes}, {} unknown sizes",
                        if row.files == 1 { "file" } else { "files" },
                        row.unknown
                    ))
                    .flex()
                    .items_center()
                    .gap_3()
                    .border_t_1()
                    .border_color(rgb(p.border))
                    .pt_1()
                    .child(label(type_name, p.text).flex_1())
                    .child(label(count, p.text).w(px(66.)))
                    .child(label(bytes, p.text).w(px(135.))),
            );
        }
    }
    card
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let state = &this.remote;
    let modal = this.add_server_open();
    // Keep the underlying server list and its controls laid out as before.
    // Modal input is routed separately by the workspace.
    let ready = modal || (state.busy.is_none() && !this.picker_open);
    let mut body = div().flex().flex_col().gap_4();
    if let Some(note) = state.busy.or(state.notice).filter(|_| !modal) {
        body = body.child(
            panel(p)
                .child(label(note, p.text))
                .when(state.busy.is_some(), |card| {
                    card.child(super::operation_progress::unknown(
                        "remote-operation-progress",
                        note,
                        p,
                        this.motion && !cx.reduce_motion(),
                    ))
                }),
        );
    }
    let Some(review) = &state.selection else {
        return match state.setup {
            Some(Setup::Import) => body
                .child(div().flex().when(ready, |row| row.child(action(
                    "server-back-from-import", "Back to servers", p, false,
                    |this, _, _, cx| {
                        this.remote.setup = None;
                        this.remote.notice = None;
                        cx.notify();
                    }, cx,
                ))))
                .child(sources(state, p, cx, ready))
                .when(ready && !state.profiles.is_empty(), |body| body.child(profiles(state, p, cx))),
            None | Some(Setup::Direct) => body
                .child(panel(p)
                    .child(heading("Servers", p))
                    .child(label("Connect to an SSH server to browse files over SFTP. No files are changed.", p.muted))
                    .when(ready, |section| section.child(
                        div().flex().flex_wrap().items_center().gap_2()
                            .child(form_action(
                                "add-server", "+ Add server", &state.add_server_focus, p, true,
                                |this, _, window, cx| {
                                    if this.add_server_open() {
                                        return;
                                    }
                                    this.remote.setup = Some(Setup::Direct);
                                    this.remote.notice = None;
                                    window.focus(&this.remote.server_host.read(cx).focus_handle(cx), cx);
                                    cx.notify();
                                }, cx,
                            ))
                            .child(form_action(
                                "import-server-config", "Import rclone profile", &state.import_focus, p, false,
                                |this, _, _, cx| {
                                    if this.add_server_open() {
                                        return;
                                    }
                                    this.remote.setup = Some(Setup::Import);
                                    this.remote.notice = None;
                                    cx.notify();
                                }, cx,
                            )),
                    )))
                .child(bookmarks(state, p, cx, ready)),
        };
    };
    body = body.child(endpoint(review, p, cx, ready));
    if ready && review.bookmark_label.is_none() && review.items.is_none() {
        body = body.child(
            panel(p)
                .child(heading("Save this host", p))
                .child(full_label(
                    &format!("Bookmark root: {}", review.root),
                    p.muted,
                ))
                .child(state.bookmark_name.clone())
                .child(div().flex().child(action(
                    "remote-bookmark-save",
                    "Save bookmark",
                    p,
                    false,
                    |this, _, _, cx| this.save_remote_bookmark(cx),
                    cx,
                ))),
        );
    }
    let Some(items) = &review.items else {
        return body;
    };
    let count = state.visible_entries(items);
    let filtered = state.has_listing_filter();
    let count_text = if filtered {
        format!("Matches ({count} of {})", items.len())
    } else if items.is_empty() {
        "No entries returned".to_owned()
    } else {
        format!("Entries ({})", items.len())
    };
    let mut listing = panel(p).child(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                heading(count_text.clone(), p)
                    .id("remote-result-count")
                    .role(Role::Status)
                    .aria_label(count_text)
                    .flex_1(),
            )
            .child(action(
                "remote-folder-summary",
                if state.summary_open {
                    "Hide folder summary"
                } else {
                    "Folder summary"
                },
                p,
                false,
                |this, _, _, cx| {
                    this.remote.summary_open = !this.remote.summary_open;
                    cx.notify();
                },
                cx,
            )),
    );
    if state.summary_open {
        listing = listing.child(folder_summary(items, p));
    }
    if !items.is_empty() || filtered {
        listing = listing.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(state.listing_query.clone()))
                .when(filtered, |row| {
                    row.child(action(
                        "clear-remote-filter",
                        "Clear filter",
                        p,
                        false,
                        |this, _, window, cx| {
                            this.remote.clear_listing_filter(cx);
                            window.focus(&this.remote.listing_query.read(cx).focus_handle(cx), cx);
                        },
                        cx,
                    ))
                }),
        );
    }
    if filtered && count == 0 {
        listing = listing.child(label("No matches in this folder.", p.muted));
    }
    if count > PAGE_SIZE {
        listing = listing.child(pager(state.page, count, p, cx));
    }
    for (index, item) in state.page_entries(items) {
        let mut row = div()
            .flex()
            .gap_3()
            .items_center()
            .border_t_1()
            .border_color(rgb(p.border))
            .pt_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(file_label(Some(Path::new(&item.name)), p.text)),
            );
        if item.child(&review.folder).is_some() {
            row = row.child(action(
                ("remote-open", index),
                "Open folder",
                p,
                false,
                move |this, _, _, cx| this.browse_remote(Browse::Child(index), cx),
                cx,
            ));
        } else if item.directory {
            row = row.child(label("Folder unavailable", p.dim));
        } else {
            row = row.child(label(
                item.bytes
                    .map(human_bytes)
                    .unwrap_or_else(|| "Size unknown".into()),
                p.muted,
            ));
        }
        listing = listing.child(row);
    }
    body.child(listing)
}
