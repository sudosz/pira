//! Read-only, on-demand SMART facts for one explicitly selected device.
//! See https://github.com/smartmontools/smartmontools/blob/main/src/smartctl.8.in
#[cfg(target_os = "linux")]
#[path = "smart/linux_udisks.rs"]
mod linux_udisks;

use serde::Serialize;
use serde_json::Value;
use std::{
    fmt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Sata,
    Nvme,
}

/// A locally visible candidate, not proof of SMART telemetry availability.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ListedDevice {
    pub path: PathBuf,
    pub kind: DeviceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Whole disk capacity from block metadata; NVMe controller sizes are not inferred.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capacity_bytes: Option<u64>,
    /// Whether the Linux block queue reports a rotating medium (SATA only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotational: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Passed,
    Failing,
    Unknown,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Facts {
    pub verdict: Verdict,
    pub temperature_celsius: Option<i64>,
    pub power_on_hours: Option<u64>,
    pub nvme_percentage_used: Option<u64>,
    pub nvme_available_spare_percent: Option<u64>,
    pub nvme_media_errors: Option<u64>,
    pub nvme_critical_warning_bits: Option<u8>,
    pub reported_command_errors: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub temperature_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_at_unix: Option<u64>,
    #[serde(skip)]
    pub refreshed_by_udisks: bool,
}

impl Facts {
    /// Estimated unused portion of the manufacturer's rated NVMe endurance.
    /// Neither missing wear data nor the drive verdict is a percentage.
    pub fn estimated_nvme_endurance_remaining(&self) -> Option<u64> {
        self.nvme_percentage_used
            .filter(|&used| used <= u8::MAX.into())
            .map(|used| 100_u64.saturating_sub(used))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeError {
    UnsupportedPlatform,
    UnsupportedDevice,
    InvalidDevice,
    ProviderUnavailable,
    PermissionDenied,
    Sleeping,
    WakeConsentRequired,
    SystemReaderUnavailable,
    SystemCheckUnconfirmed,
    NoTelemetry,
    ProviderFailed,
    TimedOut,
}

impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnsupportedPlatform => "the SMART provider is supported only on Linux",
            Self::UnsupportedDevice => {
                "this device does not expose the required SMART or standby checks"
            }
            Self::InvalidDevice => {
                "select an explicit whole /dev/sdX disk or /dev/nvmeN controller"
            }
            Self::ProviderUnavailable => "smartctl is not installed in a supported system location",
            Self::PermissionDenied => "the current user cannot read device telemetry",
            Self::Sleeping => "device in standby or sleep; no telemetry requested",
            Self::WakeConsentRequired => {
                "NVMe has no smartctl standby guard; explicit wake consent is required"
            }
            Self::SystemReaderUnavailable => "the UDisks system service is unavailable",
            Self::SystemCheckUnconfirmed => "UDisks did not confirm a new SMART reading",
            Self::NoTelemetry => "the provider returned no usable SMART facts",
            Self::ProviderFailed => "the read-only SMART query failed",
            Self::TimedOut => "the read-only SMART query timed out",
        })
    }
}
impl std::error::Error for ProbeError {}

