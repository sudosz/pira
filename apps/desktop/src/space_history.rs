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

/// Only complete saved totals contribute to the vertical scale.
/// Missing samples preserve their slot and never add an invented zero.
pub struct ChartSample<'a> {
    pub point: &'a history::Point,
    pub height: Option<f32>,
}

pub fn chart_samples(newest: &[history::Point]) -> (Option<u64>, Vec<ChartSample<'_>>) {
    let complete = |point: &history::Point| {
        let sample = &point.sample;
        (!sample.truncated && !sample.cancelled && sample.error_count == 0)
            .then_some(sample.logical_bytes)
    };
    let max = newest.iter().filter_map(complete).max();
    let chart = newest
        .iter()
        .rev()
        .map(|point| {
            let height = complete(point).map(|bytes| match max {
                Some(max) if max > 0 => (bytes as f64 / max as f64) as f32,
                _ => 0.0,
            });
            ChartSample { point, height }
        })
        .collect();
    (max, chart)
}

#[derive(Default)]
pub struct SpaceHistory {
    pub scope: Option<PathBuf>,
    pub store: Option<PathBuf>,
    pub pending: bool,
    pub result: Option<Result<Recent, &'static str>>,
    generation: u64,
    #[cfg(target_os = "linux")]
    record: Option<(
        std::sync::Arc<history::CompleteCapture>,
        history::RecordReview,
    )>,
    #[cfg(target_os = "linux")]
    pub record_notice: Option<&'static str>,
    #[cfg(target_os = "linux")]
    pub record_busy: Option<&'static str>,
}

