//! Explicit local encrypted backup through a trusted restic executable.
use serde_json::{Value, json};
use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

pub enum Operation<'a> {
    Init,
    Create(&'a Path),
    List,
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

pub fn run(repository: &Path, password_file: &Path, operation: Operation<'_>) -> io::Result<Value> {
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
