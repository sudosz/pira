//! Preview only. No repository metadata or scheduler is opened.
use crate::{search_input::SearchInput, workspace::Workspace};
use gpui::{AppContext, Context, Entity};
use pira_core::backup;
use serde_json::Value;
use time::OffsetDateTime;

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
}

impl Draft {
    pub fn new(dark: bool, cx: &mut Context<Workspace>) -> Self {
        let at = cx.new(|cx| SearchInput::with_placeholder(dark, "e.g. 02:00", cx));
        let offset = cx.new(|cx| SearchInput::with_placeholder(dark, "e.g. +03:30", cx));
        for field in [&at, &offset] {
            cx.observe(field, |this, _, cx| {
                this.saved_backup.schedule.input_changed(cx);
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
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.clear_preview();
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
        let at = self.at.read(cx).query().trim();
        let offset = self.offset.read(cx).query().trim();
        self.preview = Some(preview_runs(at, offset, self.days));
        self.preview_inputs =
            (at.len() <= 5 && offset.len() <= 6).then(|| (at.to_owned(), offset.to_owned()));
    }
}

fn preview_runs(at: &str, offset: &str, days: [bool; 7]) -> Result<Vec<Run>, String> {
    let weekdays = DAYS
        .into_iter()
        .zip(days)
        .filter_map(|((key, _), selected)| selected.then_some(key))
        .collect::<Vec<_>>();
    if weekdays.is_empty() {
        return Err("Select at least one day.".into());
    }
    let subset = (weekdays.len() != DAYS.len()).then(|| weekdays.join(","));
    let output = backup::preview_schedule(at, offset, subset.as_deref())
        .map_err(|error| error.to_string())?;
    display_runs(&output).ok_or_else(|| "Could not read the schedule preview.".into())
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
