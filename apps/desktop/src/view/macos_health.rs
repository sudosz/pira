//! Explicit macOS whole-drive inventory. No storage health is inferred.
use super::{Palette, action, heading, label, panel};
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context, Div, div, prelude::*, px};
use pira_core::macos_health::{self, InventoryError, PhysicalDisk};

#[derive(Default)]
pub(crate) struct MacosHealth {
    generation: u64,
    pending: bool,
    result: Option<Result<Vec<PhysicalDisk>, InventoryError>>,
}

impl MacosHealth {
    pub(crate) fn leave(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.result = None;
        // Keep pending until the existing provider process finishes.
    }
}

impl Workspace {
    fn read_macos_drives(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Health || self.macos_health.pending {
            return;
        }
        self.macos_health.pending = true;
        self.macos_health.result = None;
        let generation = self.macos_health.generation;
        let job = cx.background_spawn(async { macos_health::read_inventory() });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |this, cx| {
                this.macos_health.pending = false;
                if this.page == Page::Health && this.macos_health.generation == generation {
                    this.macos_health.result = Some(result);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let state = &this.macos_health;
    let mut card = panel(p)
        .child(heading("Physical drives", p))
        .child(label(
            "macOS device identifiers and physical capacity. This is not a health or SMART check.",
            p.muted,
        ))
        .child(if state.pending {
            div().child(label("macOS is listing physical drives…", p.muted))
        } else {
            div().child(action(
                "macos-physical-drive-inventory",
                if state.result.is_some() {
                    "Refresh drive list"
                } else {
                    "List physical drives"
                },
                p,
                true,
                |this, _, _, cx| this.read_macos_drives(cx),
                cx,
            ))
        });
    if let Some(result) = &state.result {
        match result {
            Err(error) => card = card.child(label(error.to_string(), p.text)),
            Ok(rows) if rows.is_empty() => {
                card = card.child(label("macOS returned no physical drives.", p.muted));
            }
            Ok(rows) => {
                let mut grid = div().flex().flex_wrap().items_start().gap_2();
                for row in rows {
                    let capacity = row.capacity_bytes.map_or_else(
                        || "Capacity not reported".to_owned(),
                        |bytes| format!("{} total capacity", pira_core::human_bytes(bytes)),
                    );
                    grid = grid.child(
                        panel(p)
                            .flex_1()
                            .min_w(px(190.))
                            .p_3()
                            .child(heading(row.identifier.clone(), p).truncate())
                            .child(label(capacity, p.muted)),
                    );
                }
                card = card.child(grid);
            }
        }
    }
    card
}
