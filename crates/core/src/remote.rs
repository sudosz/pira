//! Read-only browsing of explicitly configured rclone remotes.
//! Only direct SFTP and local fixture backends are currently allowed.
use serde_json::{Value, json};

mod inspect;
mod inspect_destination;
mod summary;
pub use inspect::{ListedFile, ReviewedFile};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
pub use summary::{FolderSummary, ReviewedFolder};

const INPUT_LIMIT: u64 = 1024 * 1024;
const OUTPUT_LIMIT: u64 = 8 * 1024 * 1024;
type Profile = BTreeMap<String, String>;

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}

fn regular(path: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid("expected a regular file, not a symlink"));
    }
    Ok(())
}

fn read_bounded(path: &Path) -> io::Result<Vec<u8>> {
    read_bounded_with_mask(path, 0)
}

fn read_bounded_with_mask(path: &Path, forbidden_mode: u32) -> io::Result<Vec<u8>> {
    regular(path)?;
    let file = fs::File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(invalid("expected a regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & forbidden_mode != 0 {
            return Err(invalid(
                "remote config or host pins permissions are too broad",
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = forbidden_mode;
    let mut bytes = Vec::new();
    file.take(INPUT_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > INPUT_LIMIT {
        return Err(invalid("configuration or host pin file is too large"));
    }
    Ok(bytes)
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn profiles(config: &Path) -> io::Result<BTreeMap<String, Profile>> {
    profiles_with_mask(config, 0)
}

fn profiles_with_mask(config: &Path, forbidden_mode: u32) -> io::Result<BTreeMap<String, Profile>> {
    let bytes = read_bounded_with_mask(config, forbidden_mode)?;
    let source =
        std::str::from_utf8(&bytes).map_err(|_| invalid("expected a plain UTF-8 rclone config"))?;
    let mut parsed = BTreeMap::<String, Profile>::new();
    let mut current = None;
    for line in source.strip_prefix('\u{feff}').unwrap_or(source).lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if name.is_empty()
                || name.contains(['[', ']'])
                || name.chars().any(char::is_control)
                || parsed.insert(name.to_owned(), Profile::new()).is_some()
            {
                return Err(invalid("invalid or duplicate remote section"));
            }
            current = Some(name);
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| invalid("expected a plain rclone key=value config"))?;
        let profile = current
            .and_then(|name| parsed.get_mut(name))
            .ok_or_else(|| invalid("missing remote section"))?;
        let key = key.trim();
        let value = value.trim();
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            || value.chars().any(char::is_control)
            || profile.insert(key.to_owned(), value.to_owned()).is_some()
        {
            return Err(invalid("invalid or duplicate remote setting"));
        }
    }
    Ok(parsed)
}

pub fn list(config: &Path) -> io::Result<Value> {
    Ok(Value::Array(
        profiles(config)?
            .into_iter()
            .filter(|(name, _)| safe_name(name))
            .filter_map(|(name, profile)| {
                profile
                    .get("type")
                    .map(|kind| json!({"name": name, "type": kind, "source": "file"}))
            })
            .collect(),
    ))
}

/// Lists profiles with supported settings, without opening identity files or connecting.
/// Preparing a selection additionally checks local file paths and the chosen host pins.
pub fn list_sftp(config: &Path) -> io::Result<Vec<String>> {
    Ok(profiles(config)?
        .into_iter()
        .filter_map(|(name, profile)| {
            (safe_name(&name) && checked_sftp(profile, false).is_ok()).then_some(name)
        })
        .collect())
}

fn valid_path(path: &str) -> bool {
    path.len() <= 4096
        && !path.chars().any(char::is_control)
        && !path.contains('\\')
        && !path.split('/').any(|p| p == ".." || p == ".")
}

fn provider_path(path: &Path) -> io::Result<&str> {
    path.to_str()
        .filter(|value| !value.contains('$') && !value.chars().any(char::is_control))
        .ok_or_else(|| invalid("unsupported path for the SFTP provider"))
}

fn identity_file(configured: &str) -> io::Result<PathBuf> {
    let path = if let Some(relative) = configured.strip_prefix("~/") {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .ok_or_else(|| invalid("SFTP identity home directory is unavailable"))?;
        PathBuf::from(home).join(relative)
    } else {
        PathBuf::from(configured)
    };
    if !path.is_absolute() {
        return Err(invalid("SFTP identity file must have an absolute path"));
    }
    Ok(path)
}

fn checked_sftp(mut profile: Profile, resolve_identity: bool) -> io::Result<Profile> {
    const ALLOWED: &[&str] = &[
        "type",
        "host",
        "port",
        "user",
        "pass",
        "key_file",
        "key_file_pass",
        "key_use_agent",
        "description",
    ];
    if profile.get("type").is_none_or(|kind| kind != "sftp")
        || profile.keys().any(|key| !ALLOWED.contains(&key.as_str()))
    {
        return Err(invalid("SFTP profile contains unsupported settings"));
    }
    profile.remove("description");
    if !profile.get("host").is_some_and(|value| {
        !value.is_empty()
            && value.len() <= 253
            && (value.parse::<std::net::Ipv6Addr>().is_ok()
                || value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
    }) {
        return Err(invalid("SFTP requires an explicit hostname or address"));
    }
    if !profile.get("user").is_some_and(|value| !value.is_empty()) {
        return Err(invalid("SFTP requires an explicit username"));
    }
    if profile
        .get("port")
        .is_some_and(|value| value.parse::<u16>().ok().is_none_or(|port| port == 0))
    {
        return Err(invalid("SFTP requires a valid port"));
    }
    for key in ["pass", "key_file_pass"] {
        if profile.get(key).is_some_and(|value| {
            !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        }) {
            return Err(invalid("expected an obscured rclone credential"));
        }
    }
    let agent = match profile.get("key_use_agent").map(String::as_str) {
        Some("true") => true,
        None | Some("false") => false,
        _ => return Err(invalid("invalid SSH agent setting")),
    };
    if let Some(configured) = profile.get("key_file").filter(|value| !value.is_empty()) {
        let mut key = identity_file(configured)?;
        if resolve_identity {
            regular(&key)?;
            key = fs::canonicalize(key)?;
        }
        profile.insert("key_file".into(), provider_path(&key)?.to_owned());
    } else if !agent && profile.get("pass").is_none_or(String::is_empty) {
        return Err(invalid(
            "select an SFTP password, identity file, or explicitly enable the SSH agent",
        ));
    }
    if profile
        .get("key_file_pass")
        .is_some_and(|value| !value.is_empty())
        && (agent || profile.get("key_file").is_none_or(String::is_empty))
    {
        return Err(invalid(
            "an SFTP identity passphrase requires a private key file",
        ));
    }
    Ok(profile)
}

/// Prepared locally from one immutable config read and one immutable pin-file read.
/// Contains authentication material; intentionally not Debug or Serialize.
pub struct PreparedSftp {
    name: String,
    profile: Profile,
    pins: Vec<u8>,
}

impl PreparedSftp {
    pub fn host(&self) -> &str {
        &self.profile["host"]
    }

    pub fn user(&self) -> &str {
        &self.profile["user"]
    }

    pub fn port(&self) -> u16 {
        self.profile
            .get("port")
            .and_then(|value| value.parse().ok())
            .unwrap_or(22)
    }

    /// Non-secret bookmark binding. Changes in the target, login name, or
    /// exact trusted host-key material demand a fresh review. Passwords and
    /// identity-key bytes are intentionally not part of this value.
    pub fn review_fingerprint(&self) -> String {
        let port = self.port().to_be_bytes();
        let mut hash = blake3::Hasher::new_derive_key("pira remote bookmark trust v1");
        for part in [
            self.host().as_bytes(),
            &port,
            self.profile["user"].as_bytes(),
            &self.pins,
        ] {
            hash.update(&(part.len() as u64).to_be_bytes());
            hash.update(part);
        }
        hash.finalize().to_hex().to_string()
    }

    pub fn browse(&self, path: &str) -> io::Result<Value> {
        if !path.starts_with('/') || !valid_path(path) {
            return Err(invalid("enter an explicit absolute SFTP directory"));
        }
        browse_prepared(
            &self.name,
            path,
            &self.profile,
            Some(&self.pins),
            Listing::Browse,
        )
    }
}

pub fn prepare_sftp(config: &Path, name: &str, known_hosts: &Path) -> io::Result<PreparedSftp> {
    if !safe_name(name) {
        return Err(invalid("invalid remote name"));
    }
    let mut options = profiles(config)?;
    prepare_profile(
        name,
        options
            .remove(name)
            .ok_or_else(|| invalid("configured remote not found"))?,
        known_hosts,
    )
}

// The Direct Server form accepts a host, not an SSH URL or host:port.
fn direct_host(input: &str) -> io::Result<&str> {
    use std::net::{Ipv4Addr, Ipv6Addr};

    let ipv6 = input
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(input);
    if ipv6.parse::<Ipv6Addr>().is_ok() {
        // Preserve the spelling used in host pins; strip only UI brackets.
        return Ok(ipv6);
    }
    if input.parse::<Ipv4Addr>().is_ok() {
        return Ok(input);
    }
    let hostname = input.strip_suffix('.').unwrap_or(input);
    let labels = || hostname.split('.');
    let numeric_label = |label: &str| {
        label.bytes().all(|b| b.is_ascii_digit())
            || label
                .strip_prefix("0x")
                .or_else(|| label.strip_prefix("0X"))
                .is_some_and(|hex| !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    if input.len() > 253
        || labels().all(numeric_label)
        || !labels().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err(invalid(
            "enter a DNS hostname, IPv4 address, or IPv6 address",
        ));
    }
    Ok(input)
}

/// A direct SFTP endpoint field that needs correction. No network or file access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectEndpointField {
    Host,
    User,
    Port,
}

/// Validate the same endpoint syntax used for connection review, preserving
/// the exact host spelling (except optional IPv6 brackets).
pub fn validate_direct_endpoint<'a>(
    host: &'a str,
    user: &str,
    port: u16,
) -> Result<&'a str, DirectEndpointField> {
    if port == 0 {
        return Err(DirectEndpointField::Port);
    }
    if user.is_empty()
        || user.len() > 128
        || !user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@'))
    {
        return Err(DirectEndpointField::User);
    }
    direct_host(host).map_err(|_| DirectEndpointField::Host)
}

/// Review a directly entered SFTP server offline, with explicit agent authentication.
/// No configuration file is created and no host is contacted during review.
pub fn prepare_sftp_agent(
    host: &str,
    user: &str,
    port: u16,
    verified_pins: &Path,
) -> io::Result<PreparedSftp> {
    let host = validate_direct_endpoint(host, user, port).map_err(|field| match field {
        DirectEndpointField::Host => invalid("enter a DNS hostname, IPv4 address, or IPv6 address"),
        DirectEndpointField::User | DirectEndpointField::Port => {
            invalid("enter a valid SSH username and port")
        }
    })?;
    let options = Profile::from([
        ("type".into(), "sftp".into()),
        ("host".into(), host.into()),
        ("user".into(), user.into()),
        ("port".into(), port.to_string()),
        ("key_use_agent".into(), "true".into()),
    ]);
    let profile = checked_sftp(options, true)?;
    let pins = read_bounded_with_mask(verified_pins, 0o022)?;
    if pins.is_empty() {
        return Err(invalid("known_hosts file must contain a verified host key"));
    }
    Ok(PreparedSftp {
        name: "server".into(),
        profile,
        pins,
    })
}

fn prepare_reviewed_sftp(
    config: &Path,
    name: &str,
    known_hosts: &Path,
) -> io::Result<PreparedSftp> {
    if !safe_name(name) {
        return Err(invalid("invalid remote name"));
    }
    let profile = profiles_with_mask(config, 0o077)?
        .remove(name)
        .ok_or_else(|| invalid("configured remote not found"))?;
    let profile = checked_sftp(profile, true)?;
    let pins = read_bounded_with_mask(known_hosts, 0o022)?;
    if pins.is_empty() {
        return Err(invalid("known_hosts file must contain a verified host key"));
    }
    Ok(PreparedSftp {
        name: name.into(),
        profile,
        pins,
    })
}

fn prepare_profile(name: &str, profile: Profile, known_hosts: &Path) -> io::Result<PreparedSftp> {
    let profile = checked_sftp(profile, true)?;
    let pins = read_bounded(known_hosts)?;
    if pins.is_empty() {
        return Err(invalid("known_hosts file must contain a verified host key"));
    }
    Ok(PreparedSftp {
        name: name.into(),
        profile,
        pins,
    })
}

fn run(mut command: Command, timeout: Duration) -> io::Result<Value> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .take(OUTPUT_LIMIT + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let stop = |child: &mut std::process::Child| {
        let _ = child.kill();
        let _ = child.wait();
    };
    let until = Instant::now() + timeout;
    let bytes = match rx.recv_timeout(timeout) {
        Ok(Ok(bytes)) if bytes.len() as u64 <= OUTPUT_LIMIT => bytes,
        Ok(Ok(_)) => {
            stop(&mut child);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "remote listing exceeds the output limit",
            ));
        }
        Ok(Err(error)) => {
            stop(&mut child);
            return Err(error);
        }
        Err(_) => {
            stop(&mut child);
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "remote directory listing timed out",
            ));
        }
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => {
                return Err(io::Error::other(
                    "rclone could not list the remote directory",
                ));
            }
            Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                stop(&mut child);
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "remote directory listing timed out",
                ));
            }
            Err(error) => {
                stop(&mut child);
                return Err(error);
            }
        }
    }
    serde_json::from_slice(&bytes).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected remote directory listing",
        )
    })
}

