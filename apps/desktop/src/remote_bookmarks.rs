//! Local-only bookmarks. Never copy credentials, config contents, or host-key bytes.
use crate::remote_browser::{folder_allowed, valid_name};
use serde::{Deserialize, Serialize};
use std::{
    fmt::Write as _,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const RECORD_LIMIT: usize = 24 * 1024;
const MAX_BOOKMARKS: usize = 32;

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DirectServer {
    pub host: String,
    pub user: String,
    pub port: u16,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Bookmark {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<PathBuf>,
    pub pins: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<DirectServer>,
    pub root: String,
    pub trust: String,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid local bookmark")
}

fn filename(label: &str) -> io::Result<String> {
    if label.trim() != label || label.len() > 64 || !valid_name(label) {
        return Err(invalid());
    }
    let mut key = String::new();
    for byte in label.to_lowercase().bytes() {
        write!(&mut key, "{byte:02x}").expect("write to string");
    }
    if key.len() > 192 {
        return Err(invalid());
    }
    key.push_str(".json");
    Ok(key)
}

impl Bookmark {
    fn validate(&self) -> io::Result<String> {
        let filename = filename(&self.label)?;
        let valid_local = |path: &Path| {
            path.is_absolute()
                && path
                    .to_str()
                    .is_some_and(|path| path.len() <= 4096 && !path.chars().any(char::is_control))
        };
        let valid_endpoint = match (&self.config, &self.profile, &self.server) {
            (Some(config), Some(profile), None) => {
                valid_local(config)
                    && !profile.is_empty()
                    && profile.len() <= 128
                    && profile
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            }
            (None, None, Some(server)) => {
                server.port != 0
                    && !server.host.is_empty()
                    && server.host.len() <= 253
                    && server
                        .host
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b".-:".contains(&c))
                    && !server.user.is_empty()
                    && server.user.len() <= 128
                    && server
                        .user
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-@".contains(&c))
            }
            _ => false,
        };
        if !valid_endpoint
            || !valid_local(&self.pins)
            || !folder_allowed(&self.root)
            || self.trust.len() != 64
            || !self.trust.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err(invalid());
        }
        Ok(filename)
    }
}

fn directory() -> io::Result<PathBuf> {
    Ok(dirs::config_dir()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No user config folder"))?
        .join("pira")
        .join("remote-bookmarks"))
}

fn private(path: &Path, dir: bool) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if if dir { !meta.is_dir() } else { !meta.is_file() } {
        return Err(invalid());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Bookmark storage must be private",
            ));
        }
    }
    Ok(())
}

