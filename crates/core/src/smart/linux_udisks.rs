//! Reads SMART cache only; does not launch UDisks, request authorization or refresh a drive.
use super::{Facts, Verdict, capture};
use serde_json::Value;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const SERVICE: &str = "org.freedesktop.UDisks2";
const NVME: &str = "org.freedesktop.UDisks2.NVMe.Controller";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const MAX_AGE: u64 = 30 * 60;

fn permitted_char(ch: u8) -> bool {
    ch.is_ascii_alphanumeric() || ch == b'_'
}

fn drive_object(path: &str) -> bool {
    path.strip_prefix("/org/freedesktop/UDisks2/drives/")
        .is_some_and(|name| {
            !name.is_empty() && name.len() <= 256 && name.bytes().all(permitted_char)
        })
}

fn unique_owner(name: &str) -> bool {
    name.strip_prefix(':').is_some_and(|name| {
        name.len() <= 64
            && name.split('.').count() > 1
            && name
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    })
}

fn run(bus_args: &[&str], deadline: Instant) -> Option<Value> {
    let left = deadline.checked_duration_since(Instant::now())?;
    let (bytes, code) = capture(
        Command::new("/usr/bin/busctl")
            .env_remove("DBUS_SYSTEM_BUS_ADDRESS")
            .args([
                "--system",
                "--auto-start=no",
                "--allow-interactive-authorization=no",
                "--timeout=1s",
                "--json=short",
            ])
            .args(bus_args),
        left.min(Duration::from_millis(1250)),
    )
    .ok()?;
    (code == 0)
        .then(|| serde_json::from_slice(&bytes).ok())
        .flatten()
}

fn typed_data<'a>(report: &'a Value, signature: &str) -> Option<&'a Value> {
    (report.get("type")?.as_str()? == signature)
        .then(|| report.get("data"))
        .flatten()
}

fn one(value: &Value) -> Option<&Value> {
    let values = value.as_array()?;
    (values.len() == 1).then(|| &values[0])
}

fn number(value: &Value, signature: &str) -> Option<u64> {
    let data = typed_data(value, signature)?;
    data.as_u64().or_else(|| one(data)?.as_u64())
}

fn property(
    owner: &str,
    object: &str,
    interface: &str,
    property: &str,
    deadline: Instant,
) -> Option<Value> {
    run(
        &["get-property", owner, object, interface, property],
        deadline,
    )
}

fn read_single_namespace(topology: &Path, controller: &str) -> Option<(PathBuf, String)> {
    let mut found = None;
    let prefix = format!("{controller}n");
    for (count, entry) in std::fs::read_dir(topology).ok()?.enumerate() {
        if count == 512 {
            return None;
        }
        let entry = entry.ok()?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name
            .strip_prefix(&prefix)
            .is_some_and(|tail| !tail.is_empty() && tail.bytes().all(|ch| ch.is_ascii_digit()))
        {
            continue;
        }
        let namespace = std::fs::canonicalize(entry.path()).ok()?;
        if namespace.parent() != Some(topology)
            || std::fs::canonicalize(Path::new("/sys/class/block").join(name)).ok()? != namespace
            || found.replace((namespace, name.to_owned())).is_some()
        {
            return None;
        }
    }
    found
}

fn fresh_timestamp(timestamp: u64, now: u64) -> Option<u64> {
    (timestamp != 0 && now.checked_sub(timestamp).is_some_and(|age| age <= MAX_AGE))
        .then_some(timestamp)
}

