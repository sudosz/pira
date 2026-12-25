//! Calendar preview, plus explicit guarded Linux unit draft. Neither configures a scheduler.
use crate::{search_input::SearchInput, workspace::Workspace};
use gpui::{AppContext, Context, Entity};
use pira_core::backup;
use serde_json::Value;
use time::OffsetDateTime;

#[cfg(target_os = "linux")]
use super::systemd_draft::{self, CopyDraft, Inputs, UnitDraft};
#[cfg(target_os = "linux")]
use crate::workspace::Page;

pub const DAYS: [(&str, &str); 7] = [
    ("mon", "Mon"),
    ("tue", "Tue"),
    ("wed", "Wed"),
    ("thu", "Thu"),
    ("fri", "Fri"),
    ("sat", "Sat"),
    ("sun", "Sun"),
];

#[derive(Debug)]
pub struct Run {
    pub local: String,
    pub utc: String,
}

pub struct Draft {
    pub open: bool,
    pub at: Entity<SearchInput>,
    pub offset: Entity<SearchInput>,
    pub days: [bool; 7],
    pub preview: Option<Result<Vec<Run>, String>>,
    preview_inputs: Option<(String, String)>,
    #[cfg(target_os = "linux")]
    pub executable: Entity<SearchInput>,
    #[cfg(target_os = "linux")]
    pub source: Entity<SearchInput>,
    #[cfg(target_os = "linux")]
    pub unit_draft: Option<Result<UnitDraft, &'static str>>,
    #[cfg(target_os = "linux")]
    pub unit_pending: bool,
    #[cfg(target_os = "linux")]
    pub unit_feedback: Option<&'static str>,
    #[cfg(target_os = "linux")]
    unit_epoch: u64,
    #[cfg(target_os = "linux")]
    pub timer_status: Option<backup::timer_status::Report>,
    #[cfg(target_os = "linux")]
    pub timer_status_pending: bool,
    #[cfg(target_os = "linux")]
    timer_status_epoch: u64,
}