fn isolate_provider_env(command: &mut Command, profile: &Profile) {
    // With password/key profiles rclone does not select the Windows Pageant
    // fallback. Also remove inherited Unix agent handles unless opted in.
    if profile
        .get("key_use_agent")
        .is_none_or(|value| value != "true")
    {
        command
            .env_remove("SSH_AUTH_SOCK")
            .env_remove("SSH_AGENT_PID");
    }
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("RCLONE_")
        {
            command.env_remove(key);
        }
    }
}

enum Listing {
    Browse,
    Metadata,
    Summary,
}

const LISTING_TIMEOUT: Duration = Duration::from_secs(45);

fn browse_prepared(
    name: &str,
    path: &str,
    profile: &Profile,
    pins: Option<&[u8]>,
    listing: Listing,
) -> io::Result<Value> {
    let mut dir = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        dir.permissions(fs::Permissions::from_mode(0o700));
    }
    let private = dir.prefix("pira-remote-").tempdir()?;
    let config = private.path().join("config");
    let mut file = tempfile::NamedTempFile::new_in(private.path())?;
    writeln!(file, "[{name}]")?;
    for (key, value) in profile {
        writeln!(file, "{key} = {value}")?;
    }
    file.persist(&config)?;
    let mut command = Command::new("rclone");
    isolate_provider_env(&mut command, profile);
    command.arg("--config").arg(&config).args([
        "--contimeout",
        "10s",
        "--timeout",
        "30s",
        "--retries",
        "1",
        "--low-level-retries",
        "1",
    ]);
    if let Some(pins) = pins {
        let pin_file = private.path().join("known_hosts");
        fs::write(&pin_file, pins)?;
        command
            .arg("--sftp-known-hosts-file")
            .arg(provider_path(&pin_file)?)
            .args([
                "--sftp-ssh=",
                "--sftp-host-keys=",
                "--sftp-pin-host-key=false",
                "--sftp-server-command=",
                "--sftp-subsystem=sftp",
                // Hide server-reported symlinks instead of requesting their
                // target metadata. This does not confine an explicit path.
                "--sftp-skip-links",
                "--sftp-shell-type=none",
                "--sftp-disable-hashcheck",
            ]);
    }
    command.args(["lsjson", "--max-depth", "1"]);
    match listing {
        Listing::Summary => {
            command.args(["--no-mimetype", "--no-modtime"]);
        }
        Listing::Metadata => {
            command.arg("--no-mimetype");
        }
        Listing::Browse => {}
    }
    command.arg("--").arg(format!("{name}:{path}"));
    run(command, LISTING_TIMEOUT)
}

