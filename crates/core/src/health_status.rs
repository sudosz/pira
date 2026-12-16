//! Minimal shell status. This adapter never enumerates or reads a disk.
use serde::{Deserialize, Serialize};

const EXPIRES_AFTER_SECONDS: u64 = 150;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Condition {
    NoWarning,
    Warning,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    sampled_at: u64,
    temperature_celsius: Option<i64>,
    condition: Condition,
}

fn sample_age(sampled_at: u64, now: u64) -> Option<u64> {
    if sampled_at == 0 {
        return None;
    }
    now.checked_sub(sampled_at)
        .filter(|&age| age <= EXPIRES_AFTER_SECONDS)
}

/// Whether an existing publication is recent enough for any status consumer.
pub fn is_recent(sampled_at: Option<u64>, now: u64) -> bool {
    sampled_at
        .and_then(|stamp| sample_age(stamp, now))
        .is_some()
}

impl Sample {
    fn age(self, now: u64) -> Option<u64> {
        sample_age(self.sampled_at, now)
    }
}

#[derive(Debug, Serialize)]
pub struct WaybarStatus {
    pub text: String,
    pub tooltip: String,
    pub class: &'static str,
}

fn waybar_view(sample: Option<Sample>, now: u64) -> WaybarStatus {
    let Some((sample, age)) = sample.and_then(|sample| Some((sample, sample.age(now)?))) else {
        return WaybarStatus {
            text: "Disk · —".into(),
            tooltip: "No recent Pira live reading".into(),
            class: "offline",
        };
    };
    let (status, class) = match sample.condition {
        Condition::NoWarning => ("No SMART warning reported", "no-warning"),
        Condition::Warning => ("Drive reports a SMART warning", "warning"),
        Condition::Unknown => ("SMART status unknown", "unknown"),
    };
    let text = sample
        .temperature_celsius
        .filter(|value| (-40..=200).contains(value))
        .map_or_else(
            || {
                if class == "warning" {
                    "Disk · Warning".into()
                } else {
                    "Disk · Live".into()
                }
            },
            |temperature| format!("{temperature} °C"),
        );
    WaybarStatus {
        text,
        tooltip: format!("Pira · {status}\nSampled {age}s ago"),
        class,
    }
}

/// Versioned, shell-neutral snapshot. No identifiers, personal paths, or credentials.
#[derive(Debug, Serialize)]
pub struct Status {
    pub schema_version: u8,
    pub state: &'static str,
    pub sampled_at_unix: Option<u64>,
    pub temperature_celsius: Option<i64>,
    pub smart_condition: Option<&'static str>,
}

fn read_snapshot() -> (Option<Sample>, u64) {
    #[cfg(target_os = "linux")]
    if let Some(now) = linux::clock() {
        return (linux::read_latest(now), now);
    }
    (None, 0)
}

/// Read the user's opt-in status from the local cache, without querying hardware.
pub fn status() -> Status {
    let (sample, now) = read_snapshot();
    let sample = sample.filter(|sample| sample.age(now).is_some());
    Status {
        schema_version: 1,
        state: if sample.is_some() {
            "live"
        } else {
            "unavailable"
        },
        sampled_at_unix: sample.map(|sample| sample.sampled_at),
        temperature_celsius: sample
            .and_then(|sample| sample.temperature_celsius)
            .filter(|value| (-40..=200).contains(value)),
        smart_condition: sample.map(|sample| match sample.condition {
            Condition::NoWarning => "no_warning",
            Condition::Warning => "warning",
            Condition::Unknown => "unknown",
        }),
    }
}

/// Optional formatting adapter for Waybar. It is not part of the publisher.
pub fn waybar_status() -> WaybarStatus {
    let (sample, now) = read_snapshot();
    waybar_view(sample, now)
}

#[cfg(test)]
#[test]
fn desktop_publication_and_cli_agree_at_expiration() {
    let sample = Sample {
        sampled_at: 300,
        temperature_celsius: Some(43),
        condition: Condition::Warning,
    };
    for (now, recent) in [(299, false), (300, true), (450, true), (451, false)] {
        assert_eq!(is_recent(Some(sample.sampled_at), now), recent);
        assert_eq!(waybar_view(Some(sample), now).class != "offline", recent);
    }
    assert!(!is_recent(None, 300));
    assert!(!is_recent(Some(0), 100));
}

