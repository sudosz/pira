//! Explicit, shallow macOS application directory inventory.
use super::{Palette, action, heading, label, panel};
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context, Div, Role, div, prelude::*, px, rgb, uniform_list};
use pira_core::macos_apps::{self, Inventory, SourceStatus};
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
        let home = std::env::var_os("HOME");
        let work = cx.background_spawn(async move {
            macos_apps::inventory(home.as_deref(), &cancel)
                .map_err(|_| "Could not finish reading application folders. Try again.")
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

pub(super) fn render(this: &Workspace, p: Palette, cx: &mut Context<Workspace>) -> Div {
    let state = &this.app_inventory;
    let card = panel(p)
        .child(heading("Apps", p))
        .child(label("List application folders from the conventional macOS locations. No apps are opened or removed.", p.muted))
        .when(state.cancel.is_none(), |card| card.child(div().flex().flex_wrap().gap_2().child(action(
            "apps-query",
            if state.result.is_some() { "Refresh app list" } else { "List desktop apps" },
            p, state.result.is_none(), |this, _, _, cx| this.query_apps(cx), cx,
        ))))
        .when(state.cancel.is_some(), |card| card
            .child(status("Reading application folders…", p))
            .child(super::operation_progress::unknown("apps-read-progress", "Reading app metadata", p, this.motion && !cx.reduce_motion()))
            .child(div().flex().flex_wrap().gap_2().child(action("apps-stop", "Stop reading apps", p, false, |this, _, _, cx| {
                this.app_inventory.clear(); cx.notify();
            }, cx))));
    let Some(result) = &state.result else {
        return card;
    };
    let result = match result {
        Ok(result) => result,
        Err(message) => return card.child(status(*message, p)),
    };
    let skipped: usize = result.sources.iter().map(|s| s.skipped).sum();
    let incomplete = result
        .sources
        .iter()
        .any(|s| !matches!(s.status, SourceStatus::Read | SourceStatus::Missing));
    let card = card
        .child(status(format!("{} observed application folders · {skipped} skipped", result.applications.len()), p))
        .child(label("Names come from the directory listing; installation, contents, version and size are not verified. Nested folders are not searched.", p.muted))
        .when(incomplete, |card| card.child(label("Some locations could not be fully read. Check source status.", p.text)))
        .when(result.user_location_unknown, |card| card.child(label("User application location is unknown.", p.muted)));
    let card = if result.applications.is_empty() {
        card.child(label(
            "No application folders observed. Check the source status below.",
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
                    let detail = format!("{} · {source}", entry.source.scope.label());
                    div()
                        .id(("app-inventory-row", i))
                        .w_full()
                        .role(Role::Group)
                        .aria_label(format!(
                            "{} · {detail} · Size unknown",
                            entry.directory_name
                        ))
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
                                        .child(label(entry.directory_name.clone(), p.text)),
                                )
                                .child(div().truncate().child(label(detail, p.muted))),
                        )
                        .child(div().flex_none().child(label("Size unknown", p.muted)))
                })
                .collect::<Vec<_>>()
        });
        card.child(
            super::nested_list_viewport(result.applications.len() > 6)
                .h(px(60. * result.applications.len().min(6) as f32))
                .child(
                    uniform_list("apps-inventory-results", result.applications.len(), rows)
                        .flex_1()
                        .min_w_0(),
                ),
        )
    };
    card.child(heading("Application locations", p))
        .children(result.sources.iter().enumerate().map(|(i, summary)| {
            let path = crate::typography::path_label(&summary.source.directory);
            let details = format!(
                "{} · {} · {} observed · {} skipped",
                summary.source.scope.label(),
                summary.status.label(),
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
