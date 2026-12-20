//! Preview a fixed-offset daily or selected-weekday rule. No repository access or system scheduling.
use serde_json::{Value, json};
use std::{
    io,
    path::{Component, Path},
    time::{SystemTime, UNIX_EPOCH},
};

const DAY: i64 = 86_400;
const SYSTEMD_DUE_WINDOW_SECONDS: i64 = 120;
const LAST_DAY: i64 = 2_932_896; // 9999-12-31

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn hhmm(bytes: &[u8], max_hour: u8) -> Option<(u8, u8)> {
    let [h1, h2, b':', m1, m2] = bytes else {
        return None;
    };
    if ![h1, h2, m1, m2].into_iter().all(u8::is_ascii_digit) {
        return None;
    }
    let hour = (h1 - b'0') * 10 + h2 - b'0';
    let minute = (m1 - b'0') * 10 + m2 - b'0';
    (hour <= max_hour && minute < 60).then_some((hour, minute))
}

fn calendar_date(day: i64) -> Option<String> {
    // First supported local day is 1969-12-31 (epoch, at a negative offset).
    if day == -1 {
        return Some("1969-12-31".to_owned());
    }
    if !(0..=LAST_DAY).contains(&day) {
        return None;
    }
    let mut remaining = day;
    for year in 1970..=9999 {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let year_days = if leap { 366 } else { 365 };
        if remaining >= year_days {
            remaining -= year_days;
            continue;
        }
        let months = [
            31,
            if leap { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        for (month, month_days) in months.into_iter().enumerate() {
            if remaining < month_days {
                return Some(format!("{year:04}-{:02}-{:02}", month + 1, remaining + 1));
            }
            remaining -= month_days;
        }
    }
    None
}

const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

fn enabled_days(rule: Option<&str>) -> io::Result<[bool; 7]> {
    let Some(rule) = rule else {
        return Ok([true; 7]);
    };
    let mut enabled = [false; 7];
    for day in rule.split(',') {
        let Some(index) = WEEKDAYS.iter().position(|name| *name == day) else {
            return Err(invalid(
                "use comma-separated weekdays: mon,tue,wed,thu,fri,sat,sun",
            ));
        };
        if std::mem::replace(&mut enabled[index], true) {
            return Err(invalid("each weekday can appear only once"));
        }
    }
    Ok(enabled)
}

fn time_parts(at: &str, offset: &str) -> io::Result<(i64, i64)> {
    let (hour, minute) = hhmm(at.as_bytes(), 23)
        .ok_or_else(|| invalid("use a 24-hour clock time in HH:MM format"))?;
    let Some((&sign @ (b'+' | b'-'), digits)) = offset.as_bytes().split_first() else {
        return Err(invalid("write a fixed UTC offset such as +03:30 or -05:00"));
    };
    let (oh, om) = hhmm(digits, 14)
        .filter(|&(h, m)| h < 14 || m == 0)
        .filter(|&(h, m)| sign != b'-' || h != 0 || m != 0)
        .ok_or_else(|| {
            invalid("write a fixed UTC offset from -14:00 to +14:00; use +00:00 for UTC")
        })?;
    let direction = if sign == b'-' { -1 } else { 1 };
    let offset_seconds = direction * (i64::from(oh) * 3600 + i64::from(om) * 60);
    let seconds = i64::from(hour) * 3600 + i64::from(minute) * 60;
    Ok((seconds, offset_seconds))
}

fn plan(at: &str, offset: &str, weekdays: Option<&str>, now: i64) -> io::Result<Value> {
    let enabled = enabled_days(weekdays)?;
    let (seconds, offset_seconds) = time_parts(at, offset)?;
    if !(0..DAY * (LAST_DAY + 1)).contains(&now) {
        return Err(invalid("system clock is outside the supported date range"));
    }
    let now_local = now + offset_seconds;
    let mut day = now_local.div_euclid(DAY);
    if now_local.rem_euclid(DAY) >= seconds {
        day += 1;
    }
    // The Unix epoch was Thursday. Match against the local date, not UTC.
    // Even a once-weekly rule yields seven results in 49 consecutive days.
    let runs = (day..day + 49)
        .filter(|day| enabled[(*day + 3).rem_euclid(7) as usize])
        .take(7)
        .map(|day| {
            let date = calendar_date(day)
                .ok_or_else(|| invalid("next occurrence is outside the supported date range"))?;
            Ok(json!({
                "local_time": format!("{date}T{at}:00{offset}"),
                "unix_seconds": day * DAY + seconds - offset_seconds,
            }))
        })
        .collect::<io::Result<Vec<_>>>()?;
    let mut report = json!({
        "mode": "schedule-preview",
        "configured": false,
        "cadence": "daily",
        "local_time": at,
        "fixed_utc_offset": offset,
        "observes_daylight_saving_time": false,
        "next_runs": runs,
    });
    if weekdays.is_some() {
        report["cadence"] = json!("selected-weekdays");
        report["weekdays"] = json!(
            WEEKDAYS
                .into_iter()
                .zip(enabled)
                .filter_map(|(day, include)| include.then_some(day))
                .collect::<Vec<_>>()
        );
    }
    Ok(report)
}

fn unix_now() -> io::Result<i64> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| invalid("system clock is before the Unix epoch"))?;
    i64::try_from(now.as_secs())
        .map_err(|_| invalid("system clock is outside the supported date range"))
}