pub fn parse_json(json: &[u8], exit: u8, kind: DeviceKind) -> Result<Facts, ProbeError> {
    let value: Value = serde_json::from_slice(json).map_err(|_| ProbeError::ProviderFailed)?;
    // Never return provider messages: device paths and serials can be present.
    let messages = || {
        value
            .pointer("/smartctl/messages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|m| m.get("string").and_then(Value::as_str))
    };
    if value
        .pointer("/smartctl/exit_status")
        .and_then(Value::as_u64)
        != Some(u64::from(exit))
    {
        return Err(ProbeError::ProviderFailed);
    }
    if messages().any(|message| {
        let message = message.to_ascii_lowercase();
        message.contains("permission denied") || message.contains("operation not permitted")
    }) {
        return Err(ProbeError::PermissionDenied);
    }
    if kind == DeviceKind::Sata {
        if exit == 3 {
            // smartctl's -n standby,3,5 deliberately returns 3 for a guarded
            // check, but the generic exit code is a bitmask. Require a positive
            // power-mode result rather than a keyword in a provider error.
            let sleeping = match value.get("power_mode") {
                Some(mode) => matches!(
                    mode.get("name").and_then(Value::as_str),
                    Some("STANDBY" | "SLEEP")
                ),
                None => messages().any(|message| {
                    matches!(
                        message.trim(),
                        "Device is in STANDBY mode, exit(3)" | "Device is in SLEEP mode, exit(3)"
                    )
                }),
            };
            return Err(if sleeping {
                ProbeError::Sleeping
            } else {
                ProbeError::ProviderFailed
            });
        }
        if exit == 5 {
            return Err(ProbeError::UnsupportedDevice);
        }
    }
    if exit & 0b11 != 0 {
        return Err(ProbeError::ProviderFailed);
    }
    if value
        .pointer("/smart_support/available")
        .and_then(Value::as_bool)
        == Some(false)
    {
        return Err(ProbeError::UnsupportedDevice);
    }
    let command_errors = exit & 0b100 != 0;
    let nvme = if kind == DeviceKind::Nvme {
        &value["nvme_smart_health_information_log"]
    } else {
        &Value::Null
    };
    let critical = nvme["critical_warning"]
        .as_u64()
        .and_then(|n| u8::try_from(n).ok());
    let verdict = match value
        .pointer("/smart_status/passed")
        .and_then(Value::as_bool)
    {
        _ if exit & 0b1000 != 0 || critical.is_some_and(|bits| bits != 0) => Verdict::Failing,
        Some(false) => Verdict::Failing,
        Some(true) if !command_errors => Verdict::Passed,
        _ => Verdict::Unknown,
    };
    let facts = Facts {
        verdict,
        temperature_celsius: value
            .pointer("/temperature/current")
            .and_then(Value::as_i64)
            .or_else(|| nvme["temperature"].as_i64()),
        power_on_hours: value
            .pointer("/power_on_time/hours")
            .and_then(Value::as_u64)
            .or_else(|| nvme["power_on_hours"].as_u64()),
        nvme_percentage_used: nvme["percentage_used"].as_u64(),
        nvme_available_spare_percent: nvme["available_spare"]
            .as_u64()
            .filter(|value| *value <= 100),
        nvme_media_errors: nvme["media_errors"].as_u64(),
        nvme_critical_warning_bits: critical,
        reported_command_errors: command_errors,
        temperature_only: false,
        cached_at_unix: None,
        refreshed_by_udisks: false,
    };
    if facts.verdict == Verdict::Unknown
        && facts.temperature_celsius.is_none()
        && facts.power_on_hours.is_none()
        && facts.nvme_percentage_used.is_none()
        && facts.nvme_available_spare_percent.is_none()
        && facts.nvme_media_errors.is_none()
        && facts.nvme_critical_warning_bits.is_none()
    {
        return Err(ProbeError::NoTelemetry);
    }
    Ok(facts)
}

#[cfg(target_os = "linux")]
/// Validate the device path shape without touching the filesystem or device.
pub fn device_kind(path: &Path) -> Result<DeviceKind, ProbeError> {
    let name = path
        .strip_prefix("/dev")
        .ok()
        .and_then(Path::to_str)
        .ok_or(ProbeError::InvalidDevice)?;
    if path.as_os_str() != Path::new("/dev").join(name).as_os_str() {
        return Err(ProbeError::InvalidDevice);
    }
    if name
        .strip_prefix("sd")
        .is_some_and(|tail| !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_lowercase()))
    {
        return Ok(DeviceKind::Sata);
    }
    if name
        .strip_prefix("nvme")
        .is_some_and(|tail| !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()))
    {
        return Ok(DeviceKind::Nvme);
    }
    Err(ProbeError::InvalidDevice)
}

#[cfg(not(target_os = "linux"))]
pub fn device_kind(_path: &Path) -> Result<DeviceKind, ProbeError> {
    Err(ProbeError::UnsupportedPlatform)
}

#[cfg(target_os = "linux")]
fn direct_ata(topology: &Path) -> bool {
    std::fs::canonicalize(topology).is_ok_and(|bus| {
        bus.components().any(|part| {
            part.as_os_str()
                .to_str()
                .and_then(|name| name.strip_prefix("ata"))
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        })
    })
}

#[cfg(target_os = "linux")]
fn inventory_field(path: &Path) -> Option<String> {
    use std::{fs::File, io::Read};
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(257)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 256 {
        return None;
    }
    let text = std::str::from_utf8(&bytes).ok()?.trim();
    // Do not display terminal controls or text direction overrides from a model field.
    (!text.is_empty() && text.is_ascii() && !text.chars().any(char::is_control))
        .then(|| text.to_owned())
}