pub fn browse(
    config: &Path,
    name: &str,
    path: &str,
    known_hosts: Option<&Path>,
) -> io::Result<Value> {
    if !safe_name(name) || !valid_path(path) {
        return Err(invalid("invalid remote name or path"));
    }
    let profile = profiles(config)?
        .remove(name)
        .ok_or_else(|| invalid("configured remote not found"))?;
    match profile.get("type").map(String::as_str) {
        Some("sftp") => {
            let pins = known_hosts.ok_or_else(|| invalid("SFTP requires a known_hosts file"))?;
            let prepared = prepare_profile(name, profile, pins)?;
            // Legacy CLI supports paths relative to the remote login directory.
            browse_prepared(
                name,
                path,
                &prepared.profile,
                Some(&prepared.pins),
                Listing::Browse,
            )
        }
        Some("local") if profile.len() == 1 => {
            browse_prepared(name, path, &profile, None, Listing::Browse)
        }
        _ => Err(invalid(
            "only direct SFTP and plain local fixture backends are implemented",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIMPLE: &str = "[demo]\ntype = sftp\nhost = localhost\nport = 2222\nuser = example\npass = fixture_encoded\n";

    #[test]
    fn desktop_preparation_keeps_config_and_pins_snapshot_and_rejects_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        let pins = dir.path().join("verified");
        fs::write(&config, format!("{SIMPLE}[local]\ntype = local\n")).unwrap();
        fs::write(&pins, b"synthetic pins").unwrap();
        assert_eq!(list_sftp(&config).unwrap(), ["demo"]);
        let prepared = prepare_sftp(&config, "demo", &pins).unwrap();
        fs::write(&config, SIMPLE.replace("localhost", "newhost")).unwrap();
        fs::write(&pins, b"changed pins").unwrap();
        assert_eq!(prepared.host(), "localhost");
        assert_eq!(prepared.port(), 2222);
        assert_eq!(prepared.pins, b"synthetic pins");
        for path in ["", "path", "/child/..", "/child/./file"] {
            assert_eq!(
                prepared.browse(path).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }

    #[test]
    fn unsafe_and_ambiguous_profiles_fail_locally_without_secret_output() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        let pins = dir.path().join("verified");
        fs::write(&pins, b"synthetic pins").unwrap();
        for option in [
            "server_command",
            "subsystem",
            "set_env",
            "ssh",
            "http_proxy",
            "socks_proxy",
            "pin_host_key",
            "host_keys",
            "known_hosts_file",
            "pass",
        ] {
            fs::write(&config, format!("{SIMPLE}{option} = not_for_diagnostics\n")).unwrap();
            if option != "pass" {
                assert!(list_sftp(&config).unwrap().is_empty());
            }
            let error = prepare_sftp(&config, "demo", &pins)
                .err()
                .expect("option refused");
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert!(!error.to_string().contains("not_for_diagnostics"));
        }
        fs::write(&config, format!("{SIMPLE}[demo]\ntype = local\n")).unwrap();
        assert!(prepare_sftp(&config, "demo", &pins).is_err());
        fs::write(&config, "[demo]\ntype = local\n").unwrap();
        assert!(prepare_sftp(&config, "demo", &pins).is_err());

        let missing_key = dir.path().join("not-present");
        let key_setting = format!("key_file = {}\n", missing_key.display());
        fs::write(
            &config,
            SIMPLE.replace("pass = fixture_encoded\n", &key_setting),
        )
        .unwrap();
        assert_eq!(list_sftp(&config).unwrap(), ["demo"]);
        assert_eq!(
            prepare_sftp(&config, "demo", &pins).err().unwrap().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn provider_environment_only_keeps_explicit_ssh_agent() {
        let mut command = Command::new("rclone");
        isolate_provider_env(&mut command, &Profile::new());
        assert!(
            command
                .get_envs()
                .any(|(name, value)| name == "SSH_AUTH_SOCK" && value.is_none())
        );
        let mut opted_in = Command::new("rclone");
        let profile = Profile::from([("key_use_agent".to_owned(), "true".to_owned())]);
        isolate_provider_env(&mut opted_in, &profile);
        assert!(!opted_in.get_envs().any(|(name, _)| name == "SSH_AUTH_SOCK"));
    }

    #[cfg(unix)]
    #[test]
    fn provider_response_is_bounded_by_time_and_size() {
        let mut slow = Command::new("sleep");
        slow.arg("5");
        assert_eq!(
            run(slow, Duration::from_millis(100)).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );

        let mut large = Command::new("head");
        large.args(["-c", &(OUTPUT_LIMIT + 1).to_string(), "/dev/zero"]);
        assert_eq!(
            run(large, Duration::from_secs(5)).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}

#[cfg(test)]
mod direct_agent_review_tests {
    use super::*;

    #[test]
    fn direct_agent_requires_an_unambiguous_endpoint() {
        for host in [
            "example.invalid",
            "NAS",
            "xn--mgbh0fb.example.",
            "192.0.2.7",
            "2001:0DB8::1",
        ] {
            assert_eq!(direct_host(host).unwrap(), host);
        }
        assert_eq!(direct_host("[2001:0DB8::1]").unwrap(), "2001:0DB8::1");
        for host in [
            "",
            ".",
            "-nas.test",
            "nas-.test",
            "nas..test",
            "nas.test..",
            "nas.test:2222",
            "ssh://nas.test",
            "alice@nas.test",
            "nas_test",
            "  nas.test",
            "[nas.test]",
            "[2001:db8::1]:22",
            "::1%eth0",
            "192.0.2.256",
            "192.000.2.7",
            "127.1",
            "2130706433",
            "0x7f.0.0.1",
            "0x7f000001",
        ] {
            assert!(direct_host(host).is_err(), "accepted {host}");
        }
        assert!(direct_host(&format!("{}.test", "a".repeat(64))).is_err());
        assert!(direct_host(&"a".repeat(63)).is_ok());
    }

    #[test]
    fn direct_endpoint_reports_the_field_without_opening_pins_or_contacting_a_host() {
        use DirectEndpointField::*;
        assert_eq!(
            validate_direct_endpoint("ssh://example.invalid", "alice", 22),
            Err(Host)
        );
        assert_eq!(
            validate_direct_endpoint("example.invalid", "a b", 22),
            Err(User)
        );
        assert_eq!(
            validate_direct_endpoint("example.invalid", "alice", 0),
            Err(Port)
        );
        assert_eq!(
            validate_direct_endpoint("[2001:0DB8::1]", "alice", 2222),
            Ok("2001:0DB8::1")
        );
    }

    #[test]
    fn direct_agent_review_checks_fields_and_uses_an_immutable_pin_snapshot() {
        let d = tempfile::tempdir().unwrap();
        let pins = d.path().join("known_hosts");
        fs::write(&pins, b"synthetic pin bytes").unwrap();
        let reviewed = prepare_sftp_agent("example.invalid", "alice", 2222, &pins).unwrap();
        assert_eq!(reviewed.host(), "example.invalid");
        assert_eq!(reviewed.user(), "alice");
        assert_eq!(reviewed.port(), 2222);
        assert_eq!(reviewed.profile["key_use_agent"], "true");
        let raw = prepare_sftp_agent("2001:db8::1", "alice", 2222, &pins).unwrap();
        let bracketed = prepare_sftp_agent("[2001:db8::1]", "alice", 2222, &pins).unwrap();
        assert_eq!(raw.review_fingerprint(), bracketed.review_fingerprint());
        assert!(!reviewed.profile.contains_key("pass"));
        let fingerprint = reviewed.review_fingerprint();
        fs::write(&pins, b"replacement pin bytes").unwrap();
        assert_eq!(reviewed.review_fingerprint(), fingerprint);
        assert_ne!(
            prepare_sftp_agent("example.invalid", "alice", 2222, &pins)
                .unwrap()
                .review_fingerprint(),
            fingerprint
        );
        assert!(prepare_sftp_agent("https://example.invalid", "alice", 22, &pins).is_err());
        assert!(prepare_sftp_agent("example.invalid", "alice\npass=x", 22, &pins).is_err());
        assert!(prepare_sftp_agent("example.invalid", "alice", 0, &pins).is_err());
        fs::write(&pins, b"").unwrap();
        assert!(prepare_sftp_agent("example.invalid", "alice", 22, &pins).is_err());
    }
}
