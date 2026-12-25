//! Explicit Windows Storage status cards and optional counters; no raw SMART or polling.
use super::{Palette, action, heading, label, panel};
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context, Div, div, prelude::*, px};
use pira_core::windows_health::{self, Condition, DiskStatus, Reliability, StatusError};

#[derive(Default)]
pub(crate) struct WindowsHealth {
    generation: u64,
    pending: bool,
    result: Option<Result<Vec<DiskStatus>, StatusError>>,
    reliability: Vec<Option<Result<Reliability, StatusError>>>,
    pending_reliability: Option<usize>,
}

impl WindowsHealth {
    pub(crate) fn leave(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.result = None;
        self.reliability.clear();
        // Keep pending until the original call exits so revisiting never
        // causes overlapping provider processes.
    }
}

impl Workspace {
    fn read_windows_disk_status(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Health
            || self.windows_health.pending
            || self.windows_health.pending_reliability.is_some()
        {
            return;
        }
        self.windows_health.pending = true;
        self.windows_health.result = None;
        self.windows_health.reliability.clear();
        let generation = self.windows_health.generation;
        let job = cx.background_spawn(async { windows_health::read_snapshot() });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |this, cx| {
                this.windows_health.pending = false;
                if this.page == Page::Health && this.windows_health.generation == generation {
                    this.windows_health.reliability =
                        vec![None; result.as_ref().map_or(0, Vec::len)];
                    this.windows_health.result = Some(result);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn read_windows_reliability(&mut self, index: usize, cx: &mut Context<Self>) {
        let state = &mut self.windows_health;
        if self.page != Page::Health || state.pending || state.pending_reliability.is_some() {
            return;
        }
        let Some(row) = state
            .result
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .and_then(|rows| rows.get(index))
        else {
            return;
        };
        let disk = row.reference();
        let generation = state.generation;
        state.pending_reliability = Some(index);
        let job = cx.background_spawn(async move { windows_health::read_reliability(&disk) });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |this, cx| {
                let state = &mut this.windows_health;
                state.pending_reliability = None;
                if this.page == Page::Health
                    && state.generation == generation
                    && let Some(row) = state.reliability.get_mut(index)
                {
                    *row = Some(result);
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

fn counter_rows(value: &Result<Reliability, StatusError>) -> Vec<String> {
    let n = match value {
        Ok(report) => report,
        Err(error) => return vec![format!("Counters unavailable: {error}")],
    };
    // Keep unavailable data explicit and separate from the condition verdict.
    let mut parts = Vec::new();
    if let Some(value) = n.temperature_celsius {
        parts.push(format!("Temperature: {value} °C"));
    }
    if let Some(value) = n.power_on_hours {
        parts.push(format!("Power-on: {value} h"));
    }
    if let Some(value) = n.wear_percent {
        parts.push(format!("Reported wear: {value}%"));
    }
    if parts.is_empty()
        && n.read_errors_uncorrected.is_none()
        && n.write_errors_uncorrected.is_none()
    {
        return vec!["Windows did not report any of these counters.".into()];
    }
    let mut rows = Vec::new();
    if !parts.is_empty() {
        rows.push(parts.join(" · "));
    }
    let count = |value: Option<u64>| {
        value.map_or_else(|| "not reported".to_owned(), |value| value.to_string())
    };
    rows.push(format!(
        "Uncorrected read errors: {}",
        count(n.read_errors_uncorrected)
    ));
    rows.push(format!(
        "Uncorrected write errors: {}",
        count(n.write_errors_uncorrected)
    ));
    rows
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let state = &this.windows_health;
    let mut card = panel(p)
        .child(heading("Drive status", p))
        .child(label(
            "Read Windows Storage status. Reading counters is optional, may wake a sleeping disk, and does not estimate remaining life.",
            p.muted,
        ))
        .child(if state.pending {
            div().child(label("Windows is reading the disk list…", p.muted)).child(super::operation_progress::unknown("windows-disk-list-progress", "Reading disk list", p, this.motion && !cx.reduce_motion()))
        } else if state.pending_reliability.is_some() {
            div().child(label("Refresh the disk list after the current reading.", p.muted))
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
                for (index, row) in rows.iter().enumerate() {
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
                            })
                            .when_some(
                                state.reliability.get(index).and_then(Option::as_ref),
                                |card, report| {
                                    card.children(
                                        counter_rows(report)
                                            .into_iter()
                                            .map(|row| label(row, p.text)),
                                    )
                                },
                            )
                            .child(if state.pending_reliability == Some(index) {
                                div()
                                    .child(label("Reading Windows counters…", p.muted))
                                    .child(super::operation_progress::unknown(
                                        "windows-disk-counter-progress",
                                        "Reading selected disk counters",
                                        p,
                                        this.motion && !cx.reduce_motion(),
                                    ))
                            } else {
                                div().child(action(
                                    ("windows-disk-counters", index),
                                    "Read counters",
                                    p,
                                    false,
                                    move |this, _, _, cx| this.read_windows_reliability(index, cx),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_rows_do_not_conflate_missing_errors_with_reported_zero() {
        let rows = counter_rows(&Ok(Reliability {
            temperature_celsius: None,
            power_on_hours: None,
            wear_percent: None,
            read_errors_uncorrected: Some(0),
            write_errors_uncorrected: None,
        }));
        assert_eq!(
            rows,
            [
                "Uncorrected read errors: 0",
                "Uncorrected write errors: not reported"
            ]
        );
    }
}