#[cfg(target_os = "linux")]
fn inventory(
    sys_class: &Path,
    mut has_node: impl FnMut(&ListedDevice) -> Result<bool, ProbeError>,
) -> Result<Vec<ListedDevice>, ProbeError> {
    use std::{fs, io};
    const MAX_ENTRIES: usize = 4096;
    fn io_error(e: io::Error) -> ProbeError {
        match e.kind() {
            io::ErrorKind::PermissionDenied => ProbeError::PermissionDenied,
            _ => ProbeError::ProviderFailed,
        }
    }
    let mut entries_seen = 0;
    let mut devices = Vec::new();
    for (subsystem, kind) in [("block", DeviceKind::Sata), ("nvme", DeviceKind::Nvme)] {
        let entries = match fs::read_dir(sys_class.join(subsystem)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io_error(e)),
        };
        for entry in entries {
            if entries_seen == MAX_ENTRIES {
                return Err(ProbeError::ProviderFailed);
            }
            entries_seen += 1;
            let entry = entry.map_err(io_error)?;
            let path = Path::new("/dev").join(entry.file_name());
            if device_kind(&path) != Ok(kind)
                || (kind == DeviceKind::Sata && !direct_ata(&entry.path()))
            {
                continue;
            }
            let mut candidate = ListedDevice {
                path,
                kind,
                model: None,
                capacity_bytes: None,
                rotational: None,
            };
            if !has_node(&candidate)? {
                continue;
            }
            let topology = entry.path();
            match kind {
                DeviceKind::Sata => {
                    candidate.model = inventory_field(&topology.join("device/model"));
                    candidate.rotational = inventory_field(&topology.join("queue/rotational"))
                        .as_deref()
                        .and_then(|value| match value {
                            "0" => Some(false),
                            "1" => Some(true),
                            _ => None,
                        });
                    // Linux sysfs reports these units as 512-byte sectors.
                    candidate.capacity_bytes = inventory_field(&topology.join("size"))
                        .and_then(|value| value.parse::<u64>().ok())
                        .and_then(|sectors| sectors.checked_mul(512))
                        .filter(|&bytes| bytes > 0);
                }
                DeviceKind::Nvme => {
                    candidate.model = inventory_field(&topology.join("model"));
                }
            }
            devices.push(candidate);
        }
    }
    devices.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    Ok(devices)
}

/// Enumerate candidate device nodes via Linux sysfs and node metadata only.
/// Does not open device nodes, invoke smartctl, read serials or wake devices.
#[cfg(target_os = "linux")]
pub fn list_devices() -> Result<Vec<ListedDevice>, ProbeError> {
    use std::{fs, io, os::unix::fs::FileTypeExt};
    inventory(Path::new("/sys/class"), |device| {
        let metadata = match fs::symlink_metadata(&device.path) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                return Err(ProbeError::PermissionDenied);
            }
            Err(_) => return Err(ProbeError::ProviderFailed),
        };
        let ty = metadata.file_type();
        Ok(match device.kind {
            DeviceKind::Sata => ty.is_block_device(),
            DeviceKind::Nvme => ty.is_char_device(),
        })
    })
}

#[cfg(not(target_os = "linux"))]
pub fn list_devices() -> Result<Vec<ListedDevice>, ProbeError> {
    Err(ProbeError::UnsupportedPlatform)
}

#[cfg(target_os = "linux")]
pub fn read_device(path: &Path, allow_wake: bool) -> Result<Facts, ProbeError> {
    use std::{fs, io, os::unix::fs::FileTypeExt, time::Duration};
    let kind = device_kind(path)?;
    if kind == DeviceKind::Nvme && !allow_wake {
        return Err(ProbeError::WakeConsentRequired);
    }
    let ty = fs::symlink_metadata(path)
        .map_err(|error| match error.kind() {
            io::ErrorKind::PermissionDenied => ProbeError::PermissionDenied,
            _ => ProbeError::InvalidDevice,
        })?
        .file_type();
    if !(kind == DeviceKind::Sata && ty.is_block_device()
        || kind == DeviceKind::Nvme && ty.is_char_device())
    {
        return Err(ProbeError::InvalidDevice);
    }
    if kind == DeviceKind::Sata {
        // Restrict this initial provider to devices with a direct Linux ATA
        // ancestor. USB bridges, SAS, RAID and virtual disks are out of scope.
        let name = path.file_name().ok_or(ProbeError::InvalidDevice)?;
        if !direct_ata(&Path::new("/sys/class/block").join(name)) {
            return Err(ProbeError::UnsupportedDevice);
        }
    }
    let program = [
        "/usr/sbin/smartctl",
        "/usr/bin/smartctl",
        "/usr/local/sbin/smartctl",
        "/usr/local/bin/smartctl",
    ]
    .into_iter()
    .find(|candidate| Path::new(candidate).is_file())
    .ok_or(ProbeError::ProviderUnavailable)?;
    let mut command = smart_read_command(program, path, kind);
    let (output, exit) = capture(&mut command, Duration::from_secs(8))?;
    parse_json(&output, exit, kind)
}

