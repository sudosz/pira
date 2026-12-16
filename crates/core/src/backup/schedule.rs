//! Preview a fixed-offset daily rule. No repository access or system scheduling.
use serde_json::{Value, json};
use std::{
    io,
    time::{SystemTime, UNIX_EPOCH},
};

const DAY: i64 = 86_400;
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

fn plan(at: &str, offset: &str, now: i64) -> io::Result<Value> {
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
    if !(0..DAY * (LAST_DAY + 1)).contains(&now) {
        return Err(invalid("system clock is outside the supported date range"));
    }
    let now_local = now + offset_seconds;
    let mut day = now_local.div_euclid(DAY);
    if now_local.rem_euclid(DAY) >= seconds {
        day += 1;
    }
    let runs = (day..day + 7)
        .map(|day| {
            let date = calendar_date(day)
                .ok_or_else(|| invalid("next occurrence is outside the supported date range"))?;
            Ok(json!({
                "local_time": format!("{date}T{at}:00{offset}"),
                "unix_seconds": day * DAY + seconds - offset_seconds,
            }))
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(json!({
        "mode": "schedule-preview",
        "configured": false,
        "cadence": "daily",
        "local_time": at,
        "fixed_utc_offset": offset,
        "observes_daylight_saving_time": false,
        "next_runs": runs,
    }))
}

/// Preview the next seven future occurrences without opening a repository.
pub fn preview_daily_schedule(at: &str, offset: &str) -> io::Result<Value> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| invalid("system clock is before the Unix epoch"))?;
    let now = i64::try_from(now.as_secs())
        .map_err(|_| invalid("system clock is outside the supported date range"))?;
    plan(at, offset, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_plan_crosses_utc_midnight_and_leap_day() {
        // 2024-02-28T20:00Z; 2024-02-28 23:30 is exactly now and not future.
        let result = plan("23:30", "+03:30", 1_709_150_400).unwrap();
        let runs = result["next_runs"].as_array().unwrap();
        assert_eq!(runs.len(), 7);
        assert_eq!(runs[0]["local_time"], "2024-02-29T23:30:00+03:30");
        assert_eq!(runs[0]["unix_seconds"], 1_709_236_800);
        assert_eq!(runs[1]["local_time"], "2024-03-01T23:30:00+03:30");
        assert_eq!(result["configured"], false);
    }

    #[test]
    fn offset_crosses_the_epoch_and_bad_inputs_fail() {
        let result = plan("20:00", "-05:00", 0).unwrap();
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
            assert!(plan(time, offset, 0).is_err());
        }
    }
}
