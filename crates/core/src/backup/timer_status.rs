//! Explicit observation of the two fixed Linux user-scheduler unit names.
//! No unit loading, activation, file inspection, repository or password access.
use serde::Serialize;

pub const TIMER: &str = "pira-local-backup.timer";
pub const SERVICE: &str = "pira-local-backup.service";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QueryState {
    Received,
    Unavailable,
    InvalidResponse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitFile {
    NotObserved,
    Unavailable,
    Ambiguous,
    Enabled,
    EnabledRuntime,
    Disabled,
    Static,
    Masked,
    MaskedRuntime,
    Linked,
    LinkedRuntime,
    Alias,
    Indirect,
    Generated,
    Transient,
    Unknown,
}

impl UnitFile {
    pub fn label(self) -> &'static str {
        match self {
            Self::NotObserved => "Not reported",
            Self::Unavailable => "Unknown (query unavailable)",
            Self::Ambiguous => "Ambiguous matching records",
            Self::Enabled => "Enabled",
            Self::EnabledRuntime => "Enabled for this session",
            Self::Disabled => "Disabled",
            Self::Static => "Static",
            Self::Masked => "Masked",
            Self::MaskedRuntime => "Masked for this session",
            Self::Linked => "Linked",
            Self::LinkedRuntime => "Linked for this session",
            Self::Alias => "Alias",
            Self::Indirect => "Indirect",
            Self::Generated => "Generated",
            Self::Transient => "Transient",
            Self::Unknown => "Unrecognized state",
        }
    }
    #[cfg(any(target_os = "linux", test))]
    fn parse(text: &str) -> Self {
        match text {
            "enabled" => Self::Enabled,
            "enabled-runtime" => Self::EnabledRuntime,
            "disabled" => Self::Disabled,
            "static" => Self::Static,
            "masked" => Self::Masked,
            "masked-runtime" => Self::MaskedRuntime,
            "linked" => Self::Linked,
            "linked-runtime" => Self::LinkedRuntime,
            "alias" => Self::Alias,
            "indirect" => Self::Indirect,
            "generated" => Self::Generated,
            "transient" => Self::Transient,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoadState {
    Loaded,
    NotFound,
    Masked,
    Error,
    BadSetting,
    Stub,
    Unknown,
}
impl LoadState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Loaded => "Loaded",
            Self::NotFound => "Not found",
            Self::Masked => "Masked",
            Self::Error => "Load error",
            Self::BadSetting => "Bad setting",
            Self::Stub => "Stub",
            Self::Unknown => "Unrecognized load state",
        }
    }
    #[cfg(any(target_os = "linux", test))]
    fn parse(text: &str) -> Self {
        match text {
            "loaded" => Self::Loaded,
            "not-found" => Self::NotFound,
            "masked" => Self::Masked,
            "error" => Self::Error,
            "bad-setting" => Self::BadSetting,
            "stub" => Self::Stub,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveState {
    Active,
    Inactive,
    Failed,
    Activating,
    Deactivating,
    Reloading,
    Maintenance,
    Refreshing,
    Unknown,
}
impl ActiveState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Inactive => "Inactive",
            Self::Failed => "Failed",
            Self::Activating => "Activating",
            Self::Deactivating => "Deactivating",
            Self::Reloading => "Reloading",
            Self::Maintenance => "Maintenance",
            Self::Refreshing => "Refreshing",
            Self::Unknown => "Unrecognized active state",
        }
    }
    #[cfg(any(target_os = "linux", test))]
    fn parse(text: &str) -> Self {
        match text {
            "active" => Self::Active,
            "inactive" => Self::Inactive,
            "failed" => Self::Failed,
            "activating" => Self::Activating,
            "deactivating" => Self::Deactivating,
            "reloading" => Self::Reloading,
            "maintenance" => Self::Maintenance,
            "refreshing" => Self::Refreshing,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "observation", rename_all = "snake_case")]
pub enum Runtime {
    Unavailable,
    NotObserved,
    Ambiguous,
    Observed {
        load: LoadState,
        active: ActiveState,
        sub_state: Option<&'static str>,
    },
}

impl Runtime {
    pub fn label(self) -> String {
        match self {
            Self::Unavailable => "Unknown (query unavailable)".into(),
            Self::NotObserved => "Not observed in manager memory".into(),
            Self::Ambiguous => "Ambiguous runtime record".into(),
            Self::Observed {
                load,
                active,
                sub_state,
            } => format!(
                "{} · {} · {}",
                load.label(),
                active.label(),
                sub_state.unwrap_or("Unrecognized sub-state")
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Unit {
    pub name: &'static str,
    pub installed_file: UnitFile,
    pub runtime: Runtime,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub mode: &'static str,
    pub file_query: QueryState,
    pub runtime_query: QueryState,
    pub timer: Unit,
    pub service: Unit,
    pub configuration_match_verified: bool,
    pub backup_success_verified: bool,
    pub systemd_changed: bool,
}

impl Report {
    pub fn complete(&self) -> bool {
        self.file_query == QueryState::Received && self.runtime_query == QueryState::Received
    }
    fn unavailable() -> Self {
        Self {
            mode: "systemd-user-name-status-only",
            file_query: QueryState::Unavailable,
            runtime_query: QueryState::Unavailable,
            timer: Unit {
                name: TIMER,
                installed_file: UnitFile::Unavailable,
                runtime: Runtime::Unavailable,
            },
            service: Unit {
                name: SERVICE,
                installed_file: UnitFile::Unavailable,
                runtime: Runtime::Unavailable,
            },
            configuration_match_verified: false,
            backup_success_verified: false,
            systemd_changed: false,
        }
    }
}

#[cfg(any(target_os = "linux", test))]
mod read {
    use super::*;
    use serde::Deserialize;
    use serde_json::Value;
    use std::path::Path;

    pub(super) const MAX_REPLY: usize = 16 * 1024;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Query {
        InstalledFiles,
        LoadedUnits,
    }

    impl Query {
        #[cfg(target_os = "linux")]
        pub(super) fn method(self) -> &'static str {
            match self {
                Self::InstalledFiles => "ListUnitFilesByPatterns",
                Self::LoadedUnits => "ListUnitsByPatterns",
            }
        }
        pub(super) fn signature(self) -> &'static str {
            match self {
                Self::InstalledFiles => "a(ss)",
                Self::LoadedUnits => "a(ssssssouso)",
            }
        }
        // Input signature asas, no states filter, exactly two literal names,
        // no patterns supplied by users, no load/show/status calls.
        #[cfg(target_os = "linux")]
        pub(super) fn args(self) -> [&'static str; 10] {
            [
                "call",
                "org.freedesktop.systemd1",
                "/org/freedesktop/systemd1",
                "org.freedesktop.systemd1.Manager",
                self.method(),
                "asas",
                "0",
                "2",
                TIMER,
                SERVICE,
            ]
        }
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Envelope {
        #[serde(rename = "type")]
        kind: String,
        data: Vec<Vec<Vec<Value>>>,
    }

    fn rows(bytes: &[u8], query: Query) -> Result<Vec<Vec<Value>>, ()> {
        if bytes.len() > MAX_REPLY {
            return Err(());
        }
        let mut response: Envelope = serde_json::from_slice(bytes).map_err(|_| ())?;
        if response.kind != query.signature() || response.data.len() != 1 {
            return Err(());
        }
        let rows = response.data.pop().ok_or(())?;
        // Different installed-file paths may share a basename. Bound that
        // ambiguity as well, don't choose precedence or inspect the file.
        if rows.len() > 16 {
            return Err(());
        }
        Ok(rows)
    }

    fn slot(name: &str) -> Result<usize, ()> {
        match name {
            TIMER => Ok(0),
            SERVICE => Ok(1),
            _ => Err(()),
        }
    }

    fn file_states(bytes: &[u8]) -> Result<[UnitFile; 2], ()> {
        let mut results = [UnitFile::NotObserved; 2];
        for row in rows(bytes, Query::InstalledFiles)? {
            if row.len() != 2 {
                return Err(());
            }
            let path = row[0].as_str().ok_or(())?;
            // Only inspect the basename syntactically. Never open the path.
            let name = Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or(())?;
            let index = slot(name)?;
            let state = UnitFile::parse(row[1].as_str().ok_or(())?);
            results[index] = if results[index] == UnitFile::NotObserved {
                state
            } else {
                UnitFile::Ambiguous
            };
        }
        Ok(results)
    }

    fn sub_state(value: &str) -> Option<&'static str> {
        Some(match value {
            "waiting" => "waiting",
            "running" => "running",
            "elapsed" => "elapsed",
            "dead" => "dead",
            "failed" => "failed",
            "exited" => "exited",
            "start" => "start",
            "start-pre" => "start-pre",
            "start-post" => "start-post",
            "stop" => "stop",
            "stop-sigterm" => "stop-sigterm",
            "stop-sigkill" => "stop-sigkill",
            "stop-post" => "stop-post",
            "final-sigterm" => "final-sigterm",
            "final-sigkill" => "final-sigkill",
            "auto-restart" => "auto-restart",
            _ => return None,
        })
    }

    fn runtime_states(bytes: &[u8]) -> Result<[Runtime; 2], ()> {
        let mut results = [Runtime::NotObserved; 2];
        for row in rows(bytes, Query::LoadedUnits)? {
            if row.len() != 10
                || row[7].as_u64().is_none()
                || row
                    .iter()
                    .enumerate()
                    .any(|(i, v)| i != 7 && v.as_str().is_none())
            {
                return Err(());
            }
            let index = slot(row[0].as_str().ok_or(())?)?;
            // Never retain descriptions, job paths, or object paths. A
            // following/alias state is not evidence for our exact primary ID.
            let state = if !row[5].as_str().ok_or(())?.is_empty() {
                Runtime::Ambiguous
            } else {
                Runtime::Observed {
                    load: LoadState::parse(row[2].as_str().ok_or(())?),
                    active: ActiveState::parse(row[3].as_str().ok_or(())?),
                    sub_state: sub_state(row[4].as_str().ok_or(())?),
                }
            };
            results[index] = if results[index] == Runtime::NotObserved {
                state
            } else {
                Runtime::Ambiguous
            };
        }
        Ok(results)
    }

    pub(super) fn query_with(mut call: impl FnMut(Query) -> std::io::Result<Vec<u8>>) -> Report {
        let mut report = Report::unavailable();
        if let Ok(bytes) = call(Query::InstalledFiles) {
            match file_states(&bytes) {
                Ok([timer, service]) => {
                    report.file_query = QueryState::Received;
                    report.timer.installed_file = timer;
                    report.service.installed_file = service;
                }
                Err(()) => report.file_query = QueryState::InvalidResponse,
            }
        }
        if let Ok(bytes) = call(Query::LoadedUnits) {
            match runtime_states(&bytes) {
                Ok([timer, service]) => {
                    report.runtime_query = QueryState::Received;
                    report.timer.runtime = timer;
                    report.service.runtime = service;
                }
                Err(()) => report.runtime_query = QueryState::InvalidResponse,
            }
        }
        report
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::read::{self, MAX_REPLY, Query};
    use super::*;
    use std::{
        fs,
        io::{self, Read},
        os::unix::fs::{FileTypeExt, MetadataExt},
        path::Path,
        process::{Command, Stdio},
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    fn unavailable() -> io::Error {
        io::Error::other("Read-only local systemd user status unavailable")
    }

    fn executable() -> io::Result<()> {
        // Trust only the distribution-owned, non-writable fixed executable.
        let info = fs::symlink_metadata("/usr/bin/busctl")?;
        if !info.is_file()
            || info.uid() != 0
            || info.mode() & 0o022 != 0
            || info.mode() & 0o111 == 0
        {
            return Err(unavailable());
        }
        Ok(())
    }

    fn address() -> io::Result<String> {
        let uid = rustix::process::geteuid().as_raw();
        if uid == 0 {
            return Err(unavailable());
        }
        let root = format!("/run/user/{uid}");
        let info = fs::symlink_metadata(&root)?;
        if !info.is_dir() || info.uid() != uid || info.mode() & 0o077 != 0 {
            return Err(unavailable());
        }
        let path = Path::new(&root).join("bus");
        let info = fs::symlink_metadata(&path)?;
        if !info.file_type().is_socket() || info.uid() != uid {
            return Err(unavailable());
        }
        Ok(format!("unix:path={root}/bus"))
    }

    fn command(address: &str, query: Query) -> Command {
        let mut command = Command::new("/usr/bin/busctl");
        command
            .env_clear()
            .env("LC_ALL", "C")
            .current_dir("/")
            .arg(format!("--address={address}"))
            .args([
                "--auto-start=no",
                "--allow-interactive-authorization=no",
                "--timeout=2s",
                "--json=short",
                "--no-pager",
            ])
            .args(query.args())
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn output(mut command: Command) -> io::Result<Vec<u8>> {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut child = command.stdout(Stdio::piped()).spawn()?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(unavailable());
        };
        let (send, receive) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let result = stdout
                .take(MAX_REPLY as u64 + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes);
            let _ = send.send(result);
        });
        let result = (|| {
            let bytes = receive
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| unavailable())??;
            if bytes.len() > MAX_REPLY {
                return Err(unavailable());
            }
            loop {
                match child.try_wait()? {
                    Some(status) if status.success() => return Ok(bytes),
                    Some(_) => return Err(unavailable()),
                    None if Instant::now() >= deadline => return Err(unavailable()),
                    None => thread::sleep(Duration::from_millis(10)),
                }
            }
        })();
        if result.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    }

    pub(super) fn report() -> Report {
        match executable().and_then(|()| address()) {
            Ok(address) => read::query_with(|query| output(command(&address, query))),
            Err(_) => Report::unavailable(),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn exact_transport_scope_no_activation_no_external_inputs() {
            let command = command("unix:path=/isolated/bus", Query::LoadedUnits);
            assert_eq!(command.get_program(), "/usr/bin/busctl");
            let args = command
                .get_args()
                .map(|v| v.to_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(
                args,
                [
                    "--address=unix:path=/isolated/bus",
                    "--auto-start=no",
                    "--allow-interactive-authorization=no",
                    "--timeout=2s",
                    "--json=short",
                    "--no-pager",
                    "call",
                    "org.freedesktop.systemd1",
                    "/org/freedesktop/systemd1",
                    "org.freedesktop.systemd1.Manager",
                    "ListUnitsByPatterns",
                    "asas",
                    "0",
                    "2",
                    TIMER,
                    SERVICE
                ]
            );
        }
    }
}

/// Read-only exact-name status; no repository or schedule draft is required.
pub fn report() -> Report {
    #[cfg(target_os = "linux")]
    {
        linux::report()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Report::unavailable()
    }
}

#[cfg(test)]
mod tests {
    use super::read::{MAX_REPLY, Query, query_with};
    use super::*;
    use serde_json::json;

    fn files(rows: serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(&json!({"type":"a(ss)","data":[rows]})).unwrap()
    }
    fn runtime(rows: serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(&json!({"type":"a(ssssssouso)","data":[rows]})).unwrap()
    }

    #[test]
    fn install_and_runtime_independent_exact_fixed_queries() {
        let mut calls = vec![];
        let report = query_with(|query| {
            calls.push(query);
            Ok(match query {
                Query::InstalledFiles => files(json!([
                    ["/private/pira-local-backup.timer", "enabled"],
                    ["/other/pira-local-backup.service", "static"]
                ])),
                Query::LoadedUnits => runtime(json!([[
                    TIMER,
                    "private description discarded",
                    "loaded",
                    "active",
                    "waiting",
                    "",
                    "/unit/path",
                    0,
                    "",
                    "/"
                ]])),
            })
        });
        assert_eq!(calls, [Query::InstalledFiles, Query::LoadedUnits]);
        assert!(report.complete());
        assert_eq!(report.timer.installed_file, UnitFile::Enabled);
        assert_eq!(
            report.timer.runtime,
            Runtime::Observed {
                load: LoadState::Loaded,
                active: ActiveState::Active,
                sub_state: Some("waiting")
            }
        );
        assert_eq!(report.service.installed_file, UnitFile::Static);
        assert_eq!(report.service.runtime, Runtime::NotObserved);
        assert!(
            !report.systemd_changed
                && !report.backup_success_verified
                && !report.configuration_match_verified
        );
        let encoded = serde_json::to_string(&report).unwrap();
        assert!(!encoded.contains("/private/") && !encoded.contains("private description"));
    }

    #[test]
    fn absence_ambiguous_unrecognized_and_partial_query_are_not_inactive() {
        let report = query_with(|query| {
            Ok(match query {
                Query::InstalledFiles => files(json!([
                    ["/first/pira-local-backup.timer", "enabled"],
                    ["/second/pira-local-backup.timer", "disabled"]
                ])),
                Query::LoadedUnits => runtime(json!([])),
            })
        });
        assert_eq!(report.timer.installed_file, UnitFile::Ambiguous);
        assert_eq!(report.service.installed_file, UnitFile::NotObserved);
        assert_eq!(report.timer.runtime, Runtime::NotObserved);
        let report = query_with(|query| match query {
            Query::InstalledFiles => Err(std::io::Error::other("not available")),
            Query::LoadedUnits => Ok(runtime(json!([[
                TIMER,
                "",
                "new-load",
                "new-active",
                "private-sub",
                "",
                "/path",
                0,
                "",
                "/"
            ]]))),
        });
        assert!(!report.complete());
        assert_eq!(report.timer.installed_file, UnitFile::Unavailable);
        assert_eq!(
            report.timer.runtime,
            Runtime::Observed {
                load: LoadState::Unknown,
                active: ActiveState::Unknown,
                sub_state: None
            }
        );
        assert!(
            !serde_json::to_string(&report)
                .unwrap()
                .contains("private-sub")
        );
    }

    #[test]
    fn rejects_unrelated_malformed_and_oversize_replies_without_reporting_active() {
        let report = query_with(|query| {
            Ok(match query {
                Query::InstalledFiles => files(json!([["/other/unknown.timer", "enabled"]])),
                Query::LoadedUnits => vec![b'x'; MAX_REPLY + 1],
            })
        });
        assert!(!report.complete());
        assert_eq!(report.file_query, QueryState::InvalidResponse);
        assert_eq!(report.runtime_query, QueryState::InvalidResponse);
        assert_eq!(report.timer.installed_file, UnitFile::Unavailable);
        assert_eq!(report.timer.runtime, Runtime::Unavailable);
    }
}