#[cfg(target_os = "linux")]
fn smart_read_command(program: &str, path: &Path, kind: DeviceKind) -> std::process::Command {
    // This is a closed read-only recipe, not a pass-through to smartctl.
    // Keep device options typed and reject user-supplied flags at the path boundary.
    let mut command = std::process::Command::new(program);
    command.args(["-j", "-H", "-A", "-d"]);
    match kind {
        DeviceKind::Sata => {
            // Explicit SAT skips autodetection; fail closed when power mode is unknown.
            command.args(["sat", "-n", "standby,3,5"]);
        }
        DeviceKind::Nvme => {
            command.arg("nvme");
        }
    }
    command.arg(path).env("LC_ALL", "C");
    command
}

/// Desktop-only fallback: a permitted kernel sensor gives temperature, not SMART health.
/// This still requires the same one-shot NVMe wake approval as a direct check.
#[cfg(target_os = "linux")]
pub fn read_desktop_device(path: &Path, allow_wake: bool) -> Result<Facts, ProbeError> {
    match read_device(path, allow_wake) {
        Err(error @ (ProbeError::PermissionDenied | ProbeError::ProviderUnavailable))
            if allow_wake && device_kind(path) == Ok(DeviceKind::Nvme) =>
        {
            let name = path.file_name().ok_or(ProbeError::InvalidDevice)?;
            let topology = Path::new("/sys/class/nvme").join(name);
            linux_udisks::read_cached_nvme(&topology, name)
                .or_else(|| nvme_composite_temperature(&topology).map(temperature_sample))
                .ok_or(error)
        }
        other => other,
    }
}

/// Opaque, in-memory binding to the same drive and the same running UDisks instance.
/// It is not a credential and cannot be serialized or used to start a new service.
pub struct DesktopNvmeMonitor {
    #[cfg(target_os = "linux")]
    target: linux_udisks::Target,
}

impl DesktopNvmeMonitor {
    /// Never shows an authorization prompt. A refusal stops the caller's live session.
    pub fn poll(&self) -> Result<Facts, ProbeError> {
        #[cfg(target_os = "linux")]
        return self.target.poll();
        #[cfg(not(target_os = "linux"))]
        Err(ProbeError::UnsupportedPlatform)
    }
}

/// Run an explicit one-shot NVMe system health check without elevating the app.
pub fn refresh_desktop_nvme(path: &Path, allow_wake: bool) -> Result<Facts, ProbeError> {
    start_desktop_nvme_monitor(path, allow_wake).map(|(facts, _)| facts)
}

/// Request interactive system access for this drive only, and bind future silent reads.
pub fn start_desktop_nvme_monitor(
    path: &Path,
    allow_wake: bool,
) -> Result<(Facts, DesktopNvmeMonitor), ProbeError> {
    #[cfg(target_os = "linux")]
    {
        if device_kind(path)? != DeviceKind::Nvme {
            return Err(ProbeError::UnsupportedDevice);
        }
        if !allow_wake {
            return Err(ProbeError::WakeConsentRequired);
        }
        let name = path.file_name().ok_or(ProbeError::InvalidDevice)?;
        let (facts, target) =
            linux_udisks::start_nvme(&Path::new("/sys/class/nvme").join(name), name)?;
        Ok((facts, DesktopNvmeMonitor { target }))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (path, allow_wake);
        Err(ProbeError::UnsupportedPlatform)
    }
}

