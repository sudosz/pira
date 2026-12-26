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

#[cfg(target_os = "linux")]
mod pinned;
#[cfg(target_os = "linux")]
mod restore_linux;
mod schedule;
mod snapshot_browser;
pub mod timer_status;
pub use schedule::{
    SystemdScheduleOptions, preview_daily_schedule, preview_schedule, systemd_schedule,
    systemd_schedule_due, systemd_schedule_with_options,
};
pub use snapshot_browser::{BrowseEntry, BrowseKind, SnapshotListing, browse as browse_snapshot};

fn validate_repository_fingerprint(fingerprint: &str) -> io::Result<()> {
    fn lowercase_hex(bytes: &[u8]) -> bool {
        bytes
            .iter()
            .all(|&byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }

    fn id(part: &str) -> bool {
        (1..=16).contains(&part.len())
            && lowercase_hex(part.as_bytes())
            && (part.len() == 1 || !part.starts_with('0'))
    }

    let fields: Vec<_> = fingerprint.splitn(5, ':').collect();
    if let ["v1", device, inode, hash] = fields.as_slice()
        && id(device)
        && id(inode)
        && hash.len() == 64
        && lowercase_hex(hash.as_bytes())
    {
        return Ok(());
    }
    Err(invalid(
        "use the fingerprint printed by pira backup-fingerprint",
    ))
}

pub enum Operation<'a> {
    Init,
    PreviewCreate(&'a Path),
    Create(&'a Path),
    CreatePinned {
        source: &'a Path,
        fingerprint: &'a str,
    },
    List,
    BrowseSnapshot {
        snapshot: &'a str,
        folder: &'a str,
    },
    RetentionPreview {
        keep_last: u16,
    },
    RetentionPolicyPreview(RetentionPolicy),
    Check,
    PreviewRestore {
        snapshot: &'a str,
        destination: &'a Path,
    },
    Restore {
        snapshot: &'a str,
        destination: &'a Path,
    },
}

/// Keep the newest snapshots plus the newest snapshot in selected calendar periods.
#[derive(Clone, Copy, Debug, Default)]
pub struct RetentionPolicy {
    pub keep_last: u16,
    pub keep_daily: Option<u16>,
    pub keep_weekly: Option<u16>,
    pub keep_monthly: Option<u16>,
}

impl RetentionPolicy {
    fn periods(self) -> [(&'static str, Option<u16>); 3] {
        [
            ("--keep-daily", self.keep_daily),
            ("--keep-weekly", self.keep_weekly),
            ("--keep-monthly", self.keep_monthly),
        ]
    }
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

fn local_paths(repository: &Path, password_file: &Path) -> io::Result<(PathBuf, PathBuf)> {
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
    Ok((repo, pass))
}

fn restic_command(repo: &Path, pass: &Path) -> Command {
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
        .arg(repo)
        .arg("--password-file")
        .arg(pass)
        .stdin(Stdio::null());
    command
}

fn local_command(
    repository: &Path,
    password_file: &Path,
) -> io::Result<(Command, PathBuf, PathBuf)> {
    let (repo, pass) = local_paths(repository, password_file)?;
    Ok((restic_command(&repo, &pass), repo, pass))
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
        let timeout =
            || io::Error::new(io::ErrorKind::TimedOut, "restic metadata request timed out");
        let bytes = receive
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| timeout())??;
        if bytes.len() as u64 > MAX_PREVIEW_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "restic metadata request exceeds its output limit",
            ));
        }
        loop {
            match child.try_wait()? {
                Some(status) if status.success() => return Ok(bytes),
                Some(_) => return Err(io::Error::other("restic metadata request failed")),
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

fn retention_report(bytes: &[u8], policy: RetentionPolicy) -> io::Result<Value> {
    let minimum = usize::from(policy.keep_last);
    let maximum = minimum
        + policy
            .periods()
            .into_iter()
            .filter_map(|(_, count)| count.map(usize::from))
            .sum::<usize>();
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
        if keep.is_empty()
            || keep.len() > maximum
            || (!candidates.is_empty() && keep.len() < minimum)
        {
            return Err(malformed());
        }
        groups
            .push(json!({ "host": host, "paths": paths, "keep": keep, "candidates": candidates }));
    }
    let mut report = json!({
        "mode": "retention-preview",
        "keep_last": policy.keep_last,
        "group_by": ["host", "paths"],
        "recoverability_verification": "not_performed",
        "groups": groups
    });
    for (flag, count) in policy.periods() {
        if let Some(count) = count {
            report[flag.trim_start_matches('-').replace('-', "_")] = json!(count);
        }
    }
    Ok(report)
}

fn preview_retention(mut command: Command, policy: RetentionPolicy) -> io::Result<Value> {
    if policy.keep_last == 0
        || policy
            .periods()
            .into_iter()
            .any(|(_, count)| count == Some(0))
    {
        return Err(invalid("retention rules must keep at least one snapshot"));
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
        .arg(policy.keep_last.to_string());
    for (flag, count) in policy.periods() {
        if let Some(count) = count {
            command.arg(flag).arg(count.to_string());
        }
    }
    retention_report(&preview_output(command, Duration::from_secs(30))?, policy)
}

/// Review a Linux repository directory and opaque config fingerprint without running restic.
pub fn repository_fingerprint(repository: &Path) -> io::Result<Value> {
    #[cfg(target_os = "linux")]
    {
        Ok(json!({
            "mode": "local-repository-fingerprint",
            "fingerprint": pinned::Repository::open(repository)?.fingerprint()?,
            "snapshot_written": false
        }))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = repository;
        Err(invalid(
            "repository fingerprinting is only supported on Linux",
        ))
    }
}

fn backup_source(source: &Path, repo: &Path, pass: &Path) -> io::Result<PathBuf> {
    let source = existing(source, true)?;
    if repo.starts_with(&source) || source.starts_with(repo) || pass.starts_with(&source) {
        return Err(invalid(
            "source, repository and password file must not overlap",
        ));
    }
    Ok(source)
}

fn run_pinned_backup(
    repository: &Path,
    password_file: &Path,
    source: &Path,
    expected: &str,
) -> io::Result<Value> {
    #[cfg(target_os = "linux")]
    {
        // No process starts and nothing is written until the held directory and
        // bounded config match an independently reviewed fingerprint.
        validate_repository_fingerprint(expected)?;
        let held = pinned::Repository::open(repository)?;
        if held.fingerprint()? != expected {
            return Err(invalid(
                "backup repository changed since review; no backup started",
            ));
        }
        let (repo, pass) = local_paths(repository, password_file)?;
        let anchored_path = held.process_path();
        let anchored_real_path = fs::canonicalize(&anchored_path)?;
        if anchored_real_path != repo {
            return Err(invalid(
                "backup repository moved since review; no backup started",
            ));
        }
        let source = backup_source(source, &anchored_real_path, &pass)?;
        let output = restic_command(&anchored_path, &pass)
            .args(["backup", "--one-file-system", "--"])
            .arg(source)
            .output()?;
        if output.status.code() == Some(3) {
            return Err(io::Error::other(BackupFailure::IncompleteSnapshot));
        }
        if !output.status.success() {
            return Err(io::Error::other(
                "restic could not complete the pinned backup",
            ));
        }
        if !held.fingerprint().is_ok_and(|actual| actual == expected)
            || !pinned::Repository::open(repository)
                .and_then(|current| current.fingerprint())
                .is_ok_and(|actual| actual == expected)
        {
            return Err(io::Error::other(
                "repository identity changed during the run; backup not confirmed",
            ));
        }
        Ok(json!({
            "repository_fingerprint_matched": true,
            "restic": report(output)?
        }))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (repository, password_file, source, expected);
        Err(invalid("pinned backup is only supported on Linux"))
    }
}

fn check_repository_config(repo: &Path) -> io::Result<()> {
    match fs::symlink_metadata(repo.join("config")) {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(invalid("backup repository needs a regular config file")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Err(invalid(
            "backup repository config is missing; select an initialized repository",
        )),
        Err(err) => Err(err),
    }
}

fn display_path(path: &Path) -> io::Result<&str> {
    path.to_str()
        .ok_or_else(|| invalid("backup review requires paths that can be displayed exactly"))
}

fn preview_create(repository: &Path, password_file: &Path, source: &Path) -> io::Result<Value> {
    let (repo, pass) = local_paths(repository, password_file)?;
    let source = backup_source(source, &repo, &pass)?;
    check_repository_config(&repo)?;
    Ok(json!({
        "mode": "backup-create-preview",
        "source": display_path(&source)?,
        "repository": display_path(&repo)?,
        "one_file_system": true,
        "metadata_only": true,
        "provider_started": false,
        "repository_verified": false,
        "execution_authorized": false,
    }))
}

fn validate_snapshot(snapshot: &str) -> io::Result<()> {
    if snapshot.len() != 64 || !snapshot.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid(
            "restore requires an explicit full 64-character snapshot ID",
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn restore_target(repo: &Path, snapshot: &str, destination: &Path) -> io::Result<PathBuf> {
    validate_snapshot(snapshot)?;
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
    if target.starts_with(repo) || repo.starts_with(&target) {
        return Err(invalid("restore target overlaps repository"));
    }
    // Validate serialization before the actual restore can create a directory.
    display_path(&target)?;
    Ok(target)
}

/// A read-only review retains exact local directory identity until confirmation.
/// On other platforms actual restore is disabled until equivalent safe pinning
/// is supported. Metadata-only preview does not authorize an operation.
pub struct RestoreReview {
    target: PathBuf,
    #[cfg(target_os = "linux")]
    repository: pinned::Repository,
    #[cfg(target_os = "linux")]
    repository_path: PathBuf,
    #[cfg(target_os = "linux")]
    repository_fingerprint: String,
    #[cfg(target_os = "linux")]
    password: PathBuf,
    snapshot: String,
    #[cfg(target_os = "linux")]
    destination: restore_linux::Destination,
}

impl RestoreReview {
    pub fn destination(&self) -> &Path {
        &self.target
    }
    pub fn snapshot(&self) -> &str {
        &self.snapshot
    }
}

pub const fn supports_pinned_restore() -> bool {
    cfg!(target_os = "linux")
}

#[cfg(not(target_os = "linux"))]
fn restore_unsupported<T>() -> io::Result<T> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Safe pinned restore currently requires Linux",
    ))
}

pub fn review_restore(
    repository: &Path,
    password_file: &Path,
    snapshot: &str,
    destination: &Path,
) -> io::Result<RestoreReview> {
    #[cfg(target_os = "linux")]
    {
        validate_snapshot(snapshot)?;
        let (repo, pass) = local_paths(repository, password_file)?;
        check_repository_config(&repo)?;
        let destination = restore_linux::Destination::review(destination)?;
        let target = destination.path().to_owned();
        if target.starts_with(&repo) || repo.starts_with(&target) {
            return Err(invalid("restore target overlaps repository"));
        }
        display_path(&target)?;
        display_path(&repo)?;
        let repository = pinned::Repository::open(&repo)?;
        let repository_fingerprint = repository.fingerprint()?;
        Ok(RestoreReview {
            target,
            repository,
            repository_path: repo,
            repository_fingerprint,
            password: pass,
            snapshot: snapshot.to_owned(),
            destination,
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (repository, password_file, snapshot, destination);
        restore_unsupported()
    }
}

pub fn restore_reviewed(review: RestoreReview) -> io::Result<Value> {
    #[cfg(target_os = "linux")]
    {
        // Refuse a changed repository before creating a destination, and keep
        // the reviewed repository's descriptor open throughout Restic as well.
        let (repo, pass) = local_paths(&review.repository_path, &review.password)?;
        if repo != review.repository_path
            || pass != review.password
            || pinned::Repository::open(&repo)?.fingerprint()? != review.repository_fingerprint
            || review.repository.fingerprint()? != review.repository_fingerprint
        {
            return Err(invalid(
                "reviewed repository or password path changed; review again",
            ));
        }
        let target = review.destination.create()?;
        let mut command = restic_command(&review.repository.process_path(), &pass);
        command
            .args(["restore", "--verify", "--sparse", "--target"])
            .arg(target.process_path())
            .arg(&review.snapshot);
        let result = command
            .output()
            .and_then(report)
            .map_err(|_| io::Error::other(BackupFailure::UnverifiedRestore))?;
        target
            .verify()
            .map_err(|_| io::Error::other(BackupFailure::UnverifiedRestore))?;
        Ok(json!({"restored_to":target.path(),"verified":true,"restic":result}))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = review;
        restore_unsupported()
    }
}

fn preview_restore(
    repository: &Path,
    password_file: &Path,
    snapshot: &str,
    destination: &Path,
) -> io::Result<Value> {
    #[cfg(target_os = "linux")]
    let (repo, target) = {
        let review = review_restore(repository, password_file, snapshot, destination)?;
        (review.repository_path, review.target)
    };
    #[cfg(not(target_os = "linux"))]
    let (repo, target) = {
        let (repo, _) = local_paths(repository, password_file)?;
        check_repository_config(&repo)?;
        let target = restore_target(&repo, snapshot, destination)?;
        match fs::symlink_metadata(&target) {
            Ok(_) => return Err(invalid("restore destination must not already exist")),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        (repo, target)
    };
    Ok(json!({
        "mode": "backup-restore-preview",
        "repository": display_path(&repo)?,
        "snapshot": snapshot,
        "destination": display_path(&target)?,
        "metadata_only": true,
        "destination_created": false,
        "provider_started": false,
        "snapshot_verified": false,
        "execution_authorized": false,
        "pinned_restore_supported": supports_pinned_restore(),
    }))
}

pub fn run(repository: &Path, password_file: &Path, operation: Operation<'_>) -> io::Result<Value> {
    if let Operation::PreviewCreate(source) = operation {
        return preview_create(repository, password_file, source);
    }
    if let Operation::PreviewRestore {
        snapshot,
        destination,
    } = operation
    {
        return preview_restore(repository, password_file, snapshot, destination);
    }
    if let Operation::Restore {
        snapshot,
        destination,
    } = operation
    {
        return restore_reviewed(review_restore(
            repository,
            password_file,
            snapshot,
            destination,
        )?);
    }
    if let Operation::BrowseSnapshot { snapshot, folder } = operation {
        return serde_json::to_value(snapshot_browser::browse(
            repository,
            password_file,
            snapshot,
            folder,
        )?)
        .map_err(io::Error::other);
    }
    if let Operation::CreatePinned {
        source,
        fingerprint,
    } = operation
    {
        return run_pinned_backup(repository, password_file, source, fingerprint);
    }
    let (mut command, repo, pass) = local_command(repository, password_file)?;
    let creating = matches!(operation, Operation::Create(_));
    match operation {
        Operation::Init => {
            if fs::read_dir(&repo)?.next().is_some() {
                return Err(invalid(
                    "repository initialization requires an empty directory",
                ));
            }
            command.arg("init");
        }
        Operation::PreviewCreate(_) => unreachable!("handled without creating a provider command"),
        Operation::Create(source) => {
            command
                .args(["backup", "--one-file-system", "--"])
                .arg(backup_source(source, &repo, &pass)?);
        }
        Operation::CreatePinned { .. } => unreachable!("handled before opening the path"),
        Operation::List => {
            command.arg("snapshots");
        }
        Operation::BrowseSnapshot { .. } => unreachable!("handled before launching provider"),
        Operation::RetentionPreview { keep_last } => {
            return preview_retention(
                command,
                RetentionPolicy {
                    keep_last,
                    ..Default::default()
                },
            );
        }
        Operation::RetentionPolicyPreview(policy) => {
            return preview_retention(command, policy);
        }
        Operation::Check => {
            command.args(["check", "--read-data"]);
        }
        Operation::PreviewRestore { .. } => {
            unreachable!("handled without creating a provider command")
        }
        Operation::Restore { .. } => unreachable!("restore handled through pinned review"),
    }
    match command.output() {
        Ok(output) if creating && output.status.code() == Some(3) => {
            Err(io::Error::other(BackupFailure::IncompleteSnapshot))
        }
        output => output.and_then(report),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn reviewed_restore_rejects_changed_parent_or_repository_before_provider() {
        use std::os::unix::fs::PermissionsExt;
        let area = tempfile::tempdir().unwrap();
        let root = area.path().canonicalize().unwrap();
        let repo = root.join("repo");
        let parent = root.join("parent");
        let password = root.join("password");
        let target = parent.join("restored");
        fs::create_dir(&repo).unwrap();
        fs::create_dir(&parent).unwrap();
        fs::write(repo.join("config"), b"synthetic config").unwrap();
        fs::write(&password, b"synthetic password").unwrap();
        fs::set_permissions(&password, fs::Permissions::from_mode(0o600)).unwrap();
        let snapshot = "b".repeat(64);

        let reviewed = review_restore(&repo, &password, &snapshot, &target).unwrap();
        assert_eq!(reviewed.destination(), target);
        assert_eq!(reviewed.snapshot(), snapshot);
        assert!(!target.exists());
        fs::rename(&parent, root.join("old-parent")).unwrap();
        fs::create_dir(&parent).unwrap();
        assert!(restore_reviewed(reviewed).is_err());
        assert!(!target.exists());
        assert!(!root.join("old-parent/restored").exists());

        let reviewed = review_restore(&repo, &password, &snapshot, &target).unwrap();
        fs::rename(&repo, root.join("old-repo")).unwrap();
        fs::create_dir(&repo).unwrap();
        fs::write(repo.join("config"), b"synthetic config").unwrap();
        assert!(restore_reviewed(reviewed).is_err());
        assert!(!target.exists());
    }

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

    fn keep(keep_last: u16) -> RetentionPolicy {
        RetentionPolicy {
            keep_last,
            ..Default::default()
        }
    }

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
        let result = retention_report(&valid, keep(1)).unwrap();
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
                retention_report(&invalid, keep(1)).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
        assert!(retention_report(&valid, keep(2)).is_err());
        assert_eq!(retention_report(b"", keep(1)).unwrap()["groups"], json!([]));
        assert_eq!(
            retention_report(&encode(fixture(Value::Null)), keep(3)).unwrap()["groups"][0]["candidates"],
            json!([])
        );
    }
}
