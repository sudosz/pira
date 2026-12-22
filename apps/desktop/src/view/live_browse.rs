//! One explicitly opened folder tree, separate from indexed Files.
use super::{Palette, action, chart_button, file_properties, heading, label, panel};
use crate::{
    folders::{FolderStep, FolderTrail},
    typography,
    workspace::{Page, Workspace},
};
use gpui::{Context, Div, PathPromptOptions, ScrollHandle, Window, div, prelude::*, px, rgb};
use pira_core::live_browse::{Kind, Listing, ROW_LIMIT, Root};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Default)]
pub(crate) struct Browse {
    location: Option<(PathBuf, Arc<Root>)>,
    relative: PathBuf,
    history: FolderTrail,
    listing: Option<Listing>,
    pending: bool,
    unavailable: bool,
    epoch: u64,
    list_serial: u64,
    scroll: ScrollHandle,
    copied_path: Option<PathBuf>,
}

impl Browse {
    pub(crate) fn active(&self) -> bool {
        self.location.is_some()
    }

    pub(crate) fn close(&mut self) {
        *self = Self {
            epoch: self.epoch.wrapping_add(1),
            ..Self::default()
        };
    }
}

pub(super) fn choose(this: &mut Workspace, cx: &mut Context<Workspace>) {
    if this.picker_open || this.live_browse.pending {
        return;
    }
    let epoch = this.live_browse.epoch;
    this.picker_open = true;
    cx.notify();
    let picker = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Choose a folder to browse without scanning".into()),
    });
    cx.spawn(async move |weak, cx| {
        let choice = picker.await;
        let _ = weak.update(cx, |this, cx| {
            this.picker_open = false;
            if this.page == Page::Files
                && this.live_browse.epoch == epoch
                && let Ok(Ok(Some(paths))) = choice
                && let Some(path) = paths.into_iter().next()
            {
                open(this, path, cx);
            }
            cx.notify();
        });
    })
    .detach();
}

