//! Noninteractive cached reads, plus a separate opt-in NVMe refresh through UDisks.
use super::{Facts, ProbeError, Verdict, capture};
use serde_json::Value;
use std::{
    ffi::OsStr,
    fs::File,
    os::unix::fs::MetadataExt,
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
        refreshed_by_udisks: false,
    })
}

fn resolve_drive(owner: &str, block: &str, deadline: Instant) -> Option<(Value, String)> {
    let association = property(owner, block, BLOCK, "Drive", deadline)?;
    let object_value = typed_data(&association, "o")?;
    let object = object_value
        .as_str()
        .or_else(|| one(object_value)?.as_str())?;
    if !drive_object(object) {
        return None;
    }
    let object = object.to_owned();
    Some((association, object))
}

fn system_owner(deadline: Instant) -> Option<String> {
    let report = run(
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
    let owner = one(typed_data(&report, "s")?)?.as_str()?;
    unique_owner(owner).then(|| owner.to_owned())
}

fn snapshot_selected(
    owner: &str,
    block: &str,
    association: &Value,
    object: &str,
    deadline: Instant,
    refreshed_since: Option<u64>,
) -> Option<Facts> {
    let stamp = || {
        number(
            &property(owner, object, NVME, "SmartUpdated", deadline)?,
            "t",
        )
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let timestamp = fresh_timestamp(stamp()?, now)?;
    if refreshed_since.is_some_and(|minimum| timestamp < minimum) {
        return None;
    }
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
    if stamp()? != timestamp || &property(owner, block, BLOCK, "Drive", deadline)? != association {
        return None;
    }
    let mut facts = snapshot(timestamp, &temperature, &hours, &warnings, &attributes)?;
    facts.refreshed_by_udisks = refreshed_since.is_some();
    Some(facts)
}

pub(super) fn read_cached_nvme(controller: &Path, name: &OsStr) -> Option<Facts> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let owner = system_owner(deadline)?;
    let topology = std::fs::canonicalize(controller).ok()?;
    let name = name.to_str()?;
    let (namespace, namespace_name) = read_single_namespace(&topology, name)?;
    let block = format!("/org/freedesktop/UDisks2/block_devices/{namespace_name}");
    let (association, object) = resolve_drive(&owner, &block, deadline)?;
    let report = snapshot_selected(&owner, &block, &association, &object, deadline, None)?;
    if std::fs::canonicalize(controller).ok()? != topology
        || read_single_namespace(&topology, name)? != (namespace, namespace_name)
    {
        return None;
    }
    Some(report)
}

/// Live checks never adopt a new service owner or a replacement device.
pub(super) struct Target {
    controller: PathBuf,
    topology: PathBuf,
    identity: File,
    namespace: PathBuf,
    namespace_identity: File,
    namespace_name: String,
    name: String,
    owner: String,
    block: String,
    association: Value,
    object: String,
}

fn same_directory(path: &Path, pinned: &File) -> bool {
    pinned
        .metadata()
        .ok()
        .zip(path.metadata().ok())
        .is_some_and(|(a, b)| a.is_dir() && b.is_dir() && a.dev() == b.dev() && a.ino() == b.ino())
}

impl Target {
    fn still_selected(&self) -> bool {
        std::fs::canonicalize(&self.controller).ok().as_ref() == Some(&self.topology)
            && same_directory(&self.topology, &self.identity)
            && same_directory(&self.namespace, &self.namespace_identity)
            && read_single_namespace(&self.topology, &self.name)
                .is_some_and(|(path, name)| path == self.namespace && name == self.namespace_name)
    }

    pub(super) fn poll(&self) -> Result<Facts, ProbeError> {
        self.refresh(false)
    }

    fn refresh(&self, interactive: bool) -> Result<Facts, ProbeError> {
        let deadline = Instant::now() + Duration::from_secs(3);
        if !self.still_selected()
            || system_owner(deadline).as_deref() != Some(self.owner.as_str())
            || property(&self.owner, &self.block, BLOCK, "Drive", deadline).as_ref()
                != Some(&self.association)
        {
            return Err(ProbeError::SystemCheckUnconfirmed);
        }
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| ProbeError::SystemCheckUnconfirmed)?
            .as_secs();
        let (_, code) = capture(
            &mut smart_update_command(&self.owner, &self.object, interactive),
            Duration::from_secs(if interactive { 56 } else { 6 }),
        )?;
        if code != 0 {
            return Err(ProbeError::SystemCheckUnconfirmed);
        }
        let report = snapshot_selected(
            &self.owner,
            &self.block,
            &self.association,
            &self.object,
            Instant::now() + Duration::from_secs(3),
            Some(started),
        )
        .ok_or(ProbeError::SystemCheckUnconfirmed)?;
        if !self.still_selected() {
            return Err(ProbeError::SystemCheckUnconfirmed);
        }
        Ok(report)
    }
}