impl SpaceHistory {
    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.result = None;
        #[cfg(target_os = "linux")]
        {
            self.record = None;
        }
    }

    #[cfg(target_os = "linux")]
    fn select_capture_scope(&mut self, root: &std::path::Path) -> bool {
        if self.scope.as_deref() == Some(root) {
            return false;
        }
        self.invalidate();
        self.record_notice = None;
        self.scope = Some(root.to_owned());
        true
    }

    #[cfg(target_os = "linux")]
    pub fn reviewed_record(&self) -> Option<(&history::Sample, &history::RecordReview)> {
        self.record
            .as_ref()
            .map(|(capture, plan)| (capture.sample(), plan))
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
        #[cfg(target_os = "linux")]
        if self.space_history.record.is_some() {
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
                            #[cfg(target_os = "linux")]
                            {
                                this.space_history.record_notice = None;
                            }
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
        #[cfg(target_os = "linux")]
        if model.record.is_some() {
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

#[cfg(target_os = "linux")]
impl Workspace {
    pub fn use_history_capture_scope(
        &mut self,
        shown_root: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> bool {
        let model = &mut self.space_history;
        if self.page != Page::History || self.picker_open || model.pending || model.record.is_some()
        {
            return false;
        }
        // Don't select a different folder if the completed scan changed
        // between rendering the shortcut and activating it.
        if self
            .history_capture
            .as_ref()
            .is_some_and(|capture| capture.root() == shown_root)
            && model.select_capture_scope(shown_root)
        {
            cx.notify();
            return true;
        }
        false
    }

    pub fn scan_history_scope_in_overview(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::History
            || self.picker_open
            || self.space_history.pending
            || self.space_history.record.is_some()
            || self.cancel.is_some()
        {
            return;
        }
        let Some(scope) = self.space_history.scope.clone() else {
            return;
        };
        self.space_history.invalidate();
        self.page = Page::Overview;
        self.motion_epoch = self.motion_epoch.wrapping_add(1);
        self.scan_root(scope, cx);
    }

    pub fn prepare_history_record(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.space_history;
        if self.page != Page::History || self.picker_open || model.pending || model.record.is_some()
        {
            return;
        }
        let (Some(scope), Some(store), Some(capture)) = (
            model.scope.clone(),
            model.store.clone(),
            self.history_capture.clone(),
        ) else {
            return;
        };
        model.record_notice = None;
        model.pending = true;
        model.record_busy = Some("Checking the completed scan and private store…");
        let generation = model.generation;
        let work = cx.background_spawn(async move {
            let review = capture.prepare(&scope, &store)?;
            Ok::<_, io::Error>((capture, review))
        });
        cx.spawn(async move |weak, cx| {
            let outcome = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.space_history;
                model.pending = false;
                model.record_busy = None;
                if this.page == Page::History && model.generation == generation {
                    match outcome {
                        Ok(review) => model.record = Some(review),
                        Err(_) => model.record_notice = Some("Choose the original completed scan folder and an existing private history store outside it. Links are not supported for recording."),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn record_reviewed_history(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.space_history;
        if self.page != Page::History || self.picker_open || model.pending {
            return;
        }
        let Some((capture, review)) = model.record.take() else {
            return;
        };
        if !self
            .history_capture
            .as_ref()
            .is_some_and(|current| std::sync::Arc::ptr_eq(current, &capture))
        {
            model.record_notice =
                Some("The completed scan changed. Review the current capture again.");
            cx.notify();
            return;
        }
        model.pending = true;
        model.record_busy = Some("Saving one aggregate sample…");
        model.record_notice = None;
        let work = cx.background_spawn(async move { capture.save(review).map(|_| ()) });
        cx.spawn(async move |weak, cx| {
            let outcome = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.space_history;
                model.pending = false;
                model.record_busy = None;
                model.record_notice = Some(match outcome {
                    Ok(()) => {
                        model.result = None;
                        "Saved the completed scan at its original capture time. No new scan was run. Read saved history to see it."
                    }
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists =>
                        "This capture already has a sample in the store. The existing record was not changed.",
                    Err(_) =>
                        "Could not confirm the save. Check the reviewed locations and read saved history before retrying.",
                });
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn dismiss_history_record(&mut self, cx: &mut Context<Self>) {
        self.space_history.record = None;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn chart_uses_saved_order_and_does_not_scale_or_connect_partial_totals() {
        fn point(time: u64, bytes: u64, errors: u64) -> history::Point {
            let sample = serde_json::from_value(serde_json::json!({
                "schema": 1, "sampled_unix_ns": time, "logical_bytes": bytes,
                "allocated_bytes": null, "files": 1, "directories": 0, "skipped_links": 0,
                "error_count": errors, "truncated": false, "cancelled": false,
                "excluded_store": null
            }))
            .unwrap();
            history::Point {
                sample,
                logical_change_bytes: None,
            }
        }
        let points = [
            point(4, 20, 0),
            point(3, u64::MAX, 1),
            point(2, 10, 0),
            point(1, 0, 0),
        ];
        let (max, samples) = chart_samples(&points);
        assert_eq!(max, Some(20));
        assert_eq!(
            samples
                .iter()
                .map(|bar| bar.point.sample.sampled_unix_ns)
                .collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
        assert_eq!(
            samples.iter().map(|bar| bar.height).collect::<Vec<_>>(),
            [Some(0.), Some(0.5), None, Some(1.)]
        );
        assert_eq!(chart_samples(&points[1..2]).0, None);
        assert_eq!(chart_samples(&points[3..]).0, Some(0));
    }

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

    #[cfg(target_os = "linux")]
    #[test]
    fn using_completed_scan_updates_only_scope_and_invalidates_old_results() {
        let old = PathBuf::from("/fixtures/old");
        let new = PathBuf::from("/fixtures/current");
        let store = PathBuf::from("/private-store");
        let mut model = SpaceHistory {
            scope: Some(old),
            store: Some(store.clone()),
            result: Some(Ok(Recent::from_points(vec![]))),
            generation: 17,
            record_notice: Some("Previous scope"),
            ..SpaceHistory::default()
        };
        assert!(model.select_capture_scope(&new));
        assert_eq!(model.scope.as_deref(), Some(new.as_path()));
        assert_eq!(model.store.as_deref(), Some(store.as_path()));
        assert!(model.result.is_none());
        assert!(model.record_notice.is_none());
        assert_eq!(model.generation, 18);

        model.result = Some(Err("Current scope"));
        assert!(!model.select_capture_scope(&new));
        assert_eq!(model.generation, 18);
        assert!(matches!(model.result, Some(Err("Current scope"))));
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
