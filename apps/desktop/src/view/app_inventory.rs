//! Explicit, read-only Linux launcher metadata; separate from packages and tools.
use super::{Palette, action, heading, label, panel};
use crate::{
    search_input::SearchInput,
    workspace::{Page, Workspace},
};
use gpui::{
    AppContext, Context, Div, Entity, FontWeight, Image, ImageFormat, Role, StyledImage, div, img,
    prelude::*, px, rgb, uniform_list,
};
use pira_core::desktop_apps::{self, Application, Inventory, SourceStatus};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(crate) struct State {
    generation: u64,
    cancel: Option<Arc<AtomicBool>>,
    result: Option<Result<Inventory, &'static str>>,
    query: Option<Entity<SearchInput>>,
    icons: Vec<Option<Arc<Image>>>,
    show_all: bool,
    show_sources: bool,
}

impl State {
    pub(crate) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.result = None;
        self.query = None;
        self.icons.clear();
        self.show_all = false;
        self.show_sources = false;
    }

    pub(crate) fn set_dark(&self, dark: bool, cx: &mut Context<Workspace>) {
        if let Some(query) = &self.query {
            query.update(cx, |field, cx| {
                field.dark = dark;
                cx.notify();
            });
        }
    }
}

impl Workspace {
    fn query_apps(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Tools || self.app_inventory.cancel.is_some() {
            return;
        }
        self.app_inventory.clear();
        let generation = self.app_inventory.generation;
        let cancel = Arc::new(AtomicBool::new(false));
        self.app_inventory.cancel = Some(cancel.clone());
        let scope = desktop_apps::scope(
            std::env::var_os("HOME").as_deref(),
            std::env::var_os("XDG_DATA_HOME").as_deref(),
            std::env::var_os("XDG_DATA_DIRS").as_deref(),
        );
        let work = cx.background_spawn(async move {
            desktop_apps::inventory(scope, &cancel)
                .map_err(|_| "Could not finish reading app metadata. Try again.")
        });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                if this.page == Page::Tools && this.app_inventory.generation == generation {
                    this.app_inventory.cancel = None;
                    if let Ok(inventory) = &result {
                        this.app_inventory.icons = inventory
                            .applications
                            .iter()
                            .map(|app| {
                                app.icon_png.as_ref().map(|bytes| {
                                    Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
                                })
                            })
                            .collect();
                        let query = cx.new(|cx| {
                            SearchInput::with_placeholder(this.dark, "Search app names or IDs", cx)
                                .with_accessible_name("Search desktop apps")
                        });
                        cx.observe(&query, |_, _, cx| cx.notify()).detach();
                        this.app_inventory.query = Some(query);
                    }
                    this.app_inventory.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

fn status(text: impl Into<gpui::SharedString>, p: Palette) -> impl IntoElement {
    let text = text.into();
    label(text.clone(), p.text)
        .id("apps-inventory-status")
        .role(Role::Status)
        .aria_label(text)
}

fn source_status(status: SourceStatus) -> &'static str {
    match status {
        SourceStatus::Read => "Read",
        SourceStatus::Missing => "Not present",
        SourceStatus::Unavailable => "Unavailable or changed",
        SourceStatus::Partial => "Partly read",
        SourceStatus::Limited => "Limit reached",
    }
}

fn matches_app(entry: &Application, query: &str, show_all: bool) -> bool {
    (show_all || (!entry.hidden && !entry.no_display))
        && (query.is_empty()
            || entry.name.to_lowercase().contains(query)
            || entry.desktop_id.to_lowercase().contains(query))
}

fn app_placeholder(p: Palette) -> Div {
    let tile = || div().size(px(5.)).rounded(px(1.)).bg(rgb(p.dim));
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(div().flex().gap(px(3.)).child(tile()).child(tile()))
        .child(div().flex().gap(px(3.)).child(tile()).child(tile()))
}

fn icon_tile(icon: Option<Arc<Image>>, p: Palette) -> Div {
    div()
        .flex_none()
        .size(px(40.))
        .rounded(px(9.))
        .bg(rgb(p.bg))
        .border_1()
        .border_color(rgb(p.border))
        .flex()
        .items_center()
        .justify_center()
        .child(if let Some(icon) = icon {
            img(icon)
                .size(px(28.))
                .with_loading(move || app_placeholder(p).into_any_element())
                .with_fallback(move || app_placeholder(p).into_any_element())
                .into_any_element()
        } else {
            app_placeholder(p).into_any_element()
        })
}

fn row_status(entry: &Application) -> &'static str {
    match (entry.hidden, entry.no_display, entry.duplicate_id) {
        (true, _, true) => "Hidden marker · ID repeated",
        (true, _, false) => "Hidden marker",
        (_, true, true) => "NoDisplay · ID repeated",
        (_, true, false) => "NoDisplay",
        (_, _, true) => "ID repeated",
        _ => "Descriptor",
    }
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &mut Context<Workspace>) -> Div {
    let state = &this.app_inventory;
    let card = panel(p)
        .child(heading("Apps", p))
        .child(label(
            "Browse desktop launcher entries without opening apps or measuring their storage.",
            p.muted,
        ))
        .when(state.cancel.is_none(), |card| {
            card.child(div().flex().flex_wrap().gap_2().child(action(
                "apps-query",
                if state.result.is_some() {
                    "Refresh app list"
                } else {
                    "List desktop apps"
                },
                p,
                state.result.is_none(),
                |this, _, _, cx| this.query_apps(cx),
                cx,
            )))
        })
        .when(state.cancel.is_some(), |card| {
            card.child(status("Reading app descriptors…", p))
                .child(super::operation_progress::unknown(
                    "apps-read-progress",
                    "Reading app metadata",
                    p,
                    this.motion && !cx.reduce_motion(),
                ))
                .child(div().flex().flex_wrap().gap_2().child(action(
                    "apps-stop",
                    "Stop reading apps",
                    p,
                    false,
                    |this, _, _, cx| {
                        this.app_inventory.clear();
                        cx.notify();
                    },
                    cx,
                )))
        });
    let Some(result) = &state.result else {
        return card;
    };
    let result = match result {
        Ok(result) => result,
        Err(message) => return card.child(status(*message, p)),
    };
    let skipped: usize = result.sources.iter().map(|s| s.skipped).sum();
    let nested: usize = result.sources.iter().map(|s| s.subdirectories).sum();
    let card = card
        .child(status(format!("{} observed app descriptors · {skipped} skipped · {nested} nested folders not opened", result.applications.len()), p))
        .child(label("Snapshot from the last refresh, not verified installations or menu entries. Identical IDs in different sources remain separate. App sizes are unknown.", p.muted))
        .when(result.limited, |card| card.child(label("Inventory reached its read limit. Results are partial.", p.text)))
        .when(result.invalid_sources > 0, |card| card.child(label(format!("{} invalid XDG roots ignored.", result.invalid_sources), p.muted)));
    let query = state
        .query
        .as_ref()
        .map(|field| field.read(cx).query().trim().to_lowercase())
        .unwrap_or_default();
    let visible: Vec<usize> = result
        .applications
        .iter()
        .enumerate()
        .filter(|(_, entry)| matches_app(entry, &query, state.show_all))
        .map(|(index, _)| index)
        .collect();
    let hidden = result
        .applications
        .iter()
        .filter(|entry| entry.hidden || entry.no_display)
        .count();
    let count = visible.len();
    let card = card
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .when_some(state.query.clone(), |row, field| {
                    row.child(div().flex_1().min_w_0().child(field))
                })
                .child(action(
                    "apps-show-all",
                    if state.show_all {
                        "Hide hidden entries"
                    } else {
                        "Show all descriptors"
                    },
                    p,
                    false,
                    |this, _, _, cx| {
                        this.app_inventory.show_all = !this.app_inventory.show_all;
                        cx.notify();
                    },
                    cx,
                )),
        )
        .child(label(
            format!("{count} matching entries · {hidden} marked hidden or NoDisplay"),
            p.muted,
        ));
    let card = if visible.is_empty() {
        card.child(label(
            if result.applications.is_empty() {
                "No valid application descriptors observed. Check metadata sources."
            } else {
                "No matching apps. Try another search or show all descriptors."
            },
            p.text,
        ))
    } else {
        let rows = cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
            let Some(Ok(result)) = &this.app_inventory.result else {
                return Vec::new();
            };
            range
                .filter_map(|i| visible.get(i).copied())
                .filter_map(|i| result.applications.get(i).map(|entry| (i, entry)))
                .map(|(i, entry)| {
                    let source = crate::typography::path_label(&entry.source.directory);
                    let scope = if entry.source.user { "User" } else { "Shared" };
                    let detail = format!("{scope} · {} · {source}", entry.desktop_id);
                    let tag = row_status(entry);
                    div()
                        .id(("app-inventory-row", i))
                        .w_full()
                        .role(Role::Group)
                        .aria_label(format!("{} · {detail} · {tag} · Size unknown", entry.name))
                        .h(px(56.))
                        .px_2()
                        .flex()
                        .items_center()
                        .gap_3()
                        .border_b_1()
                        .border_color(rgb(p.border))
                        .child(icon_tile(
                            this.app_inventory.icons.get(i).cloned().flatten(),
                            p,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(label(entry.name.clone(), p.text)),
                                )
                                .child(div().truncate().child(label(
                                    format!("{scope} · {}", entry.desktop_id),
                                    p.muted,
                                ))),
                        )
                        .when(tag != "Descriptor", |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .text_size(px(11.))
                                    .text_color(rgb(p.muted))
                                    .child(tag),
                            )
                        })
                })
                .collect::<Vec<_>>()
        });
        card.child(
            super::nested_list_viewport(count > 8)
                .h(px(56. * count.min(8) as f32))
                .border_1()
                .border_color(rgb(p.border))
                .rounded(px(7.))
                .child(
                    uniform_list("apps-inventory-results", count, rows)
                        .flex_1()
                        .min_w_0(),
                ),
        )
    };
    card.child(action(
        "apps-sources",
        if state.show_sources {
            "Hide metadata sources"
        } else {
            "Show metadata sources"
        },
        p,
        false,
        |this, _, _, cx| {
            this.app_inventory.show_sources = !this.app_inventory.show_sources;
            cx.notify();
        },
        cx,
    ))
    .when(state.show_sources, |card| {
        card.child(heading("Metadata sources", p))
            .children(result.sources.iter().enumerate().map(|(i, summary)| {
                let path = crate::typography::path_label(&summary.source.directory);
                let scope = if summary.source.user {
                    "User"
                } else {
                    "Shared"
                };
                let details = format!(
                    "{scope} · {} · {} observed · {} skipped",
                    source_status(summary.status),
                    summary.observed,
                    summary.skipped
                );
                div()
                    .id(("apps-inventory-source", i))
                    .role(Role::Group)
                    .aria_label(format!("{path} · {details}"))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .border_t_1()
                    .border_color(rgb(p.border))
                    .pt_2()
                    .child(label(path, p.text))
                    .child(label(details, p.muted))
            }))
    })
}