fn open(this: &mut Workspace, path: PathBuf, cx: &mut Context<Workspace>) {
    this.live_browse.pending = true;
    this.live_browse.unavailable = false;
    let epoch = this.live_browse.epoch;
    let task = cx.background_spawn(async move {
        Root::open(&path).and_then(|root| {
            let result = root.list(Path::new(""))?;
            Ok((path, Arc::new(root), result))
        })
    });
    cx.spawn(async move |weak, cx| {
        let result = task.await;
        let _ = weak.update(cx, |this, cx| {
            let browse = &mut this.live_browse;
            if this.page != Page::Files || browse.epoch != epoch {
                return;
            }
            browse.pending = false;
            match result {
                Ok((path, root, listing)) => {
                    browse.location = Some((path, root));
                    browse.relative.clear();
                    browse.history = FolderTrail::default();
                    browse.list_serial = browse.list_serial.wrapping_add(1);
                    browse.scroll = ScrollHandle::new();
                    browse.copied_path = None;
                    browse.listing = Some(listing);
                }
                Err(_) => browse.unavailable = true,
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

#[derive(Clone, Copy)]
enum Navigation {
    Visit,
    History(FolderStep),
}

fn visit(this: &mut Workspace, relative: PathBuf, cx: &mut Context<Workspace>) {
    navigate(this, relative, Navigation::Visit, cx);
}

pub(super) fn step(
    this: &mut Workspace,
    direction: FolderStep,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let browse = &this.live_browse;
    if browse.pending {
        return;
    }
    let Some(relative) = browse.history.step_target(direction).flatten() else {
        return;
    };
    let relative = relative.to_path_buf();
    window.focus(&this.focus, cx);
    navigate(this, relative, Navigation::History(direction), cx);
}

pub(super) fn up(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let browse = &this.live_browse;
    if browse.pending {
        return;
    }
    let Some(parent) = browse.relative.parent().map(Path::to_path_buf) else {
        return;
    };
    window.focus(&this.focus, cx);
    visit(this, parent, cx);
}

fn navigate(
    this: &mut Workspace,
    relative: PathBuf,
    navigation: Navigation,
    cx: &mut Context<Workspace>,
) {
    let browse = &mut this.live_browse;
    let Some((_, root)) = browse.location.as_ref() else {
        return;
    };
    if browse.pending {
        return;
    }
    let root = Arc::clone(root);
    browse.pending = true;
    browse.unavailable = false;
    let epoch = browse.epoch;
    let task = cx.background_spawn(async move {
        let result = root.list(&relative);
        (relative, result)
    });
    cx.spawn(async move |weak, cx| {
        let (relative, result) = task.await;
        let _ = weak.update(cx, |this, cx| {
            let browse = &mut this.live_browse;
            if this.page != Page::Files || browse.epoch != epoch {
                return;
            }
            browse.pending = false;
            match result {
                Ok(listing) => {
                    if browse.relative != relative {
                        let previous = Some(browse.relative.clone());
                        match navigation {
                            Navigation::Visit => browse.history.visit(previous),
                            Navigation::History(direction) => {
                                let advanced = browse.history.step(direction, previous).flatten();
                                debug_assert_eq!(advanced.as_ref(), Some(&relative));
                            }
                        }
                        browse.list_serial = browse.list_serial.wrapping_add(1);
                        browse.scroll = ScrollHandle::new();
                    }
                    browse.relative = relative;
                    browse.copied_path = None;
                    browse.listing = Some(listing);
                }
                Err(_) => browse.unavailable = true,
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn status(
    id: &'static str,
    message: impl Into<gpui::SharedString>,
    p: Palette,
) -> impl IntoElement {
    let message = message.into();
    label(message.clone(), p.muted)
        .id(id)
        .role(gpui::Role::Status)
        .aria_label(message)
}

pub(super) fn entry(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .when(!this.picker_open && !this.live_browse.pending, |bar| {
            bar.child(action(
                "files-live-choose",
                if this.scan.is_some() {
                    "Browse live"
                } else {
                    "Browse without scanning"
                },
                p,
                false,
                |this, _, _, cx| choose(this, cx),
                cx,
            ))
        })
        .when(this.live_browse.pending, |bar| {
            bar.child(status("files-live-open-status", "Opening folder…", p))
        })
        .when(this.live_browse.unavailable, |bar| {
            bar.child(status(
                "files-live-open-status",
                "This folder could not be opened safely. Try a directly accessible folder, not a link.",
                p,
            ))
        })
}

fn row(
    browse: &Browse,
    base: &Path,
    index: usize,
    item: &pira_core::live_browse::Item,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let name = typography::path_label(Path::new(&item.name));
    let relative = browse.relative.join(&item.name);
    let path = base.join(&relative);
    let folder = item.kind == Kind::Folder;
    let copied = browse.copied_path.as_ref() == Some(&path);
    let key = (browse.list_serial as usize)
        .wrapping_mul(ROW_LIMIT)
        .wrapping_add(index);
    let kind = match item.kind {
        Kind::Folder if !browse.pending => "Open folder  ›",
        Kind::Folder => "Folder",
        Kind::File => "File",
        Kind::Link => "Link · not followed",
        Kind::Other => "Other / unknown",
    };
    let content = div()
        .flex()
        .items_center()
        .gap_3()
        .h(px(32.))
        .px_2()
        .min_w_0()
        .flex_1()
        .rounded(px(6.))
        .child(label(name.clone(), p.text).truncate().min_w_0().flex_1())
        .child(
            label(
                kind,
                if folder && !browse.pending {
                    p.text
                } else {
                    p.muted
                },
            )
            .flex_none(),
        );
    let exact_text_available = file_properties::can_copy(&path);
    let row = div()
        .id(("live-item", key))
        .role(gpui::Role::Group)
        .aria_label(format!("{kind}: {name}"))
        .aria_description(if exact_text_available {
            "Exact path can be copied"
        } else {
            "Path unavailable as text"
        })
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .h(px(38.))
        .px_1()
        .border_b_1()
        .border_color(rgb(p.border));
    let row = if folder && !browse.pending {
        row.child(
            content
                .id(("live-folder", key))
                .role(gpui::Role::Button)
                .aria_label(format!("Open folder {name}"))
                .tab_index(0)
                .cursor_pointer()
                .hover(move |style| style.bg(rgb(p.active)))
                .focus_visible(move |style| style.bg(rgb(p.active)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    visit(this, relative.clone(), cx);
                })),
        )
    } else {
        row.child(content)
    };
    if !exact_text_available {
        return row.child(label("Path unavailable as text", p.dim).flex_none().px_3());
    }
    let description = typography::path_label(&path);
    row.child(
        chart_button(
            ("live-copy-path", key),
            p,
            move |this, _, _, cx| {
                if file_properties::copy_path(&path, cx) {
                    this.live_browse.copied_path = Some(path.clone());
                    cx.notify();
                }
            },
            cx,
        )
        .h(px(30.))
        .w(px(88.))
        .justify_center()
        .px_1()
        .aria_label(if copied { "Path copied" } else { "Copy path" })
        .aria_description(description)
        .hover(move |style| style.bg(rgb(p.active)))
        .child(label(if copied { "Copied" } else { "Copy path" }, p.text)),
    )
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let browse = &this.live_browse;
    let Some((path, _)) = &browse.location else {
        return div();
    };
    let here = typography::path_label(&path.join(&browse.relative));
    let can_go_up = !browse.pending && browse.relative.parent().is_some();
    let mut surface = panel(p)
        .flex_1()
        .min_h_0()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    heading("Live folder", p)
                        .id("live-folder-title")
                        .role(gpui::Role::Heading)
                        .aria_label("Live folder")
                        .aria_description(here.clone())
                        .flex_1(),
                )
                .child(action(
                    "files-live-close",
                    if this.scan.is_some() {
                        "Back to indexed files"
                    } else {
                        "Back to Files"
                    },
                    p,
                    false,
                    |this, _, window, cx| {
                        this.live_browse.close();
                        window.focus(&this.focus, cx);
                        cx.notify();
                    },
                    cx,
                ))
                .child(super::explorer_navigation_button(
                    "files-live-history-back",
                    "Back",
                    !browse.pending && browse.history.can_step(FolderStep::Back),
                    p,
                    |this, _, window, cx| step(this, FolderStep::Back, window, cx),
                    cx,
                ))
                .child(super::explorer_navigation_button(
                    "files-live-history-forward",
                    "Forward",
                    !browse.pending && browse.history.can_step(FolderStep::Forward),
                    p,
                    |this, _, window, cx| step(this, FolderStep::Forward, window, cx),
                    cx,
                ))
                .child(super::explorer_navigation_button(
                    "files-live-up",
                    "Up",
                    can_go_up,
                    p,
                    |this, _, window, cx| up(this, window, cx),
                    cx,
                ))
                .child(super::explorer_navigation_button(
                    "files-live-refresh",
                    "Refresh",
                    !browse.pending,
                    p,
                    |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        visit(this, this.live_browse.relative.clone(), cx);
                    },
                    cx,
                )),
        )
        .child(label(here, p.text).truncate())
        .child(label(
            "Names in this folder only. No recursive scan, file contents, or changes.",
            p.muted,
        ));
    if browse.pending {
        surface = surface.child(status("files-live-navigation-status", "Reading folder…", p));
    } else if browse.unavailable {
        surface = surface.child(status(
            "files-live-navigation-status",
            "Could not read the requested folder. Showing the previous listing.",
            p,
        ));
    }
    if let Some(listing) = browse.listing.as_ref() {
        if listing.items.is_empty() {
            return surface.child(status("files-live-list-status", "This folder is empty.", p));
        }
        surface = surface.when(listing.limited, |panel| {
            panel.child(status(
                "files-live-list-status",
                format!("Showing {ROW_LIMIT} entries. This folder contains more."),
                p,
            ))
        });
        surface = surface.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id(("live-files-list", browse.list_serial as usize))
                        .overflow_y_scroll()
                        .track_scroll(&browse.scroll)
                        .min_w_0()
                        .flex_1()
                        .min_h_0()
                        .children(
                            listing
                                .items
                                .iter()
                                .enumerate()
                                .map(|(index, item)| row(browse, path, index, item, p, cx)),
                        ),
                )
                .child(super::files_interactions::scrollbar(
                    browse.scroll.clone(),
                    p,
                )),
        );
    }
    surface
}