impl Draft {
    pub fn new(dark: bool, cx: &mut Context<Workspace>) -> Self {
        let at = cx.new(|cx| {
            SearchInput::with_placeholder(dark, "e.g. 02:00", cx)
                .with_accessible_name("Schedule time")
        });
        let offset = cx.new(|cx| {
            SearchInput::with_placeholder(dark, "e.g. +03:30", cx)
                .with_accessible_name("Fixed UTC offset")
        });
        for field in [&at, &offset] {
            cx.observe(field, |this, _, cx| {
                this.saved_backup.schedule.input_changed(cx);
                cx.notify();
            })
            .detach();
        }
        #[cfg(target_os = "linux")]
        let executable = cx.new(|cx| {
            SearchInput::with_path_placeholder(dark, "/usr/local/bin/pira", cx)
                .with_accessible_name("Installed Pira CLI path")
        });
        #[cfg(target_os = "linux")]
        let source = cx.new(|cx| {
            SearchInput::with_path_placeholder(dark, "Absolute source folder", cx)
                .with_accessible_name("Scheduled backup source")
        });
        #[cfg(target_os = "linux")]
        for field in [&executable, &source] {
            cx.observe(field, |this, _, cx| {
                this.saved_backup.schedule.clear_units();
                cx.notify();
            })
            .detach();
        }
        Self {
            open: false,
            at,
            offset,
            days: [true; 7],
            preview: None,
            preview_inputs: None,
            #[cfg(target_os = "linux")]
            executable,
            #[cfg(target_os = "linux")]
            source,
            #[cfg(target_os = "linux")]
            unit_draft: None,
            #[cfg(target_os = "linux")]
            unit_pending: false,
            #[cfg(target_os = "linux")]
            unit_feedback: None,
            #[cfg(target_os = "linux")]
            unit_epoch: 0,
            #[cfg(target_os = "linux")]
            timer_status: None,
            #[cfg(target_os = "linux")]
            timer_status_pending: false,
            #[cfg(target_os = "linux")]
            timer_status_epoch: 0,
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.clear_preview();
        #[cfg(target_os = "linux")]
        {
            self.timer_status_epoch = self.timer_status_epoch.wrapping_add(1);
            self.timer_status = None;
            self.timer_status_pending = false;
        }
    }

    pub fn toggle(&mut self, index: usize) {
        if let Some(day) = self.days.get_mut(index) {
            *day = !*day;
            self.clear_preview();
        }
    }

    fn clear_preview(&mut self) {
        self.preview = None;
        self.preview_inputs = None;
        #[cfg(target_os = "linux")]
        self.clear_units();
    }

    #[cfg(target_os = "linux")]
    fn clear_units(&mut self) {
        self.unit_epoch = self.unit_epoch.wrapping_add(1);
        self.unit_draft = None;
        self.unit_pending = false;
        self.unit_feedback = None;
    }

    #[cfg(target_os = "linux")]
    pub fn unit_inputs(
        &self,
        repository: Option<&std::path::Path>,
        password: Option<&std::path::Path>,
        cx: &Context<Workspace>,
    ) -> Option<Inputs> {
        if !self.open || !matches!(&self.preview, Some(Ok(_))) {
            return None;
        }
        let (at, offset) = self.preview_inputs.as_ref()?;
        if self.at.read(cx).query().trim() != at || self.offset.read(cx).query().trim() != offset {
            return None;
        }
        let weekdays = weekdays(self.days)?;
        Some(Inputs {
            executable: systemd_draft::input_path(self.executable.read(cx).query())?,
            source: systemd_draft::input_path(self.source.read(cx).query())?,
            repository: repository?.to_path_buf(),
            password: password?.to_path_buf(),
            at: at.clone(),
            offset: offset.clone(),
            weekdays,
        })
    }

    fn input_changed(&mut self, cx: &Context<Workspace>) {
        let unchanged = self.preview_inputs.as_ref().is_some_and(|(at, offset)| {
            self.at.read(cx).query().trim() == at && self.offset.read(cx).query().trim() == offset
        });
        if !unchanged {
            self.clear_preview();
        }
    }

    pub fn preview(&mut self, cx: &Context<Workspace>) {
        #[cfg(target_os = "linux")]
        self.clear_units();
        let at = self.at.read(cx).query().trim();
        let offset = self.offset.read(cx).query().trim();
        self.preview = Some(preview_runs(at, offset, self.days));
        self.preview_inputs =
            (at.len() <= 5 && offset.len() <= 6).then(|| (at.to_owned(), offset.to_owned()));
    }
}

/// Human-readable repetition summary; no timezone inference or scheduling.
pub fn repeat_label(days: [bool; 7]) -> String {
    match days {
        [true, true, true, true, true, true, true] => "Every day".into(),
        [true, true, true, true, true, false, false] => "Weekdays".into(),
        [false, false, false, false, false, true, true] => "Weekends".into(),
        [false, false, false, false, false, false, false] => "No days selected".into(),
        _ => DAYS
            .into_iter()
            .zip(days)
            .filter_map(|((_, name), selected)| selected.then_some(name))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn weekdays(days: [bool; 7]) -> Option<Option<String>> {
    let selected = DAYS
        .into_iter()
        .zip(days)
        .filter_map(|((key, _), selected)| selected.then_some(key))
        .collect::<Vec<_>>();
    (!selected.is_empty()).then(|| (selected.len() != DAYS.len()).then(|| selected.join(",")))
}

fn preview_runs(at: &str, offset: &str, days: [bool; 7]) -> Result<Vec<Run>, String> {
    let subset = weekdays(days).ok_or_else(|| "Select at least one day.".to_owned())?;
    let output = backup::preview_schedule(at, offset, subset.as_deref())
        .map_err(|error| error.to_string())?;
    display_runs(&output).ok_or_else(|| "Could not read the schedule preview.".into())
}

#[cfg(target_os = "linux")]
impl Workspace {
    pub fn check_systemd_status(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || !model.schedule.open
            || self.picker_open
            || model.busy.is_some()
            || model.schedule.timer_status_pending
        {
            return;
        }
        let draft = &mut model.schedule;
        draft.timer_status_epoch = draft.timer_status_epoch.wrapping_add(1);
        let epoch = draft.timer_status_epoch;
        draft.timer_status = None;
        draft.timer_status_pending = true;
        let task = cx.background_spawn(async move { backup::timer_status::report() });
        cx.spawn(async move |weak, cx| {
            let report = task.await;
            let _ = weak.update(cx, |this, cx| {
                let draft = &mut this.saved_backup.schedule;
                if this.page == Page::Backups && draft.open && draft.timer_status_epoch == epoch {
                    draft.timer_status_pending = false;
                    draft.timer_status = Some(report);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    pub fn review_systemd_schedule(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || self.picker_open
            || model.busy.is_some()
            || model.schedule.unit_pending
        {
            return;
        }
        let Some(inputs) =
            model
                .schedule
                .unit_inputs(model.repository.as_deref(), model.password.as_deref(), cx)
        else {
            return;
        };
        model.schedule.clear_units();
        model.schedule.unit_pending = true;
        let epoch = model.schedule.unit_epoch;
        let reviewed_inputs = inputs.clone();
        let task = cx.background_spawn(async move { UnitDraft::prepare(inputs) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_backup;
                if model.schedule.unit_epoch != epoch {
                    return;
                }
                model.schedule.unit_pending = false;
                if this.page == Page::Backups
                    && model
                        .schedule
                        .unit_inputs(model.repository.as_deref(), model.password.as_deref(), cx)
                        .as_ref()
                        == Some(&reviewed_inputs)
                {
                    model.schedule.unit_draft = Some(result);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn copy_systemd_schedule(&mut self, kind: CopyDraft, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || self.picker_open
            || model.busy.is_some()
            || model.schedule.unit_pending
        {
            return;
        }
        let Some(inputs) =
            model
                .schedule
                .unit_inputs(model.repository.as_deref(), model.password.as_deref(), cx)
        else {
            return;
        };
        let Some(Ok(draft)) = model
            .schedule
            .unit_draft
            .as_ref()
            .filter(|result| result.as_ref().is_ok_and(|draft| draft.inputs == inputs))
        else {
            return;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(draft.copy(kind).to_owned()));
        model.schedule.unit_feedback = Some(match kind {
            CopyDraft::Service => "Copied exact service draft. This did not install a timer.",
            CopyDraft::Timer => "Copied exact timer draft. This did not install a timer.",
            CopyDraft::Json => "Copied private plan JSON. This is not an active timer.",
        });
        cx.notify();
    }
}

fn display_runs(value: &Value) -> Option<Vec<Run>> {
    if value["mode"] != "schedule-preview"
        || value["configured"] != false
        || value["observes_daylight_saving_time"] != false
    {
        return None;
    }
    let rows = value["next_runs"]
        .as_array()
        .filter(|rows| rows.len() == 7)?;
    let mut prior = None;
    rows.iter()
        .map(|row| {
            let local = row["local_time"].as_str()?;
            let timestamp = row["unix_seconds"].as_i64()?;
            if prior.is_some_and(|last| timestamp <= last) {
                return None;
            }
            prior = Some(timestamp);
            let utc = OffsetDateTime::from_unix_timestamp(timestamp).ok()?;
            Some(Run {
                local: local.replace('T', " "),
                utc: format!("{} · {:02}:{:02}", utc.date(), utc.hour(), utc.minute()),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn repetition_summary_is_explicit_and_does_not_guess() {
        assert_eq!(repeat_label([true; 7]), "Every day");
        assert_eq!(
            repeat_label([true, true, true, true, true, false, false]),
            "Weekdays"
        );
        assert_eq!(
            repeat_label([false, false, false, false, false, true, true]),
            "Weekends"
        );
        assert_eq!(repeat_label([false; 7]), "No days selected");
        assert_eq!(
            repeat_label([true, false, true, false, false, false, true]),
            "Mon, Wed, Sun"
        );
    }

    #[test]
    fn weekly_preview_reports_local_and_utc_dates_across_midnight() {
        let runs = preview_runs(
            "02:00",
            "+03:30",
            [true, false, false, false, false, false, false],
        )
        .unwrap();
        assert_eq!(runs.len(), 7);
        assert!(
            runs.iter()
                .all(|run| run.local.ends_with(" 02:00:00+03:30"))
        );
        assert!(runs.iter().all(|run| run.utc.ends_with(" · 22:30")));
        assert!(
            runs.iter()
                .all(|run| !run.local.starts_with(&run.utc[..10]))
        );
        assert!(runs.windows(2).all(|pair| pair[0].local < pair[1].local));
    }

    #[test]
    fn invalid_inputs_or_untrusted_result_never_display_as_a_schedule() {
        assert!(preview_runs("02:00", "+00:00", [false; 7]).is_err());
        assert!(preview_runs("25:00", "+00:00", [true; 7]).is_err());
        assert!(preview_runs("02:00", "UTC", [true; 7]).is_err());
        let mut output = backup::preview_schedule("02:00", "+00:00", None).unwrap();
        output["configured"] = json!(true);
        assert!(display_runs(&output).is_none());
        output["configured"] = json!(false);
        output["next_runs"][1] = output["next_runs"][0].clone();
        assert!(display_runs(&output).is_none());
    }
}
