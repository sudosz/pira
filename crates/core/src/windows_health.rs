//! Explicit Windows Storage provider snapshot. This is not a SMART probe.
//!
//! Each row comes from the same MSFT_PhysicalDisk CIM instance; no joins by
//! number, friendly name, volume path or serial. The instance ID is validated
//! for duplicates and discarded before this module returns its snapshot.

use serde::Deserialize;
use std::{collections::HashSet, fmt};

const MAX_DISKS: usize = 64;
const MAX_ID_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Condition {
    Healthy,
    Warning,
    Unhealthy,
    Unknown,
}

/// Media kind reported by Windows. A bus or a device name is not evidence
/// of a particular media kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaKind {
    Hdd,
    Ssd,
    StorageClassMemory,
}

impl MediaKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hdd => "HDD",
            Self::Ssd => "SSD",
            Self::StorageClassMemory => "Storage-class memory",
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct DiskStatus {
    pub name: String,
    pub condition: Condition,
    pub media: Option<MediaKind>,
    /// Total physical capacity, not a filesystem's free space.
    pub capacity_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StatusError {
    Unavailable,
    PermissionDenied,
    TimedOut,
    InvalidResult,
    ReadFailed,
}

impl fmt::Display for StatusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "The Windows Storage provider is unavailable.",
            Self::PermissionDenied => "Windows did not give this account access to disk status.",
            Self::TimedOut => "Windows Storage did not respond in time.",
            Self::InvalidResult => "Windows returned disk entries Pira couldn’t identify safely.",
            Self::ReadFailed => "Windows Storage could not report disk status.",
        })
    }
}
impl std::error::Error for StatusError {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiskRow {
    id: String,
    name: Option<String>,
    condition: Option<u16>,
    media: Option<u16>,
    capacity_bytes: Option<u64>,
}

fn parse_snapshot(data: &[u8]) -> Result<Vec<DiskStatus>, StatusError> {
    let rows: Vec<DiskRow> =
        serde_json::from_slice(data).map_err(|_| StatusError::InvalidResult)?;
    if rows.len() > MAX_DISKS {
        return Err(StatusError::InvalidResult);
    }
    let mut seen = HashSet::with_capacity(rows.len());
    rows.into_iter()
        .map(|row| {
            if row.id.trim().is_empty()
                || row.id.len() > MAX_ID_BYTES
                || row.id.chars().any(char::is_control)
                || !seen.insert(row.id)
            {
                return Err(StatusError::InvalidResult);
            }
            let name = row.name.as_deref().map(safe_name).unwrap_or_default();
            let condition = match row.condition {
                Some(0) => Condition::Healthy,
                Some(1) => Condition::Warning,
                Some(2) => Condition::Unhealthy,
                _ => Condition::Unknown,
            };
            Ok(DiskStatus {
                name: if name.is_empty() {
                    "Unnamed disk".into()
                } else {
                    name
                },
                condition,
                // MSFT_PhysicalDisk.MediaType; unknown/future values stay unknown.
                media: match row.media {
                    Some(3) => Some(MediaKind::Hdd),
                    Some(4) => Some(MediaKind::Ssd),
                    Some(5) => Some(MediaKind::StorageClassMemory),
                    _ => None,
                },
                capacity_bytes: row.capacity_bytes.filter(|bytes| *bytes > 0),
            })
        })
        .collect()
}

fn safe_name(name: &str) -> String {
    name.trim()
        .chars()
        .filter(|&ch| {
            !ch.is_control() && !matches!(ch,
                '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
            )
        })
        .take(96)
        .collect()
}

// Built-in, local provider only. No command parameters are derived from user-form
// data. Do not ask the provider for serial numbers or query separate objects to
// infer which disk owns a condition. Return only our bounded typed projection.
#[cfg(windows)]
const QUERY: &str = r#"
$ErrorActionPreference = 'Stop'
$WarningPreference = 'SilentlyContinue'
$ProgressPreference = 'SilentlyContinue'
$PSModuleAutoloadingPreference = 'ModuleQualified'
$env:PSModulePath = [IO.Path]::Combine($PSHOME, 'Modules')
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
try {
    $rows = @(CimCmdlets\Get-CimInstance -Namespace 'Root\Microsoft\Windows\Storage' -ClassName 'MSFT_PhysicalDisk' -Property ObjectId,FriendlyName,HealthStatus,MediaType,Size -OperationTimeoutSec 4 | Microsoft.PowerShell.Utility\Select-Object -First 65 | ForEach-Object {
        if ($_.CimSystemProperties.ClassName -ine 'MSFT_PhysicalDisk') { exit 14 }
        @{
            id = [string] $_.ObjectId
            name = if ($null -ne $_.FriendlyName) { ([string] $_.FriendlyName).Substring(0, [Math]::Min(128, ([string] $_.FriendlyName).Length)) } else { $null }
            condition = if ($null -ne $_.HealthStatus) { [uint16] $_.HealthStatus } else { $null }
            media = if ($null -ne $_.MediaType) { [uint16] $_.MediaType } else { $null }
            capacity_bytes = if ($null -ne $_.Size) { [uint64] $_.Size } else { $null }
        }
    })
    if ($rows.Count -gt 64) { exit 14 }
    Microsoft.PowerShell.Utility\ConvertTo-Json -Compress -InputObject $rows
} catch {
    $ex = $_.Exception
    while ($null -ne $ex) {
        if ($ex -is [UnauthorizedAccessException] -or ($ex -is [Microsoft.Management.Infrastructure.CimException] -and $ex.StatusCode -eq 'AccessDenied')) {
            exit 13
        }
        $ex = $ex.InnerException
    }
    exit 15
}
"#;

/// Read the Windows provider on demand, with the app's existing user token.
/// It does not elevate, request permission, or run a self-test.
#[cfg(windows)]
pub fn read_snapshot() -> Result<Vec<DiskStatus>, StatusError> {
    use std::{
        os::windows::process::CommandExt,
        path::{Component, PathBuf, Prefix},
        process::Command,
        time::Duration,
    };

    // Read the machine-wide system root, not the environment or PATH.
    let root = windows_registry::LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|key| key.get_string("SystemRoot"))
        .map(PathBuf::from)
        .map_err(|_| StatusError::Unavailable)?;
    if !root.is_absolute()
        || !matches!(
            root.components().next(),
            Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_))
        )
        || root.components().any(|part| part == Component::ParentDir)
    {
        return Err(StatusError::Unavailable);
    }
    let system = root.join("System32");
    let executable = system.join(r"WindowsPowerShell\v1.0\powershell.exe");
    let mut command = Command::new(executable);
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            QUERY,
        ])
        .current_dir(&system)
        .env("PATH", &system)
        .env("SystemRoot", &root)
        .env("WINDIR", &root)
        .env_remove("__COMPAT_LAYER")
        .creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let (output, code) = crate::smart::capture(&mut command, Duration::from_secs(8)).map_err(
        |error| match error {
            crate::smart::ProbeError::PermissionDenied => StatusError::PermissionDenied,
            crate::smart::ProbeError::ProviderUnavailable => StatusError::Unavailable,
            crate::smart::ProbeError::TimedOut => StatusError::TimedOut,
            _ => StatusError::ReadFailed,
        },
    )?;
    match code {
        0 => parse_snapshot(&output),
        13 => Err(StatusError::PermissionDenied),
        14 => Err(StatusError::InvalidResult),
        _ => Err(StatusError::ReadFailed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_friendly_names_keep_their_own_provider_status() {
        let result = parse_snapshot(
            br#"[
            {"id":"not-exposed-a", "name":"Disk", "condition":2},
            {"id":"not-exposed-b", "name":"Disk", "condition":0},
            {"id":"not-exposed-c", "name":"Disk", "condition":1},
            {"id":"not-exposed-d", "name":null, "condition":5},
            {"id":"not-exposed-e", "name":"Other", "condition":89},
            {"id":"not-exposed-f", "name":"Other", "condition":null}
        ]"#,
        )
        .unwrap();
        assert_eq!(
            result.iter().map(|disk| disk.condition).collect::<Vec<_>>(),
            [
                Condition::Unhealthy,
                Condition::Healthy,
                Condition::Warning,
                Condition::Unknown,
                Condition::Unknown,
                Condition::Unknown
            ]
        );
        assert_eq!(result[0].name, result[1].name);
        assert_eq!(result[3].name, "Unnamed disk");
        assert!(!format!("{result:?}").contains("not-exposed"));
    }

    #[test]
    fn reads_media_and_physical_capacity_without_guessing_or_crossing_rows() {
        let result = parse_snapshot(
            br#"[
            {"id":"a","name":"Disk","condition":0,"media":3,"capacity_bytes":8000000000000},
            {"id":"b","name":"Disk","condition":2,"media":4,"capacity_bytes":1000000000000},
            {"id":"c","name":"Disk","condition":null,"media":5,"capacity_bytes":null},
            {"id":"d","name":"Looks like an SSD","media":0,"capacity_bytes":0},
            {"id":"e","name":"Unknown media","media":65535},
            {"id":"f","name":"Exact byte count","media":null,"capacity_bytes":9007199254740993}
        ]"#,
        )
        .unwrap();
        assert_eq!(result[0].media.map(MediaKind::label), Some("HDD"));
        assert_eq!(result[0].media, Some(MediaKind::Hdd));
        assert_eq!(result[0].capacity_bytes, Some(8_000_000_000_000));
        assert_eq!(result[1].media, Some(MediaKind::Ssd));
        assert_eq!(result[1].capacity_bytes, Some(1_000_000_000_000));
        assert_eq!(result[1].condition, Condition::Unhealthy);
        assert_eq!(result[2].media, Some(MediaKind::StorageClassMemory));
        assert_eq!(result[2].capacity_bytes, None);
        assert_eq!(result[3].media, None);
        assert_eq!(result[3].capacity_bytes, None);
        assert_eq!(result[4].media, None);
        assert_eq!(result[4].capacity_bytes, None);
        assert_eq!(result[5].media, None);
        assert_eq!(result[5].capacity_bytes, Some(9_007_199_254_740_993));
    }

    #[test]
    fn malformed_or_ambiguous_identity_is_never_reported_as_healthy() {
        for raw in [
            br#"[{"id":"","condition":0}]"#.as_slice(),
            br#"[{"id":"x","condition":0},{"id":"x","condition":1}]"#,
            br#"[{"id":"x","condition":"0"}]"#,
            br#"[{"id":"x","media":"SSD"}]"#,
            br#"[{"id":"x","capacity_bytes":-1}]"#,
            br#"[{"id":"x","capacity_bytes":18446744073709551616}]"#,
            br#"[{"id":"x","condition":0,"serial":"private"}]"#,
            br#"{"id":"x","condition":0}"#,
        ] {
            assert_eq!(parse_snapshot(raw), Err(StatusError::InvalidResult));
        }
        assert!(parse_snapshot(b"[]").unwrap().is_empty());
        let oversized = serde_json::to_vec(
            &(0..=MAX_DISKS)
                .map(|n| serde_json::json!({"id": n.to_string()}))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(parse_snapshot(&oversized), Err(StatusError::InvalidResult));
    }

    #[test]
    fn model_labels_ignore_controls_and_are_bounded() {
        assert_eq!(safe_name("  Samsung\u{202e}\n SSD  "), "Samsung SSD");
        assert_eq!(safe_name(&"ا".repeat(250)).chars().count(), 96);
    }
}
