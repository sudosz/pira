use super::{Palette, action, heading, label, panel};
use crate::{
    remote_browser::{Browse, LocalFile, PAGE_SIZE, RemoteBrowser, Selection, Setup},
    typography,
    workspace::Workspace,
};
use gpui::{Context, Div, div, prelude::*, px, rgb};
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
            "Choose config",
            state.config.as_deref(),
            LocalFile::Config,
        ),
        (
            "remote-pins",
            "Choose known_hosts",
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
                    "Review",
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
                "No saved hosts. Review a profile to save one.",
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
                            .child(full_label(&item.root, p.muted)),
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
                        .child(action(
                            ("remote-bookmark-remove", index),
                            if confirming {
                                "Confirm removal"
                            } else {
                                "Remove bookmark"
                            },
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

fn direct_server(state: &RemoteBrowser, p: Palette, cx: &Context<Workspace>, ready: bool) -> Div {
    let fields = [
        ("Hostname or IP", &state.server_host),
        ("SSH username", &state.server_user),
        ("Port (optional)", &state.server_port),
        ("Starting folder (optional)", &state.input),
    ];
    panel(p)
        .child(heading("SSH / SFTP", p))
        .child(label(
            "Browse one folder at a time. This connection is not saved.",
            p.muted,
        ))
        .child(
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
                        .child(label(title, p.text))
                        .child(input.clone())
                })),
        )
        .child(label(
            "Authentication: use your running SSH agent. No password is stored by Pira.",
            p.muted,
        ))
        .child(label(
            "Host key: choose a known_hosts file with a key you verified independently.",
            p.muted,
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .when(ready, |row| {
                    row.child(action(
                        "server-pins",
                        "Choose host keys",
                        p,
                        false,
                        |this, _, _, cx| this.choose_remote_file(LocalFile::DirectPins, cx),
                        cx,
                    ))
                })
                .child(file_label(state.server_pins.as_deref(), p.muted)),
        )
        .when(ready, |section| {
            section.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(action(
                        "review-direct-server",
                        "Review server",
                        p,
                        true,
                        |this, _, _, cx| this.review_direct_server(cx),
                        cx,
                    ))
                    .child(action(
                        "import-server-config",
                        "Import rclone profile",
                        p,
                        false,
                        |this, _, _, cx| {
                            this.remote.setup = Some(Setup::Import);
                            this.remote.notice = None;
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(action(
                        "cancel-add-server",
                        "Back",
                        p,
                        false,
                        |this, _, _, cx| {
                            this.remote.setup = None;
                            this.remote.notice = None;
                            cx.notify();
                        },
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
        .child(label("Each request lists one folder using the reviewed configuration and host keys. Go back and review again to load changed settings.", p.muted))
        .when(ready, |section| section.child(div().flex().flex_wrap().gap_2()
            .child(action("remote-list", if listed { "Refresh folder" } else { "Connect and list" }, p, true,
                |this, _, _, cx| this.browse_remote(Browse::Current, cx), cx))
            .when(review.can_go_up(), |row| row.child(action("remote-up", "Parent folder", p, false,
                |this, _, _, cx| this.browse_remote(Browse::Parent, cx), cx)))
            .child(action("remote-change", "Back to servers", p, false, |this, _, _, cx| {
                this.remote.change_profile();
                this.remote.setup = None;
                cx.notify();
            }, cx))))
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let state = &this.remote;
    let ready = state.busy.is_none() && !this.picker_open;
    let mut body = div().flex().flex_col().gap_4();
    if let Some(note) = state.busy.or(state.notice) {
        body = body.child(panel(p).child(label(note, p.text)));
    }
    let Some(review) = &state.selection else {
        return match state.setup {
            Some(Setup::Direct) => body.child(direct_server(state, p, cx, ready)),
            Some(Setup::Import) => body
                .child(div().flex().when(ready, |row| row.child(action(
                    "server-back-to-direct", "Back to add server", p, false,
                    |this, _, _, cx| {
                        this.remote.setup = Some(Setup::Direct);
                        this.remote.notice = None;
                        cx.notify();
                    }, cx,
                ))))
                .child(sources(state, p, cx, ready))
                .when(ready && !state.profiles.is_empty(), |body| body.child(profiles(state, p, cx))),
            None => body
                .child(panel(p)
                    .child(heading("Servers", p))
                    .child(label("Connect to an SSH server to browse files over SFTP. No files are changed.", p.muted))
                    .when(ready, |section| section.child(div().flex().child(action(
                        "add-server", "+ Add server", p, true,
                        |this, _, _, cx| {
                            this.remote.setup = Some(Setup::Direct);
                            this.remote.notice = None;
                            cx.notify();
                        }, cx,
                    )))))
                .child(bookmarks(state, p, cx, ready)),
        };
    };
    body = body.child(endpoint(review, p, cx, ready));
    if ready && review.imported() && review.bookmark_label.is_none() && review.items.is_none() {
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
    let mut listing = panel(p).child(heading(
        if items.is_empty() {
            "No entries returned".to_owned()
        } else {
            format!("Entries ({})", items.len())
        },
        p,
    ));
    if items.len() > PAGE_SIZE {
        listing = listing.child(pager(state.page, items.len(), p, cx));
    }
    for (index, item) in items
        .iter()
        .enumerate()
        .skip(state.page * PAGE_SIZE)
        .take(PAGE_SIZE)
    {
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
