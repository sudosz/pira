//! Explicit, read-only Linux launcher metadata; separate from packages and tools.
use super::{Palette, action, heading, label, panel};
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context, Div, Role, div, prelude::*, px, rgb, uniform_list};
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
}

impl State {
    pub(crate) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.result = None;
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
        .child(label("Find desktop application descriptors in your Linux XDG applications folders. Pira reads only direct launcher metadata, never opens an app or its data, or measures its size.", p.muted))
        .when(state.cancel.is_none(), |card| card.child(action(
            "apps-query",
            if state.result.is_some() { "Refresh app list" } else { "List desktop apps" },
            p, state.result.is_none(), |this, _, _, cx| this.query_apps(cx), cx,
        )))
        .when(state.cancel.is_some(), |card| card
            .child(status("Reading app descriptors…", p))
            .child(action("apps-stop", "Stop reading apps", p, false, |this, _, _, cx| {
                this.app_inventory.clear(); cx.notify();
            }, cx)));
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
        .child(label("Snapshot at last refresh, not all installed programs. Identical desktop IDs in different folders remain separate; menu visibility, executable existence and package ownership are not verified. App sizes are unknown.", p.muted))
        .when(result.limited, |card| card.child(label("Inventory reached its read limit. Results are partial.", p.text)))
        .when(result.invalid_sources > 0, |card| card.child(label(format!("{} invalid XDG roots ignored.", result.invalid_sources), p.muted)));
    let card = if result.applications.is_empty() {
        card.child(label(
            "No valid application descriptors observed. Check the source status below.",
            p.text,
        ))
    } else {
        let rows = cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
            let Some(Ok(result)) = &this.app_inventory.result else {
                return Vec::new();
            };
            range
                .filter_map(|i| result.applications.get(i).map(|entry| (i, entry)))
                .map(|(i, entry)| {
                    let source = crate::typography::path_label(&entry.source.directory);
                    let scope = if entry.source.user { "User" } else { "Shared" };
                    let detail = format!("{scope} · {} · {source}", entry.desktop_id);
                    let tag = row_status(entry);
                    div()
                        .id(("app-inventory-row", i))
                        .role(Role::Group)
                        .aria_label(format!("{} · {detail} · {tag} · Size unknown", entry.name))
                        .h(px(60.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(rgb(p.border))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .child(label(entry.name.clone(), p.text)),
                                )
                                .child(div().truncate().child(label(detail, p.muted))),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .flex_col()
                                .child(label(tag, p.muted))
                                .child(label("Size unknown", p.muted)),
                        )
                })
                .collect::<Vec<_>>()
        });
        card.child(
            div()
                .h(px(60. * result.applications.len().min(6) as f32))
                .flex()
                .child(
                    uniform_list("apps-inventory-results", result.applications.len(), rows)
                        .flex_1()
                        .min_w_0(),
                ),
        )
    };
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
}
