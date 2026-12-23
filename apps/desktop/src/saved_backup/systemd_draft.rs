//! Explicitly reviewed Linux user-unit draft (no scheduler operations).
use pira_core::backup;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inputs {
    pub executable: PathBuf,
    pub source: PathBuf,
    pub repository: PathBuf,
    pub password: PathBuf,
    pub at: String,
    pub offset: String,
    pub weekdays: Option<String>,
}

#[derive(Clone, Copy)]
pub enum CopyDraft {
    Service,
    Timer,
    Json,
}

pub struct UnitDraft {
    pub inputs: Inputs,
    pub service: String,
    pub timer: String,
    json: String,
}

impl UnitDraft {
    pub fn prepare(inputs: Inputs) -> Result<Self, &'static str> {
        // Validate *all* user inputs before reading the encrypted repository
        // config. The unguarded preflight is never exposed or copied.
        let render = |pin: Option<&str>| {
            backup::systemd_schedule_with_options(
                &inputs.executable,
                &inputs.source,
                &inputs.repository,
                &inputs.password,
                backup::SystemdScheduleOptions {
                    at: &inputs.at,
                    offset: &inputs.offset,
                    weekdays: inputs.weekdays.as_deref(),
                    expect_repository_fingerprint: pin,
                },
            )
        };
        render(None).map_err(|_| "Use normalized absolute paths for the stable installed Pira CLI, source, repository and password file. They must not overlap or contain unsupported unit characters. Review the time and selected weekdays.")?;
        let fingerprint = backup::repository_fingerprint(&inputs.repository)
            .map_err(|_| "Could not fingerprint this repository. Choose an existing trusted local restic repository with a regular readable config file and review again.")?;
        if fingerprint["mode"] != "local-repository-fingerprint"
            || fingerprint["snapshot_written"] != false
        {
            return Err(
                "No valid repository fingerprint was returned. No unit draft was produced.",
            );
        }
        let pin = fingerprint["fingerprint"]
            .as_str()
            .ok_or("No valid repository fingerprint was returned. No unit draft was produced.")?;
        let report =
            render(Some(pin)).map_err(|_| "Could not prepare a guarded user-unit draft.")?;
        Self::decode(inputs, report)
    }

    fn decode(inputs: Inputs, report: Value) -> Result<Self, &'static str> {
        let invalid = "The systemd unit draft did not match Pira's guarded-draft contract.";
        if report["mode"] != "systemd-user-unit-draft"
            || report["configured"] != false
            || report["source_identity_verified"] != false
            || report["repository_identity_verified"] != false
            || report["repository_guarded_at_runtime"] != true
            || report["removable_media_supported"] != false
            || report["fixed_utc_offset"].as_str() != Some(inputs.offset.as_str())
            || report["observes_daylight_saving_time"] != false
            || report["start_window_seconds"] != 120
        {
            return Err(invalid);
        }
        let files = report["files"]
            .as_array()
            .filter(|rows| rows.len() == 2)
            .ok_or(invalid)?;
        let unit = |index: usize, expected: &str| -> Result<String, &'static str> {
            let row = &files[index];
            if row["name"] != expected {
                return Err(invalid);
            }
            let contents = row["contents"]
                .as_str()
                .filter(|text| !text.is_empty() && text.len() <= 32 * 1024)
                .ok_or(invalid)?;
            Ok(contents.to_owned())
        };
        let service = unit(0, "pira-local-backup.service")?;
        let timer = unit(1, "pira-local-backup.timer")?;
        if !service.contains(" --expect-repository-fingerprint \"v1:")
            || !timer.contains("Persistent=no\nWakeSystem=no\n")
        {
            return Err(invalid);
        }
        let json = serde_json::to_string_pretty(&report).map_err(|_| invalid)?;
        Ok(Self {
            inputs,
            service,
            timer,
            json,
        })
    }

    pub fn copy(&self, kind: CopyDraft) -> &str {
        match kind {
            CopyDraft::Service => &self.service,
            CopyDraft::Timer => &self.timer,
            CopyDraft::Json => &self.json,
        }
    }
}

