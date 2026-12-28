//! Explicit Windows Storage provider snapshot. This is not a SMART probe.
//!
//! Each row comes from the same MSFT_PhysicalDisk CIM instance; no joins by
//! number, friendly name, volume path or serial. A private, in-memory
//! reference binds an optional reliability read to the selected instance.

use serde::Deserialize;
use std::{collections::HashSet, fmt};

const MAX_DISKS: usize = 64;
const MAX_OPERATIONAL_STATES: usize = 16;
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

/// Operational states are a separate Windows provider report, not a SMART
/// verdict. Keep unknown and vendor-specific values as undisclosed details.
/// https://learn.microsoft.com/windows-hardware/drivers/storage/msft-storagefaultdomain#properties
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationalState(u16);

impl OperationalState {
    pub fn label(self) -> &'static str {
        match self.0 {
            2 => "Responding normally",
            3 => "Degraded operation",
            4 => "Needs attention",
            5 => "Predictive failure",
            6 => "Operation error",
            7 => "Non-recoverable error",
            8 => "Starting",
            9 => "Stopping",
            10 => "Stopped",
            11 => "Being serviced",
            12 => "No contact",
            13 => "Lost communication",
            14 => "Operation aborted",
            15 => "Inactive",
            16 => "Dependent device or connection error",
            17 => "Operation completed",
            19 => "Relocating",
            0xD004 => "Media failure",
            0xD005 => "Split",
            0xD006 => "Stale metadata",
            0xD007 => "I/O error",
            0xD008 => "Unrecognized metadata",
            _ => "Unspecified status",
        }
    }
}

/// A reviewed, local provider object; deliberately not printable or serializable.
#[derive(Clone, Eq, PartialEq)]
pub struct DiskReference {
    id: String,
    capacity_bytes: Option<u64>,
}

impl fmt::Debug for DiskReference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DiskReference(..)")
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct DiskStatus {
    reference: DiskReference,
    pub name: String,
    pub condition: Condition,
    pub operational_states: Vec<OperationalState>,
    pub media: Option<MediaKind>,
    /// Total physical capacity, not a filesystem's free space.
    pub capacity_bytes: Option<u64>,
}

impl DiskStatus {
    #[cfg(any(windows, test))]
    pub fn reference(&self) -> DiskReference {
        self.reference.clone()
    }
}

/// Optional counters reported by Windows Storage. Not a SMART health score.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Reliability {
    pub temperature_celsius: Option<u8>,
    pub power_on_hours: Option<u16>,
    pub wear_percent: Option<u8>,
    /// Provider-reported count of read errors not corrected by the device.
    pub read_errors_uncorrected: Option<u64>,
    /// Provider-reported count of write errors not corrected by the device.
    pub write_errors_uncorrected: Option<u64>,
}

