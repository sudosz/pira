//! One explicitly opened folder tree, separate from indexed Files.
use super::{Palette, action, chart_button, file_properties, heading, label, panel};
use crate::{
    folders::{FolderStep, FolderTrail},
    typography,
    workspace::{Page, Workspace},
};
use gpui::{
    Context, Div, Focusable, PathPromptOptions, ScrollHandle, Window, div, prelude::*, px, rgb,
};
use pira_core::live_browse::{Item, Kind, Listing, ROW_LIMIT, Root};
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
    descending: bool,
    hide_dotfiles: bool,
    last_filter: String,
    page_number: usize,
    page_failed: bool,
}

impl Browse {
    pub(crate) fn active(&self) -> bool {
        self.location.is_some()
    }

    pub(crate) fn filter_changed(&mut self, query: &str) {
        if self.last_filter != query {
            self.last_filter = query.to_owned();
            self.reset_scroll();
        }
    }

    pub(crate) fn can_filter(&self) -> bool {
        self.listing
            .as_ref()
            .is_some_and(|listing| !listing.items.is_empty())
    }

    fn reset_scroll(&mut self) {
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
    }

    pub(crate) fn close(&mut self) {
        *self = Self {
            epoch: self.epoch.wrapping_add(1),
            ..Self::default()
        };
    }
}