/// Source and CLI input fields must be explicit absolute paths. Full lexical
/// validation and non-overlap checks are owned by the core renderer.
pub fn input_path(raw: &str) -> Option<PathBuf> {
    let path = Path::new(raw);
    (path.is_absolute() && !raw.chars().any(char::is_control)).then(|| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    fn inputs(area: &Path) -> Inputs {
        Inputs {
            executable: area.join("bin/pira"),
            source: area.join("source space"),
            repository: area.join("repo"),
            password: area.join("secret/pass"),
            at: "02:00".into(),
            offset: "+03:30".into(),
            weekdays: Some("mon".into()),
        }
    }

    #[test]
    fn exact_guarded_units_export_without_touching_source_or_password_or_scheduler() {
        let area = tempfile::tempdir().unwrap();
        let inputs = inputs(area.path());
        fs::create_dir(&inputs.repository).unwrap();
        let config = inputs.repository.join("config");
        fs::write(&config, b"synthetic config, not a real restic repository").unwrap();
        let draft = UnitDraft::prepare(inputs.clone()).unwrap();
        let report: Value = serde_json::from_str(draft.copy(CopyDraft::Json)).unwrap();
        let pin = backup::repository_fingerprint(&inputs.repository).unwrap()["fingerprint"]
            .as_str()
            .unwrap()
            .to_owned();
        let exact = backup::systemd_schedule_with_options(
            &inputs.executable,
            &inputs.source,
            &inputs.repository,
            &inputs.password,
            backup::SystemdScheduleOptions {
                at: &inputs.at,
                offset: &inputs.offset,
                weekdays: inputs.weekdays.as_deref(),
                expect_repository_fingerprint: Some(&pin),
            },
        )
        .unwrap();
        assert_eq!(draft.inputs, inputs);
        assert_eq!(report, exact);
        assert_eq!(
            draft.copy(CopyDraft::Service),
            exact["files"][0]["contents"].as_str().unwrap()
        );
        assert_eq!(
            draft.copy(CopyDraft::Timer),
            exact["files"][1]["contents"].as_str().unwrap()
        );
        assert!(draft.service.contains(&pin));
        assert!(draft.timer.contains("OnCalendar=Sun *-*-* 22:30:00 UTC"));
        assert_eq!(fs::read_dir(area.path()).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&inputs.repository).unwrap().count(), 1);
        assert_eq!(
            fs::read(config).unwrap(),
            b"synthetic config, not a real restic repository"
        );
        assert!(!inputs.source.exists());
        assert!(!inputs.password.exists());
        assert!(!inputs.executable.exists());
    }

    #[test]
    fn unsupported_paths_overlap_linked_config_and_stale_units_fail_closed() {
        let area = tempfile::tempdir().unwrap();
        let mut inputs = inputs(area.path());
        fs::create_dir(&inputs.repository).unwrap();
        fs::write(area.path().join("config"), b"outside sentinel").unwrap();
        symlink("../config", inputs.repository.join("config")).unwrap();
        assert!(UnitDraft::prepare(inputs.clone()).is_err());
        inputs.source = inputs.repository.join("inside");
        assert!(UnitDraft::prepare(inputs.clone()).is_err());
        inputs.source = area.path().join("a%specifier");
        assert!(UnitDraft::prepare(inputs.clone()).is_err());
        let inputs = self::inputs(area.path());
        let unguarded = backup::systemd_schedule(
            &inputs.executable,
            &inputs.source,
            &inputs.repository,
            &inputs.password,
            &inputs.at,
            &inputs.offset,
            inputs.weekdays.as_deref(),
        )
        .unwrap();
        assert!(UnitDraft::decode(inputs, unguarded).is_err());
        assert_eq!(
            fs::read(area.path().join("config")).unwrap(),
            b"outside sentinel"
        );
        assert_eq!(fs::read_dir(area.path().join("repo")).unwrap().count(), 1);
    }
}