fn snapshot(
    timestamp: u64,
    temperature: &Value,
    hours: &Value,
    warnings: &Value,
    attributes: &Value,
) -> Option<Facts> {
    let warnings = typed_data(warnings, "as")?.as_array()?;
    if !warnings.iter().all(Value::is_string) {
        return None;
    }
    let attrs = one(typed_data(attributes, "a{sv}")?)?.as_object()?;
    let attribute = |key, signature| number(attrs.get(key)?, signature);
    Some(Facts {
        verdict: if warnings.is_empty() {
            Verdict::Passed
        } else {
            Verdict::Failing
        },
        temperature_celsius: number(temperature, "q")
            .filter(|kelvin| (1..=473).contains(kelvin))
            .map(|kelvin| kelvin as i64 - 273),
        power_on_hours: number(hours, "t").filter(|&hours| hours != 0),
        nvme_percentage_used: attribute("percent_used", "y").filter(|&value| value <= 255),
        nvme_available_spare_percent: attribute("avail_spare", "y").filter(|&value| value <= 100),
        nvme_media_errors: attribute("media_errors", "t"),
        nvme_critical_warning_bits: None,
        reported_command_errors: false,
        temperature_only: false,
        cached_at_unix: Some(timestamp),
    })
}

pub(super) fn read_cached_nvme(controller: &Path, name: &OsStr) -> Option<Facts> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let owner_report = run(
        &[
            "call",
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetNameOwner",
            "s",
            SERVICE,
        ],
        deadline,
    )?;
    let owner = one(typed_data(&owner_report, "s")?)?.as_str()?;
    if !unique_owner(owner) {
        return None;
    }
    let topology = std::fs::canonicalize(controller).ok()?;
    let name = name.to_str()?;
    let (namespace, namespace_name) = read_single_namespace(&topology, name)?;
    let block = format!("/org/freedesktop/UDisks2/block_devices/{namespace_name}");
    let association = property(owner, &block, BLOCK, "Drive", deadline)?;
    let object_value = typed_data(&association, "o")?;
    let object = object_value
        .as_str()
        .or_else(|| one(object_value)?.as_str())?;
    if !drive_object(object) {
        return None;
    }
    let stamp = || {
        number(
            &property(owner, object, NVME, "SmartUpdated", deadline)?,
            "t",
        )
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let timestamp = fresh_timestamp(stamp()?, now)?;
    let attributes = run(
        &[
            "call",
            owner,
            object,
            NVME,
            "SmartGetAttributes",
            "a{sv}",
            "0",
        ],
        deadline,
    )?;
    let temperature = property(owner, object, NVME, "SmartTemperature", deadline)?;
    let hours = property(owner, object, NVME, "SmartPowerOnHours", deadline)?;
    let warnings = property(owner, object, NVME, "SmartCriticalWarning", deadline)?;
    if stamp()? != timestamp
        || property(owner, &block, BLOCK, "Drive", deadline)? != association
        || std::fs::canonicalize(controller).ok()? != topology
        || read_single_namespace(&topology, name)? != (namespace, namespace_name)
    {
        return None;
    }
    snapshot(timestamp, &temperature, &hours, &warnings, &attributes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_recent_valid_cache_can_report_health() {
        assert_eq!(fresh_timestamp(0, 1000), None);
        assert_eq!(fresh_timestamp(1001, 1000), None);
        assert_eq!(fresh_timestamp(199, 2000), None);
        assert_eq!(fresh_timestamp(200, 2000), Some(200));
        let temperature = json!({"type":"q","data":0});
        let hours = json!({"type":"t","data":0});
        let warnings = json!({"type":"as","data":["degraded"]});
        let attrs = json!({"type":"a{sv}","data":[{
            "percent_used":{"type":"y","data":105},
            "avail_spare":{"type":"y","data":101},
            "media_errors":{"type":"t","data":2}
        }]});
        let report = snapshot(200, &temperature, &hours, &warnings, &attrs).unwrap();
        assert_eq!(report.verdict, Verdict::Failing);
        assert_eq!(report.cached_at_unix, Some(200));
        assert_eq!(report.temperature_celsius, None);
        assert_eq!(report.power_on_hours, None);
        assert_eq!(report.nvme_percentage_used, Some(105));
        assert_eq!(report.nvme_available_spare_percent, None);
        assert_eq!(report.nvme_media_errors, Some(2));
        assert!(snapshot(200, &temperature, &hours, &Value::Null, &attrs).is_none());
        assert!(!drive_object(
            "/org/freedesktop/UDisks2/block_devices/nvme0n1"
        ));
        assert!(!unique_owner("org.freedesktop.UDisks2"));
    }
}