/// Preview the next seven future occurrences without opening a repository.
pub fn preview_schedule(at: &str, offset: &str, weekdays: Option<&str>) -> io::Result<Value> {
    plan(at, offset, weekdays, unix_now()?)
}

fn systemd_due_at(at: &str, offset: &str, weekdays: Option<&str>, now: i64) -> io::Result<bool> {
    let enabled = enabled_days(weekdays)?;
    let (scheduled, offset) = time_parts(at, offset)?;
    if !(0..DAY * (LAST_DAY + 1)).contains(&now) {
        return Err(invalid("system clock is outside the supported date range"));
    }
    let local_now = now + offset;
    let today = local_now.div_euclid(DAY);
    let elapsed = local_now.rem_euclid(DAY) - scheduled;
    // A window opened just before midnight can still be active the next day.
    let (slot_day, age) = if elapsed < 0 {
        (today - 1, elapsed + DAY)
    } else {
        (today, elapsed)
    };
    Ok(age < SYSTEMD_DUE_WINDOW_SECONDS && enabled[(slot_day + 3).rem_euclid(7) as usize])
}

/// True only during the approved schedule slot's opening window. This is a
/// wall-clock gate, not evidence of timer activation or backup success.
pub fn systemd_schedule_due(at: &str, offset: &str, weekdays: Option<&str>) -> io::Result<bool> {
    systemd_due_at(at, offset, weekdays, unix_now()?)
}

/// Preview the next seven daily occurrences, using a fixed UTC offset.
pub fn preview_daily_schedule(at: &str, offset: &str) -> io::Result<Value> {
    preview_schedule(at, offset, None)
}

/// Inputs for a Linux systemd draft. A fingerprint comes from a separate,
/// explicitly reviewed `backup-fingerprint` command; it is not read at draft time.
pub struct SystemdScheduleOptions<'a> {
    pub at: &'a str,
    pub offset: &'a str,
    pub weekdays: Option<&'a str>,
    pub expect_repository_fingerprint: Option<&'a str>,
}

/// Render an unguarded Linux systemd draft for manual review. The named paths
/// are not accessed and no unit is installed, enabled, or run.
pub fn systemd_schedule(
    pira: &Path,
    source: &Path,
    repository: &Path,
    password_file: &Path,
    at: &str,
    offset: &str,
    weekdays: Option<&str>,
) -> io::Result<Value> {
    systemd_schedule_with_options(
        pira,
        source,
        repository,
        password_file,
        SystemdScheduleOptions {
            at,
            offset,
            weekdays,
            expect_repository_fingerprint: None,
        },
    )
}