#[cfg(target_os = "linux")]
pub use linux::Publisher;

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::smart::{Facts, Verdict};
    use rustix::process::geteuid;
    use std::{
        fs::{self, DirBuilder, OpenOptions},
        io::{self, Read, Write},
        os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        path::{Path, PathBuf},
        time::{SystemTime, UNIX_EPOCH},
    };

    const GROUP_MASK: u32 = 0o077;
    const MAX_BYTES: u64 = 1024;
    const MAX_ENTRIES: usize = 128;

    pub(super) fn clock() -> Option<u64> {
        Some(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs())
    }

    fn private(directory: &Path) -> bool {
        directory.symlink_metadata().is_ok_and(|metadata| {
            metadata.is_dir()
                && metadata.uid() == geteuid().as_raw()
                && metadata.mode() & GROUP_MASK == 0
        })
    }

    fn root() -> io::Result<PathBuf> {
        let path = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| io::Error::other("no desktop runtime directory"))?;
        if !private(&path) || path.canonicalize()? != path {
            return Err(io::Error::other("runtime directory is not private"));
        }
        Ok(path.join("pira-health-v1"))
    }

    /// Private, ephemeral status sharing while the user has left it enabled.
    pub struct Publisher {
        session: tempfile::TempDir,
    }

    impl Publisher {
        pub fn start() -> io::Result<Self> {
            Self::inside(&root()?)
        }

        fn inside(path: &Path) -> io::Result<Self> {
            match DirBuilder::new().mode(0o700).create(path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            if !private(path) {
                return Err(io::Error::other("status directory is not private"));
            }
            let session = tempfile::Builder::new()
                .prefix("report-")
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir_in(path)?;
            if !private(session.path()) {
                return Err(io::Error::other("session directory is not private"));
            }
            Ok(Self { session })
        }

        pub fn publish(&self, facts: &Facts) -> io::Result<()> {
            let timestamp = facts
                .cached_at_unix
                .filter(|_| facts.refreshed_by_udisks)
                .ok_or_else(|| io::Error::other("no confirmed live sample"))?;
            self.write(Sample {
                sampled_at: timestamp,
                temperature_celsius: facts
                    .temperature_celsius
                    .filter(|value| (-40..=200).contains(value)),
                condition: match facts.verdict {
                    Verdict::Passed => Condition::NoWarning,
                    Verdict::Failing => Condition::Warning,
                    Verdict::Unknown => Condition::Unknown,
                },
            })
        }

        fn write(&self, sample: Sample) -> io::Result<()> {
            if !private(self.session.path()) {
                return Err(io::Error::other("session directory is not private"));
            }
            let mut pending = tempfile::NamedTempFile::new_in(self.session.path())?;
            serde_json::to_writer(&mut pending, &sample)?;
            pending.flush()?;
            pending.persist(self.session.path().join("status.json"))?;
            Ok(())
        }
    }

    fn read(path: &Path, now: u64) -> Option<Sample> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(path)
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file()
            || meta.uid() != geteuid().as_raw()
            || meta.mode() & GROUP_MASK != 0
            || meta.len() > MAX_BYTES
        {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > MAX_BYTES {
            return None;
        }
        let sample: Sample = serde_json::from_slice(&bytes).ok()?;
        sample.age(now)?;
        Some(sample)
    }

    fn newest(root: &Path, now: u64) -> Option<Sample> {
        if !private(root) {
            return None;
        }
        fs::read_dir(root)
            .ok()?
            .take(MAX_ENTRIES)
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name();
                if !name.to_str()?.starts_with("report-") || !private(&entry.path()) {
                    return None;
                }
                read(&entry.path().join("status.json"), now)
            })
            .max_by_key(|sample| sample.sampled_at)
    }

    pub(super) fn read_latest(now: u64) -> Option<Sample> {
        newest(&root().ok()?, now)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn private_reports_are_atomic_revocable_and_expire() {
            let area = tempfile::tempdir().unwrap();
            let root = area.path().join("status");
            let publisher = Publisher::inside(&root).unwrap();
            publisher
                .write(Sample {
                    sampled_at: 300,
                    temperature_celsius: Some(43),
                    condition: Condition::Warning,
                })
                .unwrap();
            assert_eq!(waybar_view(newest(&root, 360), 360).text, "43 °C");
            assert_eq!(waybar_view(newest(&root, 360), 360).class, "warning");
            assert_eq!(waybar_view(newest(&root, 451), 451).class, "offline");
            assert!(newest(&root, 299).is_none());
            let snapshot =
                fs::read_to_string(publisher.session.path().join("status.json")).unwrap();
            assert!(snapshot.starts_with("{\"sampled_at\":300,"));
            assert!(!snapshot.contains("serial"));
            drop(publisher);
            assert!(newest(&root, 360).is_none());
        }

        #[test]
        fn rejects_a_linked_or_public_status_source() {
            use std::os::unix::fs::symlink;
            let area = tempfile::tempdir().unwrap();
            let root = area.path().join("status");
            let publisher = Publisher::inside(&root).unwrap();
            let link = publisher.session.path().join("status.json");
            let other = area.path().join("other");
            fs::write(
                &other,
                br#"{"sampled_at":300,"temperature_celsius":43,"condition":"no_warning"}"#,
            )
            .unwrap();
            fs::set_permissions(&other, fs::Permissions::from_mode(0o600)).unwrap();
            symlink(&other, &link).unwrap();
            assert!(newest(&root, 360).is_none());
            fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(Publisher::inside(&root).is_err());
        }
    }
}
