//! Explicit local encrypted backup through a trusted restic executable.
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fmt, fs, io,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

mod schedule;
pub use schedule::{preview_daily_schedule, preview_schedule, systemd_schedule};

pub enum Operation<'a> {
    Init,
    Create(&'a Path),
    List,
    RetentionPreview {
        keep_last: u16,
    },
    Check,
    Restore {
        snapshot: &'a str,
        destination: &'a Path,
    },
}

/// A failed operation that may have left real data behind. Neither case is success.
#[derive(Debug)]
pub enum BackupFailure {
    IncompleteSnapshot,
    UnverifiedRestore,
}

impl fmt::Display for BackupFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::IncompleteSnapshot => {
                "some source files could not be read; restic saved an incomplete snapshot"
            }
            Self::UnverifiedRestore => {
                "restore was not verified; the new destination may contain partial data"
            }
        })
    }
}

impl std::error::Error for BackupFailure {}

#[cfg(unix)]
fn create_restore_directory(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;

    fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(not(unix))]
fn create_restore_directory(path: &Path) -> io::Result<()> {
    fs::create_dir(path)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn existing(path: &Path, directory: bool) -> io::Result<PathBuf> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink()
        || (if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        })
    {
        return Err(invalid(
            "expected a real directory or regular file, not a symlink",
        ));
    }
    fs::canonicalize(path)
}

fn report(output: Output) -> io::Result<Value> {
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "restic failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(serde_json::from_str(&stdout).unwrap_or_else(|_| json!({
        "messages": stdout.lines().map(|l| serde_json::from_str::<Value>(l).unwrap_or_else(|_| json!(l))).collect::<Vec<_>>()
    })))
}

fn local_command(
    repository: &Path,
    password_file: &Path,
) -> io::Result<(Command, PathBuf, PathBuf)> {
    let repo = existing(repository, true)?;
    let pass = existing(password_file, false)?;
    if pass.starts_with(&repo) {
        return Err(invalid("password file must be outside the repository"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(&pass)?.permissions().mode() & 0o077 != 0 {
            return Err(invalid(
                "password file must not be accessible to group or others (chmod 600)",
            ));
        }
    }
    let mut command = Command::new("restic");
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("RESTIC_")
        {
            command.env_remove(key);
        }
    }
    command
        .args(["--no-cache", "--quiet", "--json", "--repo"])
        .arg(&repo)
        .arg("--password-file")
        .arg(&pass)
        .stdin(Stdio::null());
    Ok((command, repo, pass))
}

/// A non-interactive desktop check. Restic checks stored repository data; it
/// may take a repository lock and does not know which source files were omitted.
pub fn check_bounded(repository: &Path, password_file: &Path) -> io::Result<()> {
    let (mut command, _, _) = local_command(repository, password_file)?;
    command.args(["check", "--read-data"]);
    bounded_check(command, Duration::from_secs(120))
}

fn bounded_check(mut command: Command, limit: Duration) -> io::Result<()> {
    // Avoid unbounded output and never surface a provider's private paths.
    let start = Instant::now();
    let mut child = command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let error = loop {
        let remaining = limit.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            break io::Error::new(io::ErrorKind::TimedOut, "restic repository check timed out");
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err(io::Error::other("restic repository check failed")),
            Ok(None) => thread::sleep(remaining.min(Duration::from_millis(40))),
            Err(error) => break error,
        }
    };
    // Only trusted restic is launched, without a shell or a password command.
    // Reap it before reporting. A timed-out check may leave a repository lock.
    let _ = child.kill();
    child.wait()?;
    Err(error)
}

const MAX_PREVIEW_BYTES: u64 = 8 * 1024 * 1024;

fn preview_output(mut command: Command, limit: Duration) -> io::Result<Vec<u8>> {
    let deadline = Instant::now() + limit;
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let (send, receive) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let output = stdout
            .take(MAX_PREVIEW_BYTES + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = send.send(output);
    });
    let mut collect = || {
        let timeout = || {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "restic retention preview timed out",
            )
        };
        let bytes = receive
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| timeout())??;
        if bytes.len() as u64 > MAX_PREVIEW_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "restic retention preview exceeds its output limit",
            ));
        }
        loop {
            match child.try_wait()? {
                Some(status) if status.success() => return Ok(bytes),
                Some(_) => return Err(io::Error::other("restic retention preview failed")),
                None if Instant::now() >= deadline => return Err(timeout()),
                None => thread::sleep(Duration::from_millis(10)),
            }
        }
    };
    let result = collect();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn retention_report(bytes: &[u8], keep_last: u16) -> io::Result<Value> {
    fn malformed() -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected restic retention preview",
        )
    }
    // Older restic versions emit no JSON for a successful empty preview.
    let raw: Vec<Value> = if bytes.iter().all(u8::is_ascii_whitespace) {
        Vec::new()
    } else {
        serde_json::from_slice(bytes).map_err(|_| malformed())?
    };
    let mut groups = Vec::new();
    let mut seen = HashSet::new();
    for group in &raw {
        let host = group
            .get("host")
            .and_then(Value::as_str)
            .ok_or_else(malformed)?;
        let paths = group
            .get("paths")
            .and_then(Value::as_array)
            .ok_or_else(malformed)?;
        if paths.is_empty()
            || paths
                .iter()
                .any(|path| path.as_str().is_none_or(str::is_empty))
        {
            return Err(malformed());
        }
        let mut ids = |key| -> io::Result<Vec<&str>> {
            let entries = group.get(key).ok_or_else(malformed)?;
            if entries.is_null() {
                return Ok(Vec::new());
            }
            entries
                .as_array()
                .ok_or_else(malformed)?
                .iter()
                .map(|entry| {
                    let id = entry
                        .get("id")
                        .and_then(Value::as_str)
                        .ok_or_else(malformed)?;
                    if id.len() != 64
                        || !id
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                        || !seen.insert(id)
                    {
                        return Err(malformed());
                    }
                    Ok(id)
                })
                .collect()
        };
        let keep = ids("keep")?;
        let candidates = ids("remove")?;
        if keep.is_empty() || (!candidates.is_empty() && keep.len() != usize::from(keep_last)) {
            return Err(malformed());
        }
        groups
            .push(json!({ "host": host, "paths": paths, "keep": keep, "candidates": candidates }));
    }
    Ok(json!({
        "mode": "retention-preview",
        "keep_last": keep_last,
        "group_by": ["host", "paths"],
        "recoverability_verification": "not_performed",
        "groups": groups
    }))
}