fn parse_reliability(data: &[u8]) -> Result<Reliability, StatusError> {
    let mut report: Reliability =
        serde_json::from_slice(data).map_err(|_| StatusError::InvalidResult)?;
    // Display only an ordinary percentage; a missing value is not zero wear.
    report.wear_percent = report.wear_percent.filter(|&value| value <= 100);
    Ok(report)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StatusError {
    Unavailable,
    PermissionDenied,
    TimedOut,
    InvalidResult,
    UnconfirmedDisk,
    NoCounters,
    ReadFailed,
}

impl fmt::Display for StatusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "The Windows Storage provider is unavailable.",
            Self::PermissionDenied => "Windows did not give this account access to disk status.",
            Self::TimedOut => "Windows Storage did not respond in time.",
            Self::InvalidResult => "Windows returned an invalid disk report.",
            Self::NoCounters => "Windows did not supply reliability counters for this disk.",
            Self::UnconfirmedDisk => {
                "The selected disk could not be confirmed. Refresh the disk list."
            }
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
    operational_states: Option<Vec<u16>>,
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
                || !seen.insert(row.id.clone())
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
            let reported = row.operational_states.unwrap_or_default();
            if reported.len() > MAX_OPERATIONAL_STATES {
                return Err(StatusError::InvalidResult);
            }
            let mut operational_states = Vec::with_capacity(reported.len());
            for code in reported {
                let state = OperationalState(code);
                // Do not repeat identical labels for duplicated, unknown or
                // vendor-specific status codes. Keep the provider's ordering.
                if !operational_states
                    .iter()
                    .any(|previous: &OperationalState| previous.label() == state.label())
                {
                    operational_states.push(state);
                }
            }
            let capacity_bytes = row.capacity_bytes.filter(|bytes| *bytes > 0);
            Ok(DiskStatus {
                reference: DiskReference {
                    id: row.id,
                    capacity_bytes,
                },
                name: if name.is_empty() {
                    "Unnamed disk".into()
                } else {
                    name
                },
                condition,
                operational_states,
                // MSFT_PhysicalDisk.MediaType; unknown/future values stay unknown.
                media: match row.media {
                    Some(3) => Some(MediaKind::Hdd),
                    Some(4) => Some(MediaKind::Ssd),
                    Some(5) => Some(MediaKind::StorageClassMemory),
                    _ => None,
                },
                capacity_bytes,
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
const QUERY: &str = r#"
$ErrorActionPreference = 'Stop'
$WarningPreference = 'SilentlyContinue'
$ProgressPreference = 'SilentlyContinue'
$PSModuleAutoloadingPreference = 'ModuleQualified'
$env:PSModulePath = [IO.Path]::Combine($PSHOME, 'Modules')
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
try {
    $rows = @(CimCmdlets\Get-CimInstance -Namespace 'Root\Microsoft\Windows\Storage' -ClassName 'MSFT_PhysicalDisk' -Property ObjectId,FriendlyName,HealthStatus,OperationalStatus,MediaType,Size -OperationTimeoutSec 4 | Microsoft.PowerShell.Utility\Select-Object -First 65 | ForEach-Object {
        if ($_.CimSystemProperties.ClassName -ine 'MSFT_PhysicalDisk') { exit 14 }
        $operation = $null
        if ($null -ne $_.OperationalStatus) {
            if ($_.OperationalStatus.Count -gt 16) { exit 14 }
            $operation = [uint16[]] $_.OperationalStatus
        }
        @{
            id = [string] $_.ObjectId
            name = if ($null -ne $_.FriendlyName) { ([string] $_.FriendlyName).Substring(0, [Math]::Min(128, ([string] $_.FriendlyName).Length)) } else { $null }
            condition = if ($null -ne $_.HealthStatus) { [uint16] $_.HealthStatus } else { $null }
            operational_states = $operation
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

// Read only the reliability association of one exact, re-reviewed CIM object.
// https://learn.microsoft.com/windows-hardware/drivers/storage/msft-physicaldisktostoragereliabilitycounter
// https://learn.microsoft.com/windows-hardware/drivers/storage/msft-storagereliabilitycounter
const RELIABILITY_QUERY: &str = r#"
$ErrorActionPreference = 'Stop'
$WarningPreference = 'SilentlyContinue'
$ProgressPreference = 'SilentlyContinue'
$PSModuleAutoloadingPreference = 'ModuleQualified'
$env:PSModulePath = [IO.Path]::Combine($PSHOME, 'Modules')
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
try {
    $disks = @(CimCmdlets\Get-CimInstance -Namespace 'Root\Microsoft\Windows\Storage' -ClassName 'MSFT_PhysicalDisk' -Property ObjectId,Size -OperationTimeoutSec 3 | Microsoft.PowerShell.Utility\Select-Object -First 65)
    if ($disks.Count -gt 64) { exit 14 }
    $matchesForId = @($disks | Where-Object { [string]$_.ObjectId -ceq $env:PIRA_STORAGE_OBJECT })
    if ($matchesForId.Count -ne 1 -or $matchesForId[0].CimSystemProperties.ClassName -ine 'MSFT_PhysicalDisk') { exit 16 }
    $disk = $matchesForId[0]
    if (-not [string]::IsNullOrEmpty($env:PIRA_STORAGE_SIZE) -and ($null -eq $disk.Size -or [uint64]$disk.Size -ne [uint64]$env:PIRA_STORAGE_SIZE)) { exit 16 }
    $counters = @(CimCmdlets\Get-CimAssociatedInstance -InputObject $disk -Association 'MSFT_PhysicalDiskToStorageReliabilityCounter' -ResultClassName 'MSFT_StorageReliabilityCounter' -OperationTimeoutSec 3 | Microsoft.PowerShell.Utility\Select-Object -First 2)
    if ($counters.Count -eq 0) { exit 17 }
    if ($counters.Count -ne 1 -or $counters[0].CimSystemProperties.ClassName -ine 'MSFT_StorageReliabilityCounter') { exit 14 }
    $counter = $counters[0]
    Microsoft.PowerShell.Utility\ConvertTo-Json -Compress -InputObject @{
        temperature_celsius = $counter.Temperature
        power_on_hours = $counter.PowerOnHours
        wear_percent = $counter.Wear
        read_errors_uncorrected = $counter.ReadErrorsUncorrected
        write_errors_uncorrected = $counter.WriteErrorsUncorrected
    }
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
    read_snapshot_with(run_query)
}

/// Query one reviewed disk without raw-device access, elevation or retries.
/// This is on demand only and may wake a sleeping device.
#[cfg(windows)]
pub fn read_reliability(disk: &DiskReference) -> Result<Reliability, StatusError> {
    read_reliability_with(run_query, disk)
}

fn read_snapshot_with(
    query: impl FnOnce(&str, Option<&DiskReference>) -> Result<Vec<u8>, StatusError>,
) -> Result<Vec<DiskStatus>, StatusError> {
    parse_snapshot(&query(QUERY, None)?)
}

fn read_reliability_with(
    query: impl FnOnce(&str, Option<&DiskReference>) -> Result<Vec<u8>, StatusError>,
    disk: &DiskReference,
) -> Result<Reliability, StatusError> {
    parse_reliability(&query(RELIABILITY_QUERY, Some(disk))?)
}

#[cfg(windows)]
const PROVIDER_CAPTURE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

#[cfg(windows)]
fn run_query(query: &str, disk: Option<&DiskReference>) -> Result<Vec<u8>, StatusError> {
    run_query_with_timeout(query, disk, PROVIDER_CAPTURE_TIMEOUT)
}

#[cfg(windows)]
fn run_query_with_timeout(
    query: &str,
    disk: Option<&DiskReference>,
    timeout: std::time::Duration,
) -> Result<Vec<u8>, StatusError> {
    use std::{
        os::windows::process::CommandExt,
        path::{Component, PathBuf, Prefix},
        process::Command,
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
            query,
        ])
        .current_dir(&system)
        .env("PATH", &system)
        .env("SystemRoot", &root)
        .env("WINDIR", &root)
        .env_remove("__COMPAT_LAYER")
        .env_remove("PIRA_STORAGE_OBJECT")
        .env_remove("PIRA_STORAGE_SIZE")
        .creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    if let Some(disk) = disk {
        command.env("PIRA_STORAGE_OBJECT", &disk.id).env(
            "PIRA_STORAGE_SIZE",
            disk.capacity_bytes
                .map_or_else(String::new, |bytes| bytes.to_string()),
        );
    }

    let (output, code) =
        crate::smart::capture(&mut command, timeout).map_err(|error| match error {
            crate::smart::ProbeError::PermissionDenied => StatusError::PermissionDenied,
            crate::smart::ProbeError::ProviderUnavailable => StatusError::Unavailable,
            crate::smart::ProbeError::TimedOut => StatusError::TimedOut,
            _ => StatusError::ReadFailed,
        })?;
    match code {
        0 => Ok(output),
        13 => Err(StatusError::PermissionDenied),
        14 => Err(StatusError::InvalidResult),
        16 => Err(StatusError::UnconfirmedDisk),
        17 => Err(StatusError::NoCounters),
        _ => Err(StatusError::ReadFailed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_reads_only_the_selected_provider_reference_for_equal_names() {
        let disks = read_snapshot_with(|script, selection| {
            assert_eq!(script, QUERY);
            assert!(selection.is_none());
            Ok(br#"[
                {"id":"fixture-a","name":"Twin","condition":0,"capacity_bytes":4096},
                {"id":"fixture-b","name":"Twin","condition":1,"capacity_bytes":8192}
            ]"#
            .to_vec())
        })
        .unwrap();
        assert_eq!(disks[0].name, disks[1].name);
        let selected = disks[1].reference();
        let counters = read_reliability_with(
            |script, selection| {
                assert_eq!(script, RELIABILITY_QUERY);
                let selection = selection.expect("reading requires the selected disk");
                assert_eq!(selection.id, "fixture-b");
                assert_eq!(selection.capacity_bytes, Some(8192));
                Ok(br#"{"temperature_celsius":38,"wear_percent":0}"#.to_vec())
            },
            &selected,
        )
        .unwrap();
        assert_eq!(counters.temperature_celsius, Some(38));
        assert_eq!(counters.wear_percent, Some(0));
        assert_eq!(counters.power_on_hours, None);
        for error in [
            StatusError::PermissionDenied,
            StatusError::NoCounters,
            StatusError::UnconfirmedDisk,
        ] {
            assert_eq!(
                read_reliability_with(|_, _| Err(error), &selected),
                Err(error)
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_powershell_launcher_passes_only_the_reviewed_fixture_reference() {
        // Exercise the real Windows launcher and bounded capture, not CIM.
        // A fixed script projects synthetic JSON without opening any device.
        // Native CI runs can take longer to start Windows PowerShell. This test
        // checks launcher identity and environment, not the production deadline.
        use std::time::Duration;
        assert_eq!(PROVIDER_CAPTURE_TIMEOUT, Duration::from_secs(8));
        const FIXTURE_TIMEOUT: Duration = Duration::from_secs(30);
        const FIXTURE_QUERY: &str = r#"
if ($env:PIRA_STORAGE_OBJECT -cne 'launcher-fixture' -or $env:PIRA_STORAGE_SIZE -cne '8192') { exit 16 }
[Console]::Write('{"temperature_celsius":38,"wear_percent":0}')
"#;
        let reviewed = DiskReference {
            id: "launcher-fixture".into(),
            capacity_bytes: Some(8192),
        };
        let result = read_reliability_with(
            |_, disk| run_query_with_timeout(FIXTURE_QUERY, disk, FIXTURE_TIMEOUT),
            &reviewed,
        )
        .expect("native Windows launcher returned the fixed fixture");
        assert_eq!(result.temperature_celsius, Some(38));
        assert_eq!(result.wear_percent, Some(0));

        const EXPECT_NO_SELECTION: &str = r#"
if ($env:PIRA_STORAGE_OBJECT -or $env:PIRA_STORAGE_SIZE) { exit 16 }
[Console]::Write('[]')
"#;
        let inventory = read_snapshot_with(|_, disk| {
            run_query_with_timeout(EXPECT_NO_SELECTION, disk, FIXTURE_TIMEOUT)
        })
        .expect("native Windows launcher returned the fixed inventory");
        assert!(inventory.is_empty());

        // A deliberately non-responsive fixed script must not produce a report.
        // No CIM access, external command, or descendant process is involved.
        assert_eq!(
            run_query_with_timeout(
                "[Threading.Thread]::Sleep(60000)",
                None,
                Duration::from_millis(250)
            ),
            Err(StatusError::TimedOut)
        );
    }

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
    fn operational_statuses_stay_separate_from_health_and_disk_identity() {
        let disks = parse_snapshot(
            br#"[
            {"id":"a","name":"Twin","condition":0,"operational_states":[2,17,53255,2]},
            {"id":"b","name":"Twin","condition":5,"operational_states":[15,13,65535,0]},
            {"id":"c","operational_states":null},
            {"id":"d","operational_states":[]}
        ]"#,
        )
        .unwrap();
        let labels = |idx: usize| {
            disks[idx]
                .operational_states
                .iter()
                .map(|s| s.label())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(0),
            ["Responding normally", "Operation completed", "I/O error"]
        );
        assert_eq!(
            labels(1),
            ["Inactive", "Lost communication", "Unspecified status"]
        );
        assert!(labels(2).is_empty());
        assert!(labels(3).is_empty());
        assert_eq!(disks[0].condition, Condition::Healthy);
        assert_eq!(disks[1].condition, Condition::Unknown);
    }

    #[test]
    fn malformed_or_unbounded_operational_status_is_rejected() {
        for value in [
            serde_json::json!(2),
            serde_json::json!(["2"]),
            serde_json::json!([-1]),
            serde_json::json!([65536]),
            serde_json::json!(vec![2; MAX_OPERATIONAL_STATES + 1]),
        ] {
            let payload =
                serde_json::to_vec(&serde_json::json!([{"id":"a","operational_states":value}]))
                    .unwrap();
            assert_eq!(parse_snapshot(&payload), Err(StatusError::InvalidResult));
        }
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
    fn reliability_retains_reported_zero_and_omits_unknown_percentages() {
        assert_eq!(
            parse_reliability(br#"{"temperature_celsius":39,"power_on_hours":0,"wear_percent":0}"#),
            Ok(Reliability {
                temperature_celsius: Some(39),
                power_on_hours: Some(0),
                wear_percent: Some(0),
                read_errors_uncorrected: None,
                write_errors_uncorrected: None,
            })
        );
        assert_eq!(
            parse_reliability(br#"{"temperature_celsius":null,"wear_percent":255}"#),
            Ok(Reliability {
                temperature_celsius: None,
                power_on_hours: None,
                wear_percent: None,
                read_errors_uncorrected: None,
                write_errors_uncorrected: None,
            })
        );
        for malformed in [
            br#"{"temperature_celsius":-1}"#.as_slice(),
            br#"{"power_on_hours":65536}"#,
            br#"{"wear_percent":"0"}"#,
            br#"{"temperature_celsius":1,"temperature_celsius":2}"#,
            br#"{"serial":"not a counter"}"#,
        ] {
            assert_eq!(
                parse_reliability(malformed),
                Err(StatusError::InvalidResult)
            );
        }
    }

    #[test]
    fn uncorrected_errors_preserve_exact_counts_and_distinguish_unavailable() {
        let counters = parse_reliability(
            br#"{"read_errors_uncorrected":9007199254740993,"write_errors_uncorrected":0}"#,
        )
        .unwrap();
        assert_eq!(
            counters.read_errors_uncorrected,
            Some(9_007_199_254_740_993)
        );
        assert_eq!(counters.write_errors_uncorrected, Some(0));
        assert_eq!(counters.wear_percent, None);

        let counters = parse_reliability(
            br#"{"read_errors_uncorrected":null,"write_errors_uncorrected":18446744073709551615}"#,
        )
        .unwrap();
        assert_eq!(counters.read_errors_uncorrected, None);
        assert_eq!(counters.write_errors_uncorrected, Some(u64::MAX));
        for malformed in [
            br#"{"read_errors_uncorrected":-1}"#.as_slice(),
            br#"{"write_errors_uncorrected":18446744073709551616}"#,
            br#"{"read_errors_uncorrected":"0"}"#,
            br#"{"write_errors_uncorrected":1.5}"#,
        ] {
            assert_eq!(
                parse_reliability(malformed),
                Err(StatusError::InvalidResult)
            );
        }
    }

    #[test]
    fn twin_rows_have_distinct_hidden_references() {
        let rows = parse_snapshot(br#"[{"id":"hidden-a","name":"Twin","capacity_bytes":99},{"id":"hidden-b","name":"Twin","capacity_bytes":99}]"#).unwrap();
        assert_ne!(rows[0].reference, rows[1].reference);
        assert!(!format!("{rows:?}").contains("hidden-"));
    }

    #[test]
    fn model_labels_ignore_controls_and_are_bounded() {
        assert_eq!(safe_name("  Samsung\u{202e}\n SSD  "), "Samsung SSD");
        assert_eq!(safe_name(&"ا".repeat(250)).chars().count(), 96);
    }
}