fn smart_update_command(owner: &str, object: &str, interactive: bool) -> Command {
    let mut command = Command::new("/usr/bin/busctl");
    command.env_remove("DBUS_SYSTEM_BUS_ADDRESS").args([
        "--system",
        "--auto-start=no",
        if interactive {
            "--allow-interactive-authorization=yes"
        } else {
            "--allow-interactive-authorization=no"
        },
        if interactive {
            "--timeout=55s"
        } else {
            "--timeout=5s"
        },
        "call",
        owner,
        object,
        NVME,
        "SmartUpdate",
        "a{sv}",
    ]);
    if interactive {
        command.arg("0");
    } else {
        command.args(["1", "auth.no_user_interaction", "b", "true"]);
    }
    command
}

/// Only the explicit in-app action can start the system service or ask polkit.
pub(super) fn start_nvme(controller: &Path, name: &OsStr) -> Result<(Facts, Target), ProbeError> {
    let topology = std::fs::canonicalize(controller).map_err(|_| ProbeError::UnsupportedDevice)?;
    let name = name.to_str().ok_or(ProbeError::InvalidDevice)?.to_owned();
    let (namespace, namespace_name) =
        read_single_namespace(&topology, &name).ok_or(ProbeError::UnsupportedDevice)?;
    let identity = File::open(&topology).map_err(|_| ProbeError::UnsupportedDevice)?;
    let namespace_identity = File::open(&namespace).map_err(|_| ProbeError::UnsupportedDevice)?;
    let block = format!("/org/freedesktop/UDisks2/block_devices/{namespace_name}");
    let owner = if let Some(owner) = system_owner(Instant::now() + Duration::from_secs(2)) {
        owner
    } else {
        let (_, code) = capture(
            Command::new("/usr/bin/busctl")
                .env_remove("DBUS_SYSTEM_BUS_ADDRESS")
                .args([
                    "--system",
                    "--auto-start=no",
                    "--allow-interactive-authorization=no",
                    "--timeout=5s",
                    "call",
                    "org.freedesktop.DBus",
                    "/org/freedesktop/DBus",
                    "org.freedesktop.DBus",
                    "StartServiceByName",
                    "su",
                    SERVICE,
                    "0",
                ]),
            Duration::from_secs(6),
        )
        .map_err(|_| ProbeError::SystemReaderUnavailable)?;
        if code != 0 {
            return Err(ProbeError::SystemReaderUnavailable);
        }
        system_owner(Instant::now() + Duration::from_secs(2))
            .ok_or(ProbeError::SystemReaderUnavailable)?
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    let (association, object) =
        resolve_drive(&owner, &block, deadline).ok_or(ProbeError::UnsupportedDevice)?;
    // Reject unsupported object types before invoking the interactive method.
    property(&owner, &object, NVME, "SmartUpdated", deadline)
        .and_then(|value| number(&value, "t"))
        .ok_or(ProbeError::UnsupportedDevice)?;
    let target = Target {
        controller: controller.to_owned(),
        topology,
        identity,
        namespace,
        namespace_identity,
        namespace_name,
        name,
        owner,
        block,
        association,
        object,
    };
    let report = target.refresh(true)?;
    Ok((report, target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn background_query_has_both_no_prompt_guards_and_no_service_activation() {
        let command = smart_update_command(":1.23", "/org/freedesktop/UDisks2/drives/test", false);
        let args: Vec<_> = command.get_args().collect();
        assert!(args.contains(&OsStr::new("--auto-start=no")));
        assert!(args.contains(&OsStr::new("--allow-interactive-authorization=no")));
        assert!(
            args.ends_with(
                &[
                    "SmartUpdate",
                    "a{sv}",
                    "1",
                    "auth.no_user_interaction",
                    "b",
                    "true"
                ]
                .map(OsStr::new)
            )
        );
        assert!(!args.contains(&OsStr::new("StartServiceByName")));
    }

    #[test]
    fn recreated_directory_cannot_reuse_pinned_device_identity() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("drive");
        std::fs::create_dir(&path).unwrap();
        let dir = File::open(&path).unwrap();
        assert!(same_directory(&path, &dir));
        std::fs::rename(&path, fixture.path().join("old-drive")).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(!same_directory(&path, &dir));
    }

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