fn ensure_directory(path: &Path) -> io::Result<()> {
    let parent = path.parent().ok_or_else(invalid)?;
    fs::create_dir_all(parent)?;
    if !fs::symlink_metadata(parent)?.is_dir() {
        return Err(invalid());
    }
    #[cfg(unix)]
    let created = {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    };
    #[cfg(not(unix))]
    let created = fs::create_dir(path);
    match created {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    private(path, true)
}

fn read_record(path: &Path) -> io::Result<Bookmark> {
    private(path, false)?;
    let mut bytes = Vec::new();
    File::open(path)?
        .take(RECORD_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > RECORD_LIMIT {
        return Err(invalid());
    }
    let bookmark: Bookmark = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if path.file_name().and_then(|n| n.to_str()) != Some(&bookmark.validate()?) {
        return Err(invalid());
    }
    Ok(bookmark)
}

fn read_dir(path: &Path) -> io::Result<Vec<Bookmark>> {
    let no_directory = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
    if let Some(parent) = path.parent() {
        match fs::symlink_metadata(parent) {
            Ok(meta) if !meta.is_dir() => return Err(invalid()),
            Ok(_) => {}
            Err(error) if no_directory(&error) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        }
    }
    match private(path, true) {
        Ok(()) => {}
        Err(error) if no_directory(&error) => return Ok(Vec::new()),
        Err(error) => return Err(error),
    }
    let mut bookmarks = Vec::new();
    for (index, entry) in fs::read_dir(path)?.enumerate() {
        if index >= 4 * MAX_BOOKMARKS {
            return Err(invalid());
        }
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            bookmarks.push(read_record(&path)?);
            if bookmarks.len() >= 4 * MAX_BOOKMARKS {
                return Err(invalid());
            }
        }
    }
    bookmarks.sort_by_cached_key(|item| item.label.to_lowercase());
    Ok(bookmarks)
}

fn save_to(path: &Path, bookmark: &Bookmark) -> io::Result<()> {
    let name = bookmark.validate()?;
    let payload = serde_json::to_vec(bookmark).map_err(|_| invalid())?;
    if payload.len() > RECORD_LIMIT {
        return Err(invalid());
    }
    ensure_directory(path)?;
    if read_dir(path)?.len() >= MAX_BOOKMARKS {
        return Err(io::Error::other("Too many saved bookmarks"));
    }
    let mut temporary = tempfile::NamedTempFile::new_in(path)?;
    temporary.write_all(&payload)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(path.join(name))
        .map_err(|error| error.error)?;
    Ok(())
}

fn remove_from(path: &Path, bookmark: &Bookmark) -> io::Result<()> {
    if !fs::symlink_metadata(path.parent().ok_or_else(invalid)?)?.is_dir() {
        return Err(invalid());
    }
    private(path, true)?;
    let record = path.join(bookmark.validate()?);
    let current = read_record(&record)?;
    if &current != bookmark {
        return Err(io::Error::other(
            "Bookmark changed. Reload before removing.",
        ));
    }
    fs::remove_file(record)
}

pub fn list() -> io::Result<Vec<Bookmark>> {
    read_dir(&directory()?)
}

pub fn save(bookmark: &Bookmark) -> io::Result<()> {
    save_to(&directory()?, bookmark)
}

pub fn remove(bookmark: &Bookmark) -> io::Result<()> {
    remove_from(&directory()?, bookmark)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(root: &Path) -> Bookmark {
        Bookmark {
            label: "Work مسیر".into(),
            config: Some(root.join("rclone.conf")),
            pins: root.join("known_hosts"),
            profile: Some("example".into()),
            server: None,
            root: "/reports/امروز".into(),
            trust: "a".repeat(64),
        }
    }

    #[test]
    fn round_trip_does_not_read_or_embed_sources_and_never_overwrites_labels() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("pira/remote-bookmarks");
        let mut item = sample(temp.path());
        assert!(read_dir(&store).unwrap().is_empty());
        assert!(!store.exists());
        fs::write(item.config.as_ref().unwrap(), b"secret-synthetic-password").unwrap();
        fs::write(&item.pins, b"fixture-known-hosts-bytes").unwrap();
        save_to(&store, &item).unwrap();
        let data = fs::read_to_string(store.join(filename(&item.label).unwrap())).unwrap();
        assert!(!data.contains("secret-synthetic-password"));
        assert!(!data.contains("fixture-known-hosts-bytes"));
        let saved = read_dir(&store).unwrap().pop().unwrap();
        assert_eq!(saved.label, item.label);
        assert_eq!(saved.config, item.config);
        assert_eq!(saved.pins, item.pins);
        assert_eq!(saved.root, item.root);
        item.label = item.label.to_lowercase();
        item.root = "/other".into();
        assert_eq!(
            save_to(&store, &item).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(remove_from(&store, &item).is_err());
        remove_from(&store, &saved).unwrap();
        assert!(read_dir(&store).unwrap().is_empty());
        assert_eq!(
            fs::read(item.config.as_ref().unwrap()).unwrap(),
            b"secret-synthetic-password"
        );
        assert_eq!(fs::read(&item.pins).unwrap(), b"fixture-known-hosts-bytes");
    }

    #[test]
    fn direct_server_bookmark_is_local_only_and_unambiguous() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("pira/remote-bookmarks");
        let mut item = sample(temp.path());
        item.config = None;
        item.profile = None;
        item.server = Some(DirectServer {
            host: "2001:db8::7".into(),
            user: "reader".into(),
            port: 2222,
        });
        fs::write(&item.pins, b"fixture-public-key").unwrap();
        save_to(&store, &item).unwrap();
        let data = fs::read_to_string(store.join(filename(&item.label).unwrap())).unwrap();
        assert!(!data.contains("fixture-public-key"));
        assert!(!data.contains("config"));
        assert!(!data.contains("profile"));
        assert!(read_dir(&store).unwrap() == [item.clone()]);
        let mut changed = item.clone();
        changed.server.as_mut().unwrap().port = 22;
        assert!(remove_from(&store, &changed).is_err());
        changed.config = Some(temp.path().join("unexpected.conf"));
        assert!(changed.validate().is_err());
        remove_from(&store, &item).unwrap();
        assert!(read_dir(&store).unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn protects_private_files_and_refuses_links_or_wider_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("pira/remote-bookmarks");
        let item = sample(temp.path());
        save_to(&store, &item).unwrap();
        let record = store.join(filename(&item.label).unwrap());
        assert_eq!(
            fs::metadata(&store).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&record).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::set_permissions(&record, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            read_dir(&store).err().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
        fs::remove_file(&record).unwrap();
        let outside = temp.path().join("outside.json");
        fs::write(&outside, b"unchanged").unwrap();
        symlink(&outside, &record).unwrap();
        assert!(remove_from(&store, &item).is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"unchanged");
        let linked_store = store.with_file_name("linked");
        symlink(&store, &linked_store).unwrap();
        assert!(save_to(&linked_store, &item).is_err());
    }
}
