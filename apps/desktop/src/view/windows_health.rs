//! Explicit Windows Storage status cards; no SMART or periodic polling.
use super::{Palette, action, heading, label, panel};
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context, Div, div, prelude::*, px};
use pira_core::windows_health::{self, Condition, DiskStatus, StatusError};

#[derive(Default)]
pub(crate) struct WindowsHealth {
    generation: u64,
    pending: bool,
    result: Option<Result<Vec<DiskStatus>, StatusError>>,
}

impl WindowsHealth {
    pub(crate) fn leave(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.result = None;
        // Keep pending until the original call exits so revisiting never
        // causes overlapping provider processes.
    }
}

impl Workspace {
    fn read_windows_disk_status(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Health || self.windows_health.pending {
            return;
        }
        self.windows_health.pending = true;
        self.windows_health.result = None;
        let generation = self.windows_health.generation;
        let job = cx.background_spawn(async { windows_health::read_snapshot() });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |this, cx| {
                this.windows_health.pending = false;
                if this.page == Page::Health && this.windows_health.generation == generation {
                    this.windows_health.result = Some(result);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn condition_text(condition: Condition) -> &'static str {
    match condition {
        Condition::Healthy => "Windows reports healthy",
        Condition::Warning => "Windows reports a warning",
        Condition::Unhealthy => "Windows reports unhealthy",
        Condition::Unknown => "Windows status unavailable",
    }
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let state = &this.windows_health;
    let mut card = panel(p)
        .child(heading("Drive status", p))
        .child(label(
            "Read what the Windows Storage provider reports. This isn’t a SMART check or a lifespan estimate.",
            p.muted,
        ))
        .child(if state.pending {
            div().child(label("Windows is reading the disk list…", p.muted))
        } else {
            div().child(action(
                "windows-disk-status",
                if state.result.is_some() { "Refresh disk status" } else { "Read disk status" },
                p,
                true,
                |this, _, _, cx| this.read_windows_disk_status(cx),
                cx,
            ))
        });
    if let Some(result) = &state.result {
        match result {
            Err(error) => card = card.child(label(error.to_string(), p.text)),
            Ok(rows) if rows.is_empty() => {
                card = card.child(label("Windows returned no disk entries.", p.muted));
            }
            Ok(rows) => {
                let mut grid = div().flex().flex_wrap().items_start().gap_2();
                for row in rows {
                    let media = row.media.map_or("Media not reported", |kind| kind.label());
                    let capacity = row.capacity_bytes.map_or_else(
                        || "Capacity not reported".to_owned(),
                        pira_core::human_bytes,
                    );
                    let metadata = format!("{media} · {capacity}");
                    let ink = match (row.condition, this.dark) {
                        (Condition::Warning | Condition::Unhealthy, true) => 0xffc583,
                        (Condition::Warning | Condition::Unhealthy, false) => 0x7d420c,
                        (Condition::Healthy, _) => p.text,
                        (Condition::Unknown, _) => p.muted,
                    };
                    let operation = (!row.operational_states.is_empty()).then(|| {
                        row.operational_states
                            .iter()
                            .map(|state| state.label())
                            .collect::<Vec<_>>()
                            .join(" · ")
                    });
                    grid = grid.child(
                        panel(p)
                            .flex_1()
                            .min_w(px(190.))
                            .p_3()
                            .child(heading(row.name.clone(), p).truncate())
                            .child(label(metadata, p.dim))
                            .child(label(condition_text(row.condition), ink))
                            .when_some(operation, |card, report| {
                                card.child(label(format!("Operation: {report}"), p.muted))
                            }),
                    );
                }
                card = card.child(grid);
            }
        }
    }
    card
}