#[cfg(target_os = "linux")]
fn temperature_sample(temperature_celsius: i64) -> Facts {
    Facts {
        verdict: Verdict::Unknown,
        temperature_celsius: Some(temperature_celsius),
        power_on_hours: None,
        nvme_percentage_used: None,
        nvme_available_spare_percent: None,
        nvme_media_errors: None,
        nvme_critical_warning_bits: None,
        reported_command_errors: false,
        temperature_only: true,
        cached_at_unix: None,
        refreshed_by_udisks: false,
    }
}

#[cfg(target_os = "linux")]
fn nvme_composite_temperature(controller: &Path) -> Option<i64> {
    // Only a composite 'nvme' sensor canonically attached to this controller.
    // Never read a similarly named sensor on a different device or a generic
    // motherboard temperature.
    let topology = std::fs::canonicalize(controller).ok()?;
    let entries = std::fs::read_dir(&topology).ok()?;
    let mut candidate = None;
    for (count, item) in entries.enumerate() {
        if count == 512 {
            return None;
        }
        let item = item.ok()?;
        let name = item.file_name();
        if !name.to_str().is_some_and(|name| {
            name.strip_prefix("hwmon")
                .is_some_and(|tail| !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()))
        }) {
            continue;
        }
        let sensor = std::fs::canonicalize(item.path()).ok()?;
        if sensor.parent() != Some(&topology)
            || inventory_field(&sensor.join("name")).as_deref() != Some("nvme")
            || inventory_field(&sensor.join("temp1_label")).as_deref() != Some("Composite")
        {
            continue;
        }
        if candidate.replace(sensor).is_some() {
            return None;
        }
    }
    let sensor = candidate?;
    let input = sensor.join("temp1_input");
    if !std::fs::symlink_metadata(&input)
        .ok()?
        .file_type()
        .is_file()
    {
        return None;
    }
    let millidegrees = inventory_field(&input)?.parse::<i64>().ok()?;
    if !(-273_150..=200_000).contains(&millidegrees) {
        return None;
    }
    (std::fs::canonicalize(controller).ok()? == topology)
        .then(|| (millidegrees + 500).div_euclid(1000))
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) fn capture(
    command: &mut std::process::Command,
    timeout: std::time::Duration,
) -> Result<(Vec<u8>, u8), ProbeError> {
    use std::{
        io::{self, Read},
        process::Stdio,
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| match error.kind() {
            io::ErrorKind::PermissionDenied => ProbeError::PermissionDenied,
            io::ErrorKind::NotFound => ProbeError::ProviderUnavailable,
            _ => ProbeError::ProviderFailed,
        })?;
    const LIMIT: u64 = 256 * 1024;
    let stdout = child.stdout.take().expect("stdout is piped");
    let (sender, reader) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut output = Vec::new();
        let result = stdout
            .take(LIMIT + 1)
            .read_to_end(&mut output)
            .map(|_| output);
        let _ = sender.send(result);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            result => {
                let _ = child.kill();
                // Reap off the caller thread: a device stuck in kernel I/O
                // can delay process termination after SIGKILL.
                thread::spawn(move || {
                    let _ = child.wait();
                });
                return Err(if result.is_ok() {
                    ProbeError::TimedOut
                } else {
                    ProbeError::ProviderFailed
                });
            }
        }
    };
    let output = reader
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => ProbeError::TimedOut,
            mpsc::RecvTimeoutError::Disconnected => ProbeError::ProviderFailed,
        })?
        .map_err(|_| ProbeError::ProviderFailed)?;
    if output.len() as u64 > LIMIT {
        return Err(ProbeError::ProviderFailed);
    }
    let exit = status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .ok_or(ProbeError::ProviderFailed)?;
    Ok((output, exit))
}