pub fn run(repository: &Path, password_file: &Path, operation: Operation<'_>) -> io::Result<Value> {
    let (mut command, repo, pass) = local_command(repository, password_file)?;
    let creating = matches!(operation, Operation::Create(_));
    let mut restore_target = None;
    match operation {
        Operation::Init => {
            if fs::read_dir(&repo)?.next().is_some() {
                return Err(invalid(
                    "repository initialization requires an empty directory",
                ));
            }
            command.arg("init");
        }
        Operation::Create(source) => {
            let source = existing(source, true)?;
            if repo.starts_with(&source) || source.starts_with(&repo) || pass.starts_with(&source) {
                return Err(invalid(
                    "source, repository and password file must not overlap",
                ));
            }
            command
                .args(["backup", "--one-file-system", "--"])
                .arg(source);
        }
        Operation::List => {
            command.arg("snapshots");
        }
        Operation::RetentionPreview { keep_last } => {
            if keep_last == 0 {
                return Err(invalid(
                    "retention preview requires at least one kept snapshot",
                ));
            }
            command
                .args([
                    "--no-lock",
                    "forget",
                    "--dry-run",
                    "--group-by",
                    "host,paths",
                    "--keep-last",
                ])
                .arg(keep_last.to_string());
            return retention_report(
                &preview_output(command, Duration::from_secs(30))?,
                keep_last,
            );
        }
        Operation::Check => {
            command.args(["check", "--read-data"]);
        }
        Operation::Restore {
            snapshot,
            destination,
        } => {
            if snapshot.len() != 64 || !snapshot.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid(
                    "restore requires an explicit full 64-character snapshot ID",
                ));
            }
            let parent = existing(
                destination
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new(".")),
                true,
            )?;
            let target = parent.join(
                destination
                    .file_name()
                    .ok_or_else(|| invalid("invalid destination"))?,
            );
            if target.starts_with(&repo) || repo.starts_with(&target) {
                return Err(invalid("restore target overlaps repository"));
            }
            create_restore_directory(&target)?;
            command
                .args(["restore", "--verify", "--sparse", "--target"])
                .arg(&target)
                .arg(snapshot);
            restore_target = Some(target);
        }
    }
    let result = match command.output() {
        Ok(output) if creating && output.status.code() == Some(3) => {
            return Err(io::Error::other(BackupFailure::IncompleteSnapshot));
        }
        output if restore_target.is_some() => output.and_then(report).map_err(|_| {
            // The directory was created successfully. Do not delete or retry into it.
            io::Error::other(BackupFailure::UnverifiedRestore)
        })?,
        output => output.and_then(report)?,
    };
    Ok(if let Some(target) = restore_target {
        json!({"restored_to":target,"verified":true,"restic":result})
    } else {
        result
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn desktop_check_requires_success_and_enforces_deadline() {
        bounded_check(Command::new("true"), Duration::from_secs(1)).unwrap();
        let failed = bounded_check(Command::new("false"), Duration::from_secs(1)).unwrap_err();
        assert_eq!(failed.to_string(), "restic repository check failed");
        let mut blocked = Command::new("sleep");
        blocked.arg("10");
        let start = Instant::now();
        let error = bounded_check(blocked, Duration::from_millis(100)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}

#[cfg(test)]
mod retention_tests {
    use super::*;

    #[test]
    fn retention_requires_exact_disjoint_ids_and_a_kept_snapshot() {
        let kept = "a".repeat(64);
        let old = "b".repeat(64);
        let fixture = |remove| {
            json!([{
                "host": "fixture", "paths": ["/demo"], "keep": [{"id": kept}], "remove": remove
            }])
        };
        let encode = |value| serde_json::to_vec(&value).unwrap();
        let valid = encode(fixture(json!([{"id": old}])));
        let result = retention_report(&valid, 1).unwrap();
        assert_eq!(result["groups"][0]["keep"], json!([kept]));
        assert_eq!(result["groups"][0]["candidates"], json!([old]));
        for invalid in [
            encode(fixture(json!([{"id": kept}]))),
            encode(fixture(json!([{"id": "abcd"}]))),
            encode(
                json!([{"host": "fixture", "paths": ["/demo"], "keep": null, "remove": [{"id": old}]}]),
            ),
            b"not json".to_vec(),
        ] {
            assert_eq!(
                retention_report(&invalid, 1).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
        assert!(retention_report(&valid, 2).is_err());
        assert_eq!(retention_report(b"", 1).unwrap()["groups"], json!([]));
        assert_eq!(
            retention_report(&encode(fixture(Value::Null)), 3).unwrap()["groups"][0]["candidates"],
            json!([])
        );
    }
}
