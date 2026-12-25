//! Explicit macOS physical disk inventory and provider-reported status.
use super::{Palette, action, heading, label, panel};
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context, Div, div, prelude::*, px};
use pira_core::macos_health::{self, InventoryError, PhysicalDisk, ReportedStatus};
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct MacosHealth {
    generation: u64,
    pending: bool,
    reading: Option<String>,
    statuses: BTreeMap<String, Result<ReportedStatus, InventoryError>>,
    result: Option<Result<Vec<PhysicalDisk>, InventoryError>>,
}

impl MacosHealth {
    pub(crate) fn leave(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.result = None;
        self.statuses.clear();
        // Keep pending/reading until the existing provider process finishes.
    }
}

impl Workspace {
    fn read_macos_drives(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Health
            || self.macos_health.pending
            || self.macos_health.reading.is_some()
        {
            return;
        }
        self.macos_health.pending = true;
        self.macos_health.result = None;
        self.macos_health.statuses.clear();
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

    fn read_macos_status(&mut self, disk: &PhysicalDisk, cx: &mut Context<Self>) {
        let state = &mut self.macos_health;
        if self.page != Page::Health
            || state.pending
            || state.reading.is_some()
            || !disk.can_read_status()
            || !state
                .result
                .as_ref()
                .and_then(|rows| rows.as_ref().ok())
                .is_some_and(|rows| rows.contains(disk))
        {
            return;
        }
        let disk = disk.clone();
        state.reading = Some(disk.identifier.clone());
        let generation = state.generation;
        let job = cx.background_spawn(async move { macos_health::read_status(&disk) });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |this, cx| {
                let state = &mut this.macos_health;
                let read = state.reading.take();
                if this.page == Page::Health
                    && state.generation == generation
                    && let Some(id) = read
                {
                    state.statuses.insert(id, result);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn status_text(status: Option<&Result<ReportedStatus, InventoryError>>) -> &'static str {
    match status {
        None => "Not checked",
        Some(Ok(ReportedStatus::Verified)) => "macOS SMART summary: Verified",
        Some(Ok(ReportedStatus::Failing)) => "macOS SMART summary: Failing",
        Some(Ok(ReportedStatus::NotSupported)) => "SMART status not supported by macOS",
        Some(Ok(ReportedStatus::Unavailable)) => "No recognized SMART status from macOS",
        Some(Err(InventoryError::PermissionDenied)) => "macOS denied the status read",
        Some(Err(InventoryError::TimedOut)) => "macOS status read timed out",
        Some(Err(InventoryError::InvalidResult | InventoryError::UnconfirmedDisk)) => {
            "Disk identity or status could not be verified. Refresh the list."
        }
        Some(Err(InventoryError::Unavailable | InventoryError::ReadFailed)) => {
            "macOS status unavailable"
        }
    }
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let state = &this.macos_health;
    let mut card = panel(p)
        .child(heading("Physical disks", p))
        .child(label(
            "Read one disk’s macOS SMART summary on request. This may wake a sleeping disk. No self-test, repair, or wear estimate.",
            p.muted,
        ))
        .child(if state.pending {
            div().child(label("macOS is listing physical disks…", p.muted)).child(super::operation_progress::unknown("macos-disk-list-progress", "Reading physical disk list", p, this.motion && !cx.reduce_motion()))
        } else if state.reading.is_some() {
            div().child(label("Refresh the disk list after the current reading.", p.muted))
        } else {
            div().child(action(
                "macos-physical-drive-inventory",
                if state.result.is_some() {
                    "Refresh disk list"
                } else {
                    "List physical disks"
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
                card = card.child(label("macOS returned no physical disks.", p.muted));
            }
            Ok(rows) => {
                let mut grid = div().flex().flex_wrap().items_start().gap_2();
                for (index, row) in rows.iter().enumerate() {
                    let capacity = row.capacity_bytes.map_or_else(
                        || "Capacity not reported".to_owned(),
                        |bytes| format!("{} total capacity", pira_core::human_bytes(bytes)),
                    );
                    let disk = row.clone();
                    let checking = state.reading.as_deref() == Some(row.identifier.as_str());
                    let status = state.statuses.get(&row.identifier);
                    grid = grid.child(
                        panel(p)
                            .flex_1()
                            .min_w(px(230.))
                            .p_3()
                            .child(heading(row.identifier.clone(), p).truncate())
                            .child(label(capacity, p.muted))
                            .child(label(
                                if row.can_read_status() {
                                    status_text(status)
                                } else {
                                    "SMART unavailable: macOS did not identify this disk’s capacity"
                                },
                                p.text,
                            ))
                            .when(checking, |row| {
                                row.child(label("Reading this disk…", p.muted)).child(
                                    super::operation_progress::unknown(
                                        "macos-smart-progress",
                                        "Reading selected disk",
                                        p,
                                        this.motion && !cx.reduce_motion(),
                                    ),
                                )
                            })
                            .when(state.reading.is_none() && row.can_read_status(), |card| {
                                card.child(action(
                                    ("macos-read-disk-status", index),
                                    if status.is_some() {
                                        "Refresh SMART status"
                                    } else {
                                        "Read SMART status"
                                    },
                                    p,
                                    false,
                                    move |this, _, _, cx| this.read_macos_status(&disk, cx),
                                    cx,
                                ))
                            }),
                    );
                }
                card = card.child(grid);
            }
        }
    }
    card
}