/// Render a Linux systemd user timer and service for manual review, optionally
/// requiring a reviewed repository fingerprint before the service can back up.
pub fn systemd_schedule_with_options(
    pira: &Path,
    source: &Path,
    repository: &Path,
    password_file: &Path,
    options: SystemdScheduleOptions<'_>,
) -> io::Result<Value> {
    if !cfg!(target_os = "linux") {
        return Err(invalid("systemd backup units are only supported on Linux"));
    }
    let SystemdScheduleOptions {
        at,
        offset,
        weekdays,
        expect_repository_fingerprint,
    } = options;
    if let Some(pin) = expect_repository_fingerprint {
        super::validate_repository_fingerprint(pin)?;
    }
    fn path_arg(path: &Path) -> io::Result<&str> {
        let text = path
            .to_str()
            .ok_or_else(|| invalid("systemd unit paths must be UTF-8"))?;
        if text.len() > 4096
            || !text.starts_with('/')
            || text[1..]
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
            || text.chars().any(char::is_control)
            || text.contains(['"', '\\', '$', '%'])
            || path
                .components()
                .any(|part| !matches!(part, Component::RootDir | Component::Normal(_)))
        {
            return Err(invalid(
                "use an absolute, normalized path without control characters, quotes, backslashes, dollars or percent signs",
            ));
        }
        Ok(text)
    }
    let pira_arg = path_arg(pira)?;
    let source_arg = path_arg(source)?;
    let repo_arg = path_arg(repository)?;
    let pass_arg = path_arg(password_file)?;
    // This is a lexical check, not validation of aliases or mount identity.
    if pira.starts_with(repository) || repository.starts_with(pira) {
        return Err(invalid(
            "the Pira executable must be outside the backup repository",
        ));
    }
    if repository.starts_with(source)
        || source.starts_with(repository)
        || password_file.starts_with(source)
        || password_file.starts_with(repository)
        || pira == password_file
        || pira == source
    {
        return Err(invalid(
            "source, repository and password file must not overlap",
        ));
    }
    let enabled = enabled_days(weekdays)?;
    let (seconds, offset_seconds) = time_parts(at, offset)?;
    let utc = seconds - offset_seconds;
    let day_shift = utc.div_euclid(DAY);
    let minute_of_day = utc.rem_euclid(DAY) / 60;
    let mut utc_days = [false; 7];
    for (index, include) in enabled.into_iter().enumerate() {
        utc_days[(index as i64 + day_shift).rem_euclid(7) as usize] = include;
    }
    let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
        .into_iter()
        .zip(utc_days)
        .filter_map(|(name, include)| include.then_some(name))
        .collect::<Vec<_>>()
        .join(",");
    let weekday_prefix = if weekdays.is_none() {
        String::new()
    } else {
        format!("{days} ")
    };
    let calendar = format!(
        "{weekday_prefix}*-*-* {:02}:{:02}:00 UTC",
        minute_of_day / 60,
        minute_of_day % 60
    );
    let timer = format!(
        "[Unit]\nDescription=Pira local backup schedule\n\n[Timer]\nOnCalendar={calendar}\nAccuracySec=1s\nPersistent=no\nWakeSystem=no\nUnit=pira-local-backup.service\n\n[Install]\nWantedBy=timers.target\n"
    );
    // Paths are separate arguments, never expanded by a shell or systemd.
    // The pin is validated separately before it can enter the unit text.
    let (guard_note, guard_arg) = match expect_repository_fingerprint {
        Some(pin) => (
            "# A reviewed repository fingerprint is required at backup time.\n",
            format!(" --expect-repository-fingerprint \"{pin}\""),
        ),
        None => (
            "# No repository fingerprint is required at backup time.\n",
            String::new(),
        ),
    };
    // at/offset/weekdays were parsed above; no unvalidated text enters the unit.
    let days_arg = weekdays.map_or_else(String::new, |days| format!(" --weekdays \"{days}\""));
    let service = format!(
        "# Draft only: source and repository identities are not verified during generation. Do not use removable or replaceable mounts.\n{guard_note}\n[Unit]\nDescription=Pira local backup\n\n[Service]\nType=oneshot\nWorkingDirectory=/\nNoNewPrivileges=yes\nUMask=0077\nRestart=no\nEnvironment=PATH=/usr/local/bin:/usr/bin:/bin\nStandardOutput=null\nStandardError=null\nExecCondition=\"{pira_arg}\" backup-schedule-due --at \"{at}\" --utc-offset \"{offset}\"{days_arg}\nExecStart=\"{pira_arg}\" backup --repository \"{repo_arg}\" --password-file \"{pass_arg}\" create \"{source_arg}\"{guard_arg}\n"
    );
    Ok(json!({
        "mode": "systemd-user-unit-draft",
        "configured": false,
        "source_identity_verified": false,
        "repository_identity_verified": false,
        "repository_guarded_at_runtime": expect_repository_fingerprint.is_some(),
        "removable_media_supported": false,
        "start_window_seconds": SYSTEMD_DUE_WINDOW_SECONDS,
        "fixed_utc_offset": offset,
        "observes_daylight_saving_time": false,
        "files": [
            { "name": "pira-local-backup.service", "contents": service },
            { "name": "pira-local-backup.timer", "contents": timer }
        ]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn systemd_schedule_moves_local_sunday_to_monday_utc() {
        let result = systemd_schedule(
            Path::new("/opt/pira"),
            Path::new("/home/alex/project"),
            Path::new("/media/backup/repo"),
            Path::new("/home/alex/keys/pass"),
            "23:30",
            "-05:00",
            Some("sun"),
        )
        .unwrap();
        assert!(
            result["files"][1]["contents"]
                .as_str()
                .unwrap()
                .contains("OnCalendar=Mon *-*-* 04:30:00 UTC")
        );
        for path in ["/a/../b", "/a//b", "/a/", "relative", "/a\n[Service]"] {
            assert!(
                systemd_schedule(
                    Path::new("/opt/pira"),
                    Path::new(path),
                    Path::new("/r"),
                    Path::new("/p"),
                    "02:00",
                    "+00:00",
                    None,
                )
                .is_err()
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn systemd_draft_refuses_executables_overlapping_the_repository() {
        let draft = |pira| {
            systemd_schedule(
                Path::new(pira),
                Path::new("/example/home"),
                Path::new("/example/repo"),
                Path::new("/example/keys/pass"),
                "02:00",
                "+00:00",
                None,
            )
        };
        for pira in ["/example/repo", "/example/repo/bin/pira", "/example"] {
            let err = draft(pira).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
            assert_eq!(
                err.to_string(),
                "the Pira executable must be outside the backup repository"
            );
        }
        // A lexical prefix is not a shared component. A user-installed Pira
        // inside the (read-only) source remains valid.
        for pira in [
            "/example/repository/bin/pira",
            "/example/home/.local/bin/pira",
        ] {
            assert_eq!(draft(pira).unwrap()["configured"], false);
        }
    }

    #[test]
    fn systemd_due_checks_boundaries_and_local_slot_day() {
        // Local Thursday 23:59 at +03:30 passes into Friday while the slot is open.
        let due = |now| systemd_due_at("23:59", "+03:30", Some("thu"), now).unwrap();
        let start = 20 * 3600 + 29 * 60;
        assert!(!due(start - 1));
        assert!(due(start));
        assert!(due(start + 60));
        assert!(due(start + 119));
        assert!(!due(start + 120));
        assert!(!due(start + 12 * 3600)); // stale resume
        assert!(!due(start + DAY)); // Friday is not enabled
        assert!(due(start + 7 * DAY));
        assert!(systemd_due_at("25:10", "+00:00", None, start).is_err());
        assert!(systemd_due_at("03:00", "+00:00", None, -1).is_err());
    }

    #[test]
    fn daily_plan_crosses_utc_midnight_and_leap_day() {
        // 2024-02-28T20:00Z; 2024-02-28 23:30 is exactly now and not future.
        let result = plan("23:30", "+03:30", None, 1_709_150_400).unwrap();
        let runs = result["next_runs"].as_array().unwrap();
        assert_eq!(runs.len(), 7);
        assert_eq!(runs[0]["local_time"], "2024-02-29T23:30:00+03:30");
        assert_eq!(runs[0]["unix_seconds"], 1_709_236_800);
        assert_eq!(runs[1]["local_time"], "2024-03-01T23:30:00+03:30");
        assert_eq!(result["configured"], false);
    }

    #[test]
    fn weekdays_are_local_sorted_and_strictly_future() {
        // Wednesday 20:00 UTC is already Thursday 01:00 locally. Exactly now
        // must be skipped, even when the requested weekday matches.
        let result = plan("01:00", "+05:00", Some("sun,thu"), 1_709_150_400).unwrap();
        assert_eq!(result["weekdays"], json!(["thu", "sun"]));
        let runs = result["next_runs"].as_array().unwrap();
        assert_eq!(runs.len(), 7);
        assert_eq!(runs[0]["local_time"], "2024-03-03T01:00:00+05:00");
        assert_eq!(runs[1]["local_time"], "2024-03-07T01:00:00+05:00");
        let weekly = plan("00:00", "+00:00", Some("thu"), 0).unwrap();
        assert_eq!(weekly["next_runs"][6]["unix_seconds"], 49 * DAY);
        for invalid in ["", "fri,", "mon,mon", "monday", "mon;tue", "Mon"] {
            assert!(plan("09:00", "+00:00", Some(invalid), 0).is_err());
        }
    }

    #[test]
    fn offset_crosses_the_epoch_and_bad_inputs_fail() {
        let result = plan("20:00", "-05:00", None, 0).unwrap();
        assert_eq!(
            result["next_runs"][0]["local_time"],
            "1969-12-31T20:00:00-05:00"
        );
        assert_eq!(result["next_runs"][0]["unix_seconds"], 3600);
        for (time, offset) in [
            ("8:00", "+03:30"),
            ("24:00", "+00:00"),
            ("00:60", "+00:00"),
            ("09:00", "-00:00"),
            ("09:00", "+14:01"),
            ("09:00", "America/Chicago"),
        ] {
            assert!(plan(time, offset, None, 0).is_err());
        }
    }
}
