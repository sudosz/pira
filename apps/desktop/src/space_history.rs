//! Read only previously saved aggregate space samples; do not run a scan.
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context, PathPromptOptions};
use pira_core::{history, human_bytes};
use std::{io, path::PathBuf};

const RECENT_LIMIT: usize = 20;

#[derive(Clone, Copy)]
pub enum Location {
    Scope,
    Store,
}

pub struct Recent {
    pub total: usize,
    pub newest: Vec<history::Point>,
}

impl Recent {
    fn from_points(points: Vec<history::Point>) -> Self {
        Self {
            total: points.len(),
            newest: points.into_iter().rev().take(RECENT_LIMIT).collect(),
        }
    }
}

#[derive(Default)]
pub struct SpaceHistory {
    pub scope: Option<PathBuf>,
    pub store: Option<PathBuf>,
    pub pending: bool,
    pub result: Option<Result<Recent, &'static str>>,
    generation: u64,
}

impl SpaceHistory {
    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.result = None;
    }
}

pub fn timestamp(nanos: u64) -> String {
    time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(nanos))
        .map(|date| {
            format!(
                "{}  {:02}:{:02}:{:02}.{:03} UTC",
                date.date(),
                date.hour(),
                date.minute(),
                date.second(),
                date.millisecond(),
            )
        })
        .unwrap_or_else(|_| "Time unavailable".into())
}

pub fn completeness(sample: &history::Sample) -> Option<String> {
    let mut reasons = Vec::new();
    if sample.cancelled {
        reasons.push("cancelled".into());
    }
    if sample.truncated {
        reasons.push("scan limit reached".into());
    }
    if sample.error_count > 0 {
        reasons.push(format!(
            "{} read {}",
            sample.error_count,
            if sample.error_count == 1 {
                "error"
            } else {
                "errors"
            }
        ));
    }
    if reasons.is_empty() {
        None
    } else {
        Some(reasons.join(" · "))
    }
}

pub fn difference(point: &history::Point) -> String {
    if completeness(&point.sample).is_some() {
        return "Not comparable".into();
    }
    let Some(delta) = point.logical_change_bytes else {
        return "No comparison".into();
    };
    let Ok(bytes) = u64::try_from(delta.unsigned_abs()) else {
        return "Unavailable".into();
    };
    let sign = match delta.cmp(&0) {
        std::cmp::Ordering::Less => "−",
        std::cmp::Ordering::Equal => "",
        std::cmp::Ordering::Greater => "+",
    };
    format!("{sign}{}", human_bytes(bytes))
}

fn friendly(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::NotFound => "The chosen scope or history store was not found.",
        io::ErrorKind::PermissionDenied => {
            "Check that the history store is private and both folders are accessible."
        }
        io::ErrorKind::InvalidInput => {
            "Choose an existing private history store and an accessible scope."
        }
        _ => "Could not read the saved samples. Check the store and its history files.",
    }
}

impl Workspace {
    pub fn choose_history_location(&mut self, location: Location, cx: &mut Context<Self>) {
        if self.page != Page::History || self.picker_open || self.space_history.pending {
            return;
        }
        self.picker_open = true;
        let generation = self.space_history.generation;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                match location {
                    Location::Scope => "Choose the folder used for saved samples",
                    Location::Store => "Choose the existing private history store",
                }
                .into(),
            ),
        });
        cx.spawn(async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update(cx, |this, cx| {
                this.picker_open = false;
                if this.page == Page::History && this.space_history.generation == generation {
                    match result {
                        Ok(Ok(Some(paths))) => if let Some(path) = paths.into_iter().next() {
                            this.space_history.invalidate();
                            match location {
                                Location::Scope => this.space_history.scope = Some(path),
                                Location::Store => this.space_history.store = Some(path),
                            }
                        },
                        Ok(Ok(None)) => {},
                        _ => this.space_history.result = Some(Err("Picker unavailable. Launch with --history STORE FOLDER, or try again.")),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn load_space_history(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.space_history;
        if self.page != Page::History || self.picker_open || model.pending {
            return;
        }
        let (Some(scope), Some(store)) = (model.scope.clone(), model.store.clone()) else {
            return;
        };
        model.invalidate();
        model.pending = true;
        let generation = model.generation;
        let work = cx.background_spawn(async move {
            history::list(&store, &scope)
                .map(Recent::from_points)
                .map_err(|err| friendly(&err))
        });
        cx.spawn(async move |weak, cx| {
            let outcome = work.await;
            let _ = weak.update(cx, |this, cx| {
                this.space_history.pending = false;
                if this.page == Page::History && this.space_history.generation == generation {
                    this.space_history.result = Some(outcome);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn point(nanos: u64, delta: Option<i128>, cancelled: bool, error_count: u64) -> history::Point {
        let sample = serde_json::from_value(json!({
            "schema": 1, "sampled_unix_ns": nanos, "logical_bytes": 7, "allocated_bytes": null,
            "files": 1, "directories": 1, "skipped_links": 0,
            "error_count": error_count, "truncated": false, "cancelled": cancelled,
        }))
        .unwrap();
        history::Point {
            sample,
            logical_change_bytes: delta,
        }
    }

    #[test]
    fn history_presentation_keeps_partial_samples_and_deltas_separate() {
        assert_eq!(timestamp(1_234_000_000), "1970-01-01  00:00:01.234 UTC");
        assert_eq!(difference(&point(0, None, false, 0)), "No comparison");
        assert_eq!(difference(&point(0, Some(0), false, 0)), "0 B");
        assert_eq!(difference(&point(0, Some(-5), false, 0)), "−5 B");
        assert_eq!(difference(&point(0, Some(42), false, 0)), "+42 B");
        let incomplete = point(0, Some(42), true, 1);
        assert_eq!(
            completeness(&incomplete.sample).as_deref(),
            Some("cancelled · 1 read error")
        );
        assert_eq!(difference(&incomplete), "Not comparable");
    }

    #[test]
    fn recent_preview_keeps_core_delta_for_the_first_visible_sample() {
        let recent = Recent::from_points((0..25).map(|n| point(n, Some(1), false, 0)).collect());
        assert_eq!(recent.total, 25);
        assert_eq!(recent.newest.len(), 20);
        assert_eq!(recent.newest[0].sample.sampled_unix_ns, 24);
        assert_eq!(recent.newest[19].sample.sampled_unix_ns, 5);
        assert_eq!(difference(&recent.newest[19]), "+1 B");
    }
}
