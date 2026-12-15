//! Read-only, on-demand SMART facts for one explicitly selected device.
//! See https://github.com/smartmontools/smartmontools/blob/main/src/smartctl.8.in
use serde::Serialize;
use serde_json::Value;
use std::{fmt, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Sata,
    Nvme,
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
    let message_has = |needle: &str| {
        value
            .pointer("/smartctl/messages")
            .and_then(Value::as_array)
            .is_some_and(|list| {
                list.iter()
                    .filter_map(|m| m.get("string").and_then(Value::as_str))
                    .any(|s| s.to_ascii_lowercase().contains(needle))
            })
    };
    if value
        .pointer("/smartctl/exit_status")
        .and_then(Value::as_u64)
        != Some(u64::from(exit))
    {
        return Err(ProbeError::ProviderFailed);
    }
    if message_has("permission denied") || message_has("operation not permitted") {
        return Err(ProbeError::PermissionDenied);
    }
    if kind == DeviceKind::Sata {
        if exit == 3 && (message_has("standby") || message_has("sleep")) {
            return Err(ProbeError::Sleeping);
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
fn classify(path: &Path) -> Result<DeviceKind, ProbeError> {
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

#[cfg(target_os = "linux")]
pub fn read_device(path: &Path, allow_wake: bool) -> Result<Facts, ProbeError> {
    use std::{fs, io, os::unix::fs::FileTypeExt, process::Command, time::Duration};
    let kind = classify(path)?;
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
        let bus = fs::canonicalize(Path::new("/sys/class/block").join(name))
            .map_err(|_| ProbeError::UnsupportedDevice)?;
        if !bus.components().any(|part| {
            part.as_os_str()
                .to_str()
                .and_then(|name| name.strip_prefix("ata"))
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        }) {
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
    let mut command = Command::new(program);
    command.args(["-j", "-H", "-A", "-d"]);
    match kind {
        DeviceKind::Sata => {
            // An explicit SAT type prevents smartctl's autodetection commands.
            // Fail closed when the SAT bridge cannot report power mode.
            command.args(["sat", "-n", "standby,3,5"]);
        }
        DeviceKind::Nvme => {
            command.arg("nvme");
        }
    }
    command.arg(path).env("LC_ALL", "C");
    let (output, exit) = capture(&mut command, Duration::from_secs(8))?;
    parse_json(&output, exit, kind)
}

#[cfg(target_os = "linux")]
fn capture(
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
                r#"{"smartctl":{"exit_status":3,"messages":[{"string":"Device is in STANDBY mode"}]}}"#,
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
        assert_eq!(classify(Path::new("/dev/sdaa")), Ok(DeviceKind::Sata));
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