#[cfg(not(target_os = "linux"))]
pub fn read_device(_path: &Path, _allow_wake: bool) -> Result<Facts, ProbeError> {
    Err(ProbeError::UnsupportedPlatform)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn health_command_is_read_only_and_keeps_the_sata_standby_guard() {
        for (kind, path, expected) in [
            (
                DeviceKind::Sata,
                "/dev/sdz",
                &[
                    "-j",
                    "-H",
                    "-A",
                    "-d",
                    "sat",
                    "-n",
                    "standby,3,5",
                    "/dev/sdz",
                ][..],
            ),
            (
                DeviceKind::Nvme,
                "/dev/nvme99999",
                &["-j", "-H", "-A", "-d", "nvme", "/dev/nvme99999"][..],
            ),
        ] {
            // Inspect arguments only. No program is started and no device is opened.
            let command = smart_read_command("/nonexistent/pira-test", Path::new(path), kind);
            assert!(command.get_args().eq(expected.iter().copied()));
        }
        assert!(matches!(
            read_device(Path::new("/dev/nvme99999"), false),
            Err(ProbeError::WakeConsentRequired)
        ));
        assert!(device_kind(Path::new("--test=long")).is_err());
    }

    #[test]
    fn nvme_endurance_is_not_a_health_score_or_a_guess() {
        let mut facts = parse_json(
            br#"{"smartctl":{"exit_status":0},"smart_status":{"passed":false},"nvme_smart_health_information_log":{"percentage_used":3}}"#,
            0, DeviceKind::Nvme,
        ).unwrap();
        assert_eq!(facts.estimated_nvme_endurance_remaining(), Some(97));
        assert_eq!(facts.verdict, Verdict::Failing);
        facts.nvme_percentage_used = Some(0);
        assert_eq!(facts.estimated_nvme_endurance_remaining(), Some(100));
        for used in [100, 125, 255] {
            facts.nvme_percentage_used = Some(used);
            assert_eq!(facts.estimated_nvme_endurance_remaining(), Some(0));
        }
        for unavailable in [None, Some(256)] {
            facts.nvme_percentage_used = unavailable;
            assert_eq!(facts.estimated_nvme_endurance_remaining(), None);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn lists_only_visible_direct_ata_and_nvme_controller_metadata() {
        use std::{fs, os::unix::fs::symlink};

        let area = tempfile::tempdir().unwrap();
        let root = area.path();
        let sys = root.join("class");
        fs::create_dir_all(sys.join("block")).unwrap();
        fs::create_dir(sys.join("nvme")).unwrap();

        for (entry, bus) in [
            ("sda", "ata1"),
            ("sda1", "ata1"),
            ("sdb", "usb1"),
            ("sdc", "ata2"),
            ("sdd", "ata-controller"),
            ("sde", "ata3"),
            ("sdf", "ata3"),
            ("sdg", "ata3"),
        ] {
            let topology = root.join("devices").join(bus).join(entry);
            fs::create_dir_all(&topology).unwrap();
            symlink(&topology, sys.join("block").join(entry)).unwrap();
        }
        for entry in ["nvme1", "nvme0", "nvme0n1"] {
            fs::create_dir(sys.join("nvme").join(entry)).unwrap();
        }
        fs::write(sys.join("nvme/nvme0/model"), "Fixture NVMe   \n").unwrap();
        fs::create_dir(sys.join("block/sda/device")).unwrap();
        fs::write(sys.join("block/sda/device/model"), "  Fixture SATA\n").unwrap();
        fs::write(sys.join("block/sda/size"), "8192\n").unwrap();
        for (name, flag) in [("sda", "1"), ("sde", "0"), ("sdf", "2")] {
            let queue = sys.join("block").join(name).join("queue");
            fs::create_dir(&queue).unwrap();
            fs::write(queue.join("rotational"), format!("{flag}\n")).unwrap();
        }
        let mut consulted = Vec::new();
        let devices = inventory(&sys, |candidate| {
            consulted.push(candidate.clone());
            // The expected unprivileged /dev view is synthetic metadata.
            Ok(!candidate.path.ends_with("sdc") && !candidate.path.ends_with("nvme1"))
        })
        .unwrap();
        assert_eq!(
            devices,
            [
                ListedDevice {
                    path: "/dev/nvme0".into(),
                    kind: DeviceKind::Nvme,
                    model: Some("Fixture NVMe".into()),
                    capacity_bytes: None,
                    rotational: None,
                },
                ListedDevice {
                    path: "/dev/sda".into(),
                    kind: DeviceKind::Sata,
                    model: Some("Fixture SATA".into()),
                    capacity_bytes: Some(4_194_304),
                    rotational: Some(true),
                },
                ListedDevice {
                    path: "/dev/sde".into(),
                    kind: DeviceKind::Sata,
                    model: None,
                    capacity_bytes: None,
                    rotational: Some(false),
                },
                ListedDevice {
                    path: "/dev/sdf".into(),
                    kind: DeviceKind::Sata,
                    model: None,
                    capacity_bytes: None,
                    rotational: None,
                },
                ListedDevice {
                    path: "/dev/sdg".into(),
                    kind: DeviceKind::Sata,
                    model: None,
                    capacity_bytes: None,
                    rotational: None,
                },
            ],
        );
        consulted.sort_unstable_by(|left, right| left.path.cmp(&right.path));
        assert_eq!(
            consulted
                .iter()
                .map(|d| d.path.to_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "/dev/nvme0",
                "/dev/nvme1",
                "/dev/sda",
                "/dev/sdc",
                "/dev/sde",
                "/dev/sdf",
                "/dev/sdg",
            ],
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn optional_composite_sensor_is_exact_and_never_implies_smart_health() {
        use std::{fs, os::unix::fs::symlink};

        let dir = tempfile::tempdir().unwrap();
        let controller = dir.path().join("nvme0");
        let unrelated = dir.path().join("hwmon9");
        let correct = controller.join("hwmon7");
        fs::create_dir_all(&controller).unwrap();
        fs::create_dir_all(&unrelated).unwrap();
        symlink(&unrelated, controller.join("hwmon9")).unwrap();
        for (p, sample) in [(&unrelated, "65000"), (&correct, "42500")] {
            fs::create_dir_all(p).unwrap();
            fs::write(p.join("name"), "nvme").unwrap();
            fs::write(p.join("temp1_label"), "Composite").unwrap();
            fs::write(p.join("temp1_input"), sample).unwrap();
        }
        let temperature = nvme_composite_temperature(&controller).unwrap();
        assert_eq!(temperature, 43);
        let facts = temperature_sample(temperature);
        assert_eq!(facts.verdict, Verdict::Unknown);
        assert!(facts.temperature_only);
        assert_eq!(facts.nvme_percentage_used, None);
        assert_eq!(facts.nvme_critical_warning_bits, None);
        fs::write(correct.join("temp1_input"), "9999999").unwrap();
        assert_eq!(nvme_composite_temperature(&controller), None);
        fs::write(correct.join("temp1_input"), "45500").unwrap();
        fs::write(correct.join("temp1_label"), "Sensor 1").unwrap();
        assert_eq!(nvme_composite_temperature(&controller), None);
        fs::write(correct.join("temp1_label"), "Composite").unwrap();
        fs::remove_file(correct.join("temp1_input")).unwrap();
        symlink(unrelated.join("temp1_input"), correct.join("temp1_input")).unwrap();
        assert_eq!(nvme_composite_temperature(&controller), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn missing_optional_class_is_empty_but_malformed_class_is_not() {
        let area = tempfile::tempdir().unwrap();
        let root = area.path();
        let no_candidate = |_: &ListedDevice| panic!("no candidate should be consulted");
        assert!(inventory(root, no_candidate).unwrap().is_empty());
        std::fs::write(root.join("block"), "not a class directory").unwrap();
        assert_eq!(
            inventory(root, no_candidate),
            Err(ProbeError::ProviderFailed)
        );
    }

    #[test]
    fn nvme_facts_use_protocol_fields_and_discard_identifiers() {
        let report = br#"{
          "smartctl": {"exit_status": 0}, "serial_number": "SECRET",
          "device": {"name": "/dev/nvme123", "protocol": "NVMe"},
          "smart_status": {"passed": true},
          "nvme_smart_health_information_log": {
            "critical_warning": 2, "temperature": 47, "available_spare": 100,
            "percentage_used": 105, "media_errors": 9, "power_on_hours": 11
          }
        }"#;
        let facts = parse_json(report, 0, DeviceKind::Nvme).unwrap();
        assert_eq!(facts.verdict, Verdict::Failing);
        assert_eq!(facts.nvme_percentage_used, Some(105));
        assert_eq!(facts.temperature_celsius, Some(47));
        assert_eq!(facts.nvme_media_errors, Some(9));
        assert!(!serde_json::to_string(&facts).unwrap().contains("SECRET"));
        assert!(!serde_json::to_string(&facts).unwrap().contains("/dev/"));
    }

    #[test]
    fn ata_partial_output_and_unknown_are_not_green() {
        let report = br#"{"smartctl":{"exit_status":4},"smart_status":{"passed":true},"temperature":{"current":29}}"#;
        let facts = parse_json(report, 4, DeviceKind::Sata).unwrap();
        assert_eq!(facts.verdict, Verdict::Unknown);
        assert!(facts.reported_command_errors);
        assert_eq!(facts.nvme_percentage_used, None);
        assert_eq!(
            parse_json(br#"{"smartctl":{"exit_status":0}}"#, 0, DeviceKind::Sata),
            Err(ProbeError::NoTelemetry)
        );
    }

    #[test]
    fn flags_and_refusals_do_not_surface_raw_provider_output() {
        for (exit, report, expected) in [
            (
                3,
                r#"{"smartctl":{"exit_status":3,"messages":[{"string":"Device is in STANDBY mode, exit(3)"}]}}"#,
                ProbeError::Sleeping,
            ),
            (
                5,
                r#"{"smartctl":{"exit_status":5}}"#,
                ProbeError::UnsupportedDevice,
            ),
            (
                2,
                r#"{"smartctl":{"exit_status":2,"messages":[{"string":"Open failed: Permission denied"}]}}"#,
                ProbeError::PermissionDenied,
            ),
            (
                0,
                r#"{"smartctl":{"exit_status":1}}"#,
                ProbeError::ProviderFailed,
            ),
        ] {
            assert_eq!(
                parse_json(report.as_bytes(), exit, DeviceKind::Sata),
                Err(expected)
            );
        }
        let facts = parse_json(br#"{"smartctl":{"exit_status":8}}"#, 8, DeviceKind::Sata).unwrap();
        assert_eq!(facts.verdict, Verdict::Failing);
    }

    #[test]
    fn only_confirmed_ata_guard_results_are_reported_as_asleep() {
        for (report, kind, expected) in [
            (
                r#"{"smartctl":{"exit_status":3},"power_mode":{"name":"STANDBY","ata_value":0}}"#,
                DeviceKind::Sata,
                ProbeError::Sleeping,
            ),
            (
                r#"{"smartctl":{"exit_status":3,"messages":[{"string":"Device is in SLEEP mode, exit(3)"}]}}"#,
                DeviceKind::Sata,
                ProbeError::Sleeping,
            ),
            (
                r#"{"smartctl":{"exit_status":3,"messages":[{"string":"Could not check standby"}]}}"#,
                DeviceKind::Sata,
                ProbeError::ProviderFailed,
            ),
            (
                r#"{"smartctl":{"exit_status":3,"messages":[{"string":"Device is in STANDBY mode, exit(3)"}]},"power_mode":{"name":"ACTIVE or IDLE"}}"#,
                DeviceKind::Sata,
                ProbeError::ProviderFailed,
            ),
            (
                r#"{"smartctl":{"exit_status":3,"messages":[{"string":"Open failed: Permission denied"}]},"power_mode":{"name":"SLEEP"}}"#,
                DeviceKind::Sata,
                ProbeError::PermissionDenied,
            ),
            (
                r#"{"smartctl":{"exit_status":3},"power_mode":{"name":"STANDBY"}}"#,
                DeviceKind::Nvme,
                ProbeError::ProviderFailed,
            ),
        ] {
            assert_eq!(parse_json(report.as_bytes(), 3, kind), Err(expected));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn captures_synthetic_command_status_and_checks_timeout() {
        use std::{process::Command, time::Duration};
        let mut reporter = Command::new("/bin/sh");
        reporter.args(["-c", "printf '%s' fixture; exit 4"]);
        assert_eq!(
            capture(&mut reporter, Duration::from_secs(2)).unwrap(),
            (b"fixture".to_vec(), 4)
        );
        let mut hanging = Command::new("/bin/sleep");
        hanging.arg("10");
        assert_eq!(
            capture(&mut hanging, Duration::from_millis(40)),
            Err(ProbeError::TimedOut)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn restricts_device_target_and_never_probes_nvme_by_default() {
        for path in [
            "-a",
            "/dev/sda1",
            "/dev/sg0",
            "/dev/nvme0n1",
            "/dev/disk/by-id/drive",
            "/dev/../dev/sda",
            "/dev//sda",
        ] {
            assert_eq!(
                read_device(Path::new(path), false),
                Err(ProbeError::InvalidDevice)
            );
        }
        assert_eq!(device_kind(Path::new("/dev/sdaa")), Ok(DeviceKind::Sata));
        assert_eq!(
            read_device(Path::new("/dev/nvme987654"), false),
            Err(ProbeError::WakeConsentRequired)
        );
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn capture_times_out_if_a_descendant_keeps_stdout_open() {
        let mut command = std::process::Command::new("/bin/sh");
        command.args(["-c", "sleep 1 &"]);
        let result = capture(&mut command, std::time::Duration::from_millis(100));
        assert_eq!(result, Err(ProbeError::TimedOut));
    }
}
