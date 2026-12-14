//! Read-only browsing of explicitly configured rclone remotes.
//! Only direct SFTP and local fixture backends are currently allowed.
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}
fn run(mut command: Command) -> io::Result<Value> {
    let o = command.stdin(Stdio::null()).output()?;
    if !o.status.success() {
        return Err(io::Error::other(format!("rclone failed ({})", o.status)));
    }
    serde_json::from_slice(&o.stdout).map_err(io::Error::other)
}
fn command(config: &Path) -> io::Result<Command> {
    if !fs::symlink_metadata(config)?.is_file() {
        return Err(invalid("config must be a regular file"));
    }
    let mut c = Command::new("rclone");
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("RCLONE_")
        {
            c.env_remove(key);
        }
    }
    c.arg("--config").arg(fs::canonicalize(config)?).args([
        "--contimeout",
        "10s",
        "--timeout",
        "30s",
        "--retries",
        "1",
        "--low-level-retries",
        "1",
    ]);
    Ok(c)
}
pub fn list(config: &Path) -> io::Result<Value> {
    let mut c = command(config)?;
    c.args(["listremotes", "--json", "--source", "file", "--exact"]);
    run(c)
}
pub fn browse(
    config: &Path,
    name: &str,
    path: &str,
    known_hosts: Option<&Path>,
) -> io::Result<Value> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(invalid("invalid remote name"));
    }
    if path.chars().any(char::is_control)
        || path.contains('\\')
        || path.split('/').any(|p| p == ".." || p == ".")
    {
        return Err(invalid("invalid remote path"));
    }
    let mut c = command(config)?;
    c.args([
        "listremotes",
        "--json",
        "--name",
        name,
        "--source",
        "file",
        "--exact",
    ]);
    let listed = run(c)?;
    let matches = listed
        .as_array()
        .ok_or_else(|| invalid("unsupported rclone listremotes output"))?;
    let entry = matches
        .iter()
        .find(|r| r["name"].as_str() == Some(name))
        .ok_or_else(|| invalid("configured remote not found"))?;
    let backend = entry["type"]
        .as_str()
        .ok_or_else(|| invalid("missing remote type"))?;
    let mut c = command(config)?;
    match backend {
        "sftp" => {
            let hosts = known_hosts.ok_or_else(|| invalid("SFTP requires a known_hosts file"))?;
            if !fs::symlink_metadata(hosts)?.is_file() {
                return Err(invalid("known_hosts must be a regular file"));
            }
            let hosts: PathBuf = fs::canonicalize(hosts)?;
            c.arg("--sftp-known-hosts-file").arg(hosts).args([
                "--sftp-ssh=",
                "--sftp-host-keys=",
                "--sftp-shell-type=none",
                "--sftp-disable-hashcheck",
            ]);
        }
        "local" => {}
        _ => {
            return Err(invalid(
                "only direct SFTP and local backends are implemented",
            ));
        }
    }
    c.args(["lsjson", "--max-depth", "1", "--"])
        .arg(format!("{name}:{path}"));
    run(c)
}