pub(super) fn choose(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if this.picker_open || this.live_browse.pending {
        return;
    }
    let epoch = this.live_browse.epoch;
    this.picker_open = true;
    // The chooser temporarily owns OS focus. Keep the workspace as the
    // keyboard target before opening it and explicitly restore after return.
    window.focus(&this.focus, cx);
    cx.notify();
    let picker = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Choose a folder to browse without scanning".into()),
    });
    cx.spawn_in(window, async move |weak, cx| {
        let choice = picker.await;
        let _ = weak.update_in(cx, |this, window, cx| {
            this.picker_open = false;
            if this.page == Page::Files && this.live_browse.epoch == epoch {
                window.focus(&this.focus, cx);
                if let Ok(Ok(Some(paths))) = choice
                    && let Some(path) = paths.into_iter().next()
                {
                    open(this, path, cx);
                }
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
            if browse.epoch != epoch {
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
                    browse.page_number = 1;
                    browse.page_failed = false;
                    this.live_query.update(cx, |input, cx| {
                        input.set_exact_line("", cx);
                    });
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
            if browse.epoch != epoch {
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
                        this.live_query.update(cx, |input, cx| {
                            input.set_exact_line("", cx);
                        });
                    }
                    browse.relative = relative;
                    browse.copied_path = None;
                    browse.listing = Some(listing);
                    browse.page_number = 1;
                    browse.page_failed = false;
                    browse.reset_scroll();
                }
                Err(_) => browse.unavailable = true,
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn next_page(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let browse = &mut this.live_browse;
    if browse.pending {
        return;
    }
    let Some((_, root)) = browse.location.as_ref() else {
        return;
    };
    let Some(cursor) = browse
        .listing
        .as_mut()
        .and_then(|listing| listing.continuation.take())
    else {
        return;
    };
    let root = Arc::clone(root);
    let epoch = browse.epoch;
    browse.pending = true;
    browse.unavailable = false;
    browse.page_failed = false;
    window.focus(&this.focus, cx);
    let task = cx.background_spawn(async move { root.next_page(cursor) });
    cx.spawn(async move |weak, cx| {
        let result = task.await;
        let _ = weak.update(cx, |this, cx| {
            let browse = &mut this.live_browse;
            if browse.epoch != epoch {
                return;
            }
            browse.pending = false;
            match result {
                Ok(listing) => {
                    browse.listing = Some(listing);
                    browse.page_number = browse.page_number.saturating_add(1);
                    browse.list_serial = browse.list_serial.wrapping_add(1);
                    browse.scroll = ScrollHandle::new();
                    browse.copied_path = None;
                }
                Err(_) => browse.page_failed = true,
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
            if this.scan.is_some() {
                // Indexed folder navigation, address and Properties all use
                // a 34px control grid. Keep the mode switch on that grid.
                bar.child(
                    chart_button(
                        "files-live-choose",
                        p,
                        |this, _, window, cx| choose(this, window, cx),
                        cx,
                    )
                    .aria_label("Browse live")
                    .h(px(34.))
                    .bg(rgb(p.active))
                    .border_color(rgb(p.border))
                    .hover(move |style| style.bg(rgb(p.button)).text_color(rgb(p.button_text)))
                    .child("Browse live"),
                )
            } else {
                bar.child(action(
                    "files-live-choose",
                    "Browse without scanning",
                    p,
                    false,
                    |this, _, window, cx| choose(this, window, cx),
                    cx,
                ))
            }
        })
        .when(has_entry_status(this), |bar| {
            bar.child(entry_status(this, p))
        })
}

pub(super) fn has_entry_status(this: &Workspace) -> bool {
    this.live_browse.pending || this.live_browse.unavailable
}

pub(super) fn can_choose(this: &Workspace) -> bool {
    !this.picker_open && !this.live_browse.pending
}

pub(super) fn entry_status(this: &Workspace, p: Palette) -> Div {
    div().flex().flex_col().gap_2()
        .when(this.live_browse.pending, |bar| {
            bar.child(status("files-live-open-status", "Opening folder…", p)).child(super::operation_progress::unknown("files-live-open-progress", "Opening folder", p, false))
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

// Filtering and sorting operate only on the already-enumerated names. Never
// read metadata, traverse another directory, or imply a complete search of a capped listing.
fn visible_indices(
    items: &[Item],
    query: &str,
    descending: bool,
    hide_dotfiles: bool,
) -> Vec<usize> {
    use std::os::unix::ffi::OsStrExt;
    let query = query.trim().to_lowercase();
    let mut indices: Vec<_> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            if hide_dotfiles && item.name.as_bytes().starts_with(b".") {
                return None;
            }
            if !query.is_empty() && !item.name.to_string_lossy().to_lowercase().contains(&query) {
                return None;
            }
            Some(i)
        })
        .collect();
    indices.sort_unstable_by(|&a, &b| {
        let a = &items[a];
        let b = &items[b];
        (a.kind != Kind::Folder)
            .cmp(&(b.kind != Kind::Folder))
            .then_with(|| {
                if descending {
                    b.name.cmp(&a.name)
                } else {
                    a.name.cmp(&b.name)
                }
            })
    });
    indices
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let browse = &this.live_browse;
    let Some((path, _)) = &browse.location else {
        return div();
    };
    let here = typography::path_label(&path.join(&browse.relative));
    let can_go_up = !browse.pending && browse.relative.parent().is_some();
    let toolbar = this
        .folder_tooltips
        .track(div().id("files-live-navigation-hint-group"));
    let mut surface = panel(p)
        .flex_1()
        .min_h_0()
        .child(
            toolbar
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
                        this.live_query.update(cx, |input, cx| {
                            input.set_exact_line("", cx);
                        });
                        window.focus(&this.focus, cx);
                        cx.notify();
                    },
                    cx,
                ))
                .child(super::explorer_navigation_button(
                    &this.folder_tooltips,
                    "files-live-history-back",
                    "Back",
                    !browse.pending && browse.history.can_step(FolderStep::Back),
                    p,
                    |this, _, window, cx| step(this, FolderStep::Back, window, cx),
                    cx,
                ))
                .child(super::explorer_navigation_button(
                    &this.folder_tooltips,
                    "files-live-history-forward",
                    "Forward",
                    !browse.pending && browse.history.can_step(FolderStep::Forward),
                    p,
                    |this, _, window, cx| step(this, FolderStep::Forward, window, cx),
                    cx,
                ))
                .child(super::explorer_navigation_button(
                    &this.folder_tooltips,
                    "files-live-up",
                    "Up",
                    can_go_up,
                    p,
                    |this, _, window, cx| up(this, window, cx),
                    cx,
                ))
                .child(super::explorer_navigation_button(
                    &this.folder_tooltips,
                    "files-live-refresh",
                    if browse.page_number > 1 || browse.page_failed {
                        "Refresh from start"
                    } else {
                        "Refresh"
                    },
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
        surface = surface
            .child(status("files-live-navigation-status", "Reading folder…", p))
            .child(super::operation_progress::unknown(
                "files-live-navigation-progress",
                "Reading folder",
                p,
                this.motion && !cx.reduce_motion(),
            ));
    } else if browse.page_failed {
        surface = surface.child(status(
            "files-live-page-status",
            "Could not read the next page. Refresh from start to reload this folder.",
            p,
        ));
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
        let query = this.live_query.read(cx).query();
        let visible = visible_indices(
            &listing.items,
            query,
            browse.descending,
            browse.hide_dotfiles,
        );
        let count = if listing.limited || browse.page_number > 1 {
            format!(
                "Page {} · {} of {} loaded entries{}",
                browse.page_number,
                visible.len(),
                listing.items.len(),
                if listing.limited {
                    " · more in this folder"
                } else {
                    " · last page"
                }
            )
        } else {
            format!("{} of {} entries", visible.len(), listing.items.len())
        };
        surface = surface
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w(px(180.))
                            .flex_1()
                            .child(this.live_query.clone()),
                    )
                    .when(!query.is_empty(), |bar| {
                        bar.child(action(
                            "live-filter-clear",
                            "Clear filter",
                            p,
                            false,
                            |this, _, window, cx| {
                                this.live_query.update(cx, |input, cx| {
                                    input.set_exact_line("", cx);
                                });
                                window.focus(&this.live_query.read(cx).focus_handle(cx), cx);
                            },
                            cx,
                        ))
                    })
                    .child(action(
                        "live-name-order",
                        if browse.descending {
                            "Name Z–A"
                        } else {
                            "Name A–Z"
                        },
                        p,
                        false,
                        |this, _, _, cx| {
                            this.live_browse.descending = !this.live_browse.descending;
                            this.live_browse.reset_scroll();
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(action(
                        "live-dotfiles",
                        if browse.hide_dotfiles {
                            "Show dotfiles"
                        } else {
                            "Hide dotfiles"
                        },
                        p,
                        false,
                        |this, _, _, cx| {
                            this.live_browse.hide_dotfiles = !this.live_browse.hide_dotfiles;
                            this.live_browse.reset_scroll();
                            cx.notify();
                        },
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(status(
                        "files-live-list-status",
                        count,
                        p,
                    )))
                    .when(
                        listing.limited && !browse.pending && !browse.page_failed,
                        |bar| {
                            bar.child(action(
                                "live-next-page",
                                "Next page",
                                p,
                                false,
                                |this, _, window, cx| next_page(this, window, cx),
                                cx,
                            ))
                        },
                    ),
            );
        if visible.is_empty() {
            return surface.child(status(
                "files-live-filter-empty",
                if listing.limited || browse.page_number > 1 {
                    "No matches on this page. Other pages may contain matches."
                } else {
                    "No matching entries. Clear the filter or show dotfiles."
                },
                p,
            ));
        }
        surface =
            surface.child(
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
                            .children(visible.into_iter().map(|index| {
                                row(browse, path, index, &listing.items[index], p, cx)
                            })),
                    )
                    .child(super::files_interactions::scrollbar(
                        browse.scroll.clone(),
                        p,
                    )),
            );
    }
    surface
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn scoped_filter_and_order_never_hide_folders_under_reverse_sort() {
        let items = [
            (".cache", Kind::Folder),
            ("Alpha", Kind::Folder),
            ("Zeta", Kind::Folder),
            ("a.TXT", Kind::File),
            ("گزارش.txt", Kind::File),
            (".secret", Kind::File),
        ]
        .into_iter()
        .map(|(name, kind)| Item {
            name: name.into(),
            kind,
        })
        .collect::<Vec<_>>();
        assert_eq!(
            visible_indices(&items, "", false, false),
            [0, 1, 2, 5, 3, 4]
        );
        assert_eq!(visible_indices(&items, "", true, true), [2, 1, 4, 3]);
        assert_eq!(visible_indices(&items, " TXT ", false, true), [3, 4]);
        assert_eq!(visible_indices(&items, "گزارش", false, false), [4]);
        assert!(visible_indices(&items, "unloaded", false, false).is_empty());
        let raw = Item {
            name: OsString::from_vec(vec![b'.', 0xff]),
            kind: Kind::File,
        };
        assert!(visible_indices(&[raw], "", false, true).is_empty());
    }
}
