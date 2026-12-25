//! Explicit Windows installed-program registry metadata, not an uninstaller.
use super::{Palette, action, heading, label, named_action, panel};
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context, Div, Role, div, prelude::*, px, rgb, uniform_list};
use pira_core::{
    human_bytes,
    windows_apps::{self, Inventory, SourceStatus},
};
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
        let work = cx.background_spawn(async move {
            windows_apps::inventory(&cancel)
                .map_err(|_| "Could not finish reading program metadata. Try again.")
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
        SourceStatus::Unavailable => "Unavailable",
        SourceStatus::Partial => "Partly read",
        SourceStatus::Limited => "Limit reached",
    }
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &mut Context<Workspace>) -> Div {
    let state = &this.app_inventory;
    let owner = cx.weak_entity();
    let query_label = if state.result.is_some() {
        "Refresh app list"
    } else {
        "List installed programs"
    };
    let card = panel(p)
        .child(heading("Apps", p))
        .child(label("Read installed-program registry metadata for your account and machine. No elevation, app launches, file scans or changes.", p.muted))
        .when(state.cancel.is_none(), |card| card.child(div().flex().flex_wrap().gap_2().child(named_action(
            "apps-query", query_label, query_label,
            p, state.result.is_none(), |this, _, _, cx| this.query_apps(cx), cx,
        ).on_a11y_action(gpui::AccessibleAction::Click, move |_, _, app| {
            let _ = owner.update(app, |this, cx| this.query_apps(cx));
        }).on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
            if event.keystroke.modifiers.number_of_modifiers() == 0
                && matches!(event.keystroke.key.as_str(), "enter" | "space")
            {
                this.query_apps(cx);
                cx.stop_propagation();
            }
        })))))
        .when(state.cancel.is_some(), |card| card
            .child(status("Reading program metadata…", p))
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
    let skipped: usize = result.sources.iter().map(|source| source.skipped).sum();
    let partial = result.sources.iter().any(|source| {
        matches!(
            source.status,
            SourceStatus::Unavailable | SourceStatus::Partial | SourceStatus::Limited
        )
    });
    let card = card
        .child(status(format!("{} observed program records · {skipped} skipped", result.programs.len()), p))
        .child(label("Snapshot from the last refresh. Registry views may overlap; repeated IDs retain their source. Store and portable apps may be absent. Sizes are installer-reported, not measured.", p.muted))
        .when(partial, |card| card.child(label("Some sources were unavailable, incomplete or limited. See the source status below.", p.text)));
    let card = if result.programs.is_empty() {
        card.child(label(
            "No named program records were observed. Check the source status below.",
            p.text,
        ))
    } else {
        let rows = cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
            let Some(Ok(result)) = &this.app_inventory.result else {
                return Vec::new();
            };
            range
                .filter_map(|i| result.programs.get(i).map(|entry| (i, entry)))
                .map(|(i, entry)| {
                    let source = format!("{} · {}", entry.source.label(), entry.key_id);
                    let details = format!(
                        "{} · {}",
                        entry.version.as_deref().unwrap_or("Version unknown"),
                        entry.publisher.as_deref().unwrap_or("Publisher unknown")
                    );
                    let size = entry
                        .reported_bytes
                        .map(|bytes| format!("Reported {}", human_bytes(bytes)))
                        .unwrap_or_else(|| "Size unknown".to_owned());
                    let component = match entry.system_component {
                        Some(true) => "System component",
                        Some(false) => "Not marked system component",
                        None => "Component flag unknown",
                    };
                    div()
                        .id(("app-inventory-row", i))
                        .w_full()
                        .role(Role::Group)
                        .aria_label(format!(
                            "{} · {details} · {source} · {size} · {component}",
                            entry.name
                        ))
                        .h(px(76.))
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
                                .child(div().truncate().child(label(details, p.muted)))
                                .child(div().truncate().child(label(source, p.muted))),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .flex_col()
                                .child(label(size, p.text))
                                .child(label(
                                    if entry.system_component == Some(true) {
                                        "System component"
                                    } else {
                                        ""
                                    },
                                    p.muted,
                                )),
                        )
                })
                .collect::<Vec<_>>()
        });
        card.child(
            super::nested_list_viewport(result.programs.len() > 6)
                .h(px(76. * result.programs.len().min(6) as f32))
                .child(
                    uniform_list("apps-inventory-results", result.programs.len(), rows)
                        .flex_1()
                        .min_w_0(),
                ),
        )
    };
    card.child(heading("Registry sources", p))
        .children(result.sources.iter().enumerate().map(|(i, summary)| {
            let details = format!(
                "{} · {} observed · {} skipped",
                source_status(summary.status),
                summary.observed,
                summary.skipped
            );
            div()
                .id(("apps-inventory-source", i))
                .role(Role::Group)
                .aria_label(format!("{} · {details}", summary.source.label()))
                .flex()
                .flex_col()
                .gap_1()
                .border_t_1()
                .border_color(rgb(p.border))
                .pt_2()
                .child(label(summary.source.label(), p.text))
                .child(label(details, p.muted))
        }))
}
