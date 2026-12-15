//! One explicit read-only SFTP request at a time. The reviewed snapshot, not a
//! mutable file path, is the authority for a connection and its host keys.
use crate::{
    search_input::SearchInput,
    workspace::{Page, Workspace},
};
use gpui::{AppContext, Context, Entity, PathPromptOptions, Window};
use pira_core::remote::{self, PreparedSftp};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

pub const PAGE_SIZE: usize = 8;
const MAX_ITEMS: usize = 4096;
type Outcome<T> = Result<T, &'static str>;

#[derive(Clone, Copy, PartialEq)]
pub enum LocalFile {
    Config,
    Pins,
}

fn check_local(path: &Path, kind: LocalFile) -> Outcome<()> {
    let meta = fs::symlink_metadata(path).map_err(|_| "The selected file is unavailable.")?;
    if !meta.is_file() {
        return Err("Select a regular file, not a link or folder.");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        match kind {
            LocalFile::Config if mode & 0o077 != 0 => {
                return Err("Choose a private rclone config, accessible only to its owner.");
            }
            LocalFile::Pins if mode & 0o022 != 0 => {
                return Err("Choose a known_hosts file that others cannot modify.");
            }
            _ => {}
        }
    }
    #[cfg(not(unix))]
    let _ = kind;
    Ok(())
}

fn folder_allowed(path: &str) -> bool {
    path.len() <= 4096
        && path.starts_with('/')
        && (path == "/" || path[1..].split('/').all(valid_name))
}

fn valid_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.contains(['/', '\\'])
        && !name.chars().any(|ch| ch.is_control()
            || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

pub struct Item {
    pub name: String,
    pub directory: bool,
    pub bytes: Option<u64>,
}

impl Item {
    pub fn child(&self, base: &str) -> Option<String> {
        if !self.directory || !valid_name(&self.name) {
            return None;
        }
        let path = format!("{}/{}", base.trim_end_matches('/'), self.name);
        folder_allowed(&path).then_some(path)
    }
}

fn listing(value: Value) -> Outcome<Vec<Item>> {
    const INVALID: &str = "Unexpected directory response. No entries are shown.";
    let rows = value.as_array().ok_or(INVALID)?;
    if rows.len() > MAX_ITEMS {
        return Err("More than 4,096 entries. Choose a smaller folder.");
    }
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let name = row["Name"].as_str().ok_or(INVALID)?;
        if name.is_empty() || name.len() > 4096 || row["Path"].as_str() != Some(name) {
            return Err(INVALID);
        }
        items.push(Item {
            name: name.to_owned(),
            directory: row["IsDir"].as_bool().ok_or(INVALID)?,
            bytes: row["Size"].as_u64(),
        });
    }
    items.sort_unstable_by(|a, b| b.directory.cmp(&a.directory).then(a.name.cmp(&b.name)));
    Ok(items)
}

fn browse_error(error: io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::TimedOut => "The listing timed out. Check the server and try again.",
        io::ErrorKind::NotFound => {
            "Could not start rclone. Check that it is installed and on PATH."
        }
        io::ErrorKind::InvalidData => "The response was invalid or exceeded the 8 MiB limit.",
        _ => {
            "Listing failed. Check the verified host key, credentials and folder. No key was accepted automatically."
        }
    }
}

pub struct Selection {
    pub profile: String,
    pub connection: Arc<PreparedSftp>,
    pub folder: String,
    pub items: Option<Vec<Item>>,
}

pub struct RemoteBrowser {
    pub config: Option<PathBuf>,
    pub pins: Option<PathBuf>,
    pub input: Entity<SearchInput>,
    pub profiles: Vec<String>,
    pub page: usize,
    pub selection: Option<Selection>,
    pub busy: Option<&'static str>,
    pub notice: Option<&'static str>,
    discard: bool,
}

impl RemoteBrowser {
    pub fn new(dark: bool, cx: &mut Context<Workspace>) -> Self {
        Self {
            config: None,
            pins: None,
            input: cx
                .new(|cx| SearchInput::with_placeholder(dark, "Absolute folder (default: /)", cx)),
            profiles: Vec::new(),
            page: 0,
            selection: None,
            busy: None,
            notice: None,
            discard: false,
        }
    }

    pub fn change_profile(&mut self) {
        self.page = 0;
        self.selection = None;
        self.notice = None;
    }

    pub fn leave(&mut self, window: &Window, cx: &mut Context<Workspace>) {
        self.change_profile();
        self.profiles.clear();
        self.input.update(cx, |input, cx| input.reset(window, cx));
        // A launched provider may finish after navigation. Do not resurrect its
        // credentials or listing, even if Remote is opened again meanwhile.
        self.discard = true;
    }
}

impl Workspace {
    fn remote_ready(&self) -> bool {
        self.page == Page::Remote && !self.picker_open && self.remote.busy.is_none()
    }

    pub fn choose_remote_file(&mut self, kind: LocalFile, cx: &mut Context<Self>) {
        if !self.remote_ready() || self.remote.selection.is_some() {
            return;
        }
        self.picker_open = true;
        self.remote.discard = false;
        cx.notify();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                match kind {
                    LocalFile::Config => "Choose a private rclone config",
                    LocalFile::Pins => "Choose a verified known_hosts file",
                }
                .into(),
            ),
        });
        cx.spawn(async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update(cx, |this, cx| {
                this.picker_open = false;
                cx.notify();
                if this.remote.discard || this.page != Page::Remote {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.remote.change_profile();
                            this.remote.profiles.clear();
                            match kind {
                                LocalFile::Config => this.remote.config = Some(path),
                                LocalFile::Pins => this.remote.pins = Some(path),
                            }
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        this.remote.notice = Some(
                            "File picker unavailable. Start Pira with --remote CONFIG KNOWN_HOSTS.",
                        )
                    }
                }
            });
        })
        .detach();
    }

    fn run_remote<T: Send + 'static>(
        &mut self,
        message: &'static str,
        work: impl FnOnce() -> Outcome<T> + Send + 'static,
        apply: impl FnOnce(&mut RemoteBrowser, T) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.remote.busy = Some(message);
        self.remote.discard = false;
        self.remote.notice = None;
        cx.notify();
        let job = cx.background_spawn(async move { work() });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |this, cx| {
                let state = &mut this.remote;
                state.busy = None;
                if !state.discard && this.page == Page::Remote {
                    match result {
                        Ok(value) => apply(state, value),
                        Err(notice) => state.notice = Some(notice),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn list_remote_profiles(&mut self, cx: &mut Context<Self>) {
        if !self.remote_ready() || self.remote.selection.is_some() {
            return;
        }
        let Some(config) = self.remote.config.clone() else {
            return;
        };
        self.remote.profiles.clear();
        self.remote.page = 0;
        self.run_remote(
            "Reading local SFTP profiles…",
            move || {
                check_local(&config, LocalFile::Config)?;
                let profiles = remote::list_sftp(&config)
                    .map_err(|_| "Could not read a plain, supported rclone configuration.")?;
                if profiles.is_empty() {
                    return Err("No supported direct SFTP profiles were found.");
                }
                Ok(profiles)
            },
            |state, profiles| state.profiles = profiles,
            cx,
        );
    }

    pub fn review_remote(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.remote_ready() || self.remote.selection.is_some() {
            return;
        }
        let (Some(config), Some(pins), Some(profile)) = (
            self.remote.config.clone(),
            self.remote.pins.clone(),
            self.remote.profiles.get(index).cloned(),
        ) else {
            return;
        };
        let path = self.remote.input.read(cx).query();
        let folder = if path.is_empty() { "/" } else { path }.to_owned();
        if !folder_allowed(&folder) {
            self.remote.notice = Some(
                "Enter / or an absolute folder without empty, . or .. components, backslashes or control characters.",
            );
            cx.notify();
            return;
        }
        self.run_remote(
            "Reviewing local profile and host keys…",
            move || {
                check_local(&config, LocalFile::Config)?;
                check_local(&pins, LocalFile::Pins)?;
                let connection = remote::prepare_sftp(&config, &profile, &pins)
                    .map_err(|_| "Cannot prepare this profile. Check the configuration, identity and verified known_hosts file.")?;
                Ok(Selection { profile, connection: Arc::new(connection), folder, items: None })
            },
            |state, review| {
                state.page = 0;
                state.selection = Some(review);
            },
            cx,
        );
    }

    pub fn browse_remote(&mut self, direction: Browse, cx: &mut Context<Self>) {
        if !self.remote_ready() {
            return;
        }
        let Some(review) = &mut self.remote.selection else {
            return;
        };
        let folder = match direction {
            Browse::Current => review.folder.clone(),
            Browse::Parent if review.items.is_some() && review.folder != "/" => {
                let (parent, _) = review
                    .folder
                    .rsplit_once('/')
                    .expect("reviewed absolute folder");
                if parent.is_empty() {
                    "/".to_owned()
                } else {
                    parent.to_owned()
                }
            }
            Browse::Child(index) => {
                let Some(path) = review
                    .items
                    .as_ref()
                    .and_then(|items| items.get(index))
                    .and_then(|item| item.child(&review.folder))
                else {
                    return;
                };
                path
            }
            _ => return,
        };
        let connection = review.connection.clone();
        review.folder.clone_from(&folder);
        review.items = None;
        self.remote.page = 0;
        self.run_remote(
            "Requesting one directory from the reviewed host…",
            move || listing(connection.browse(&folder).map_err(browse_error)?),
            |state, items| {
                if let Some(review) = state.selection.as_mut() {
                    review.items = Some(items);
                }
            },
            cx,
        );
    }
}

pub enum Browse {
    Current,
    Parent,
    Child(usize),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn navigation_uses_only_exact_single_folder_components() {
        for path in ["/", "/home", "/متن (2026)/داده"] {
            assert!(folder_allowed(path), "{path}");
        }
        for path in [
            "relative",
            "//",
            "/../",
            "/.",
            "/dir//a",
            "/a\\b",
            "/\n",
            "/a\u{202e}b",
        ] {
            assert!(!folder_allowed(path), "{path}");
        }
        let entries = listing(json!([
            {"Name":"a.txt","Path":"a.txt","IsDir":false,"Size":42},
            {"Name":"ب","Path":"ب","IsDir":true,"Size":-1},
            {"Name":"..","Path":"..","IsDir":true}
        ]))
        .unwrap();
        assert_eq!(entries[0].child("/"), None);
        assert_eq!(entries[1].child("/").as_deref(), Some("/ب"));
        assert_eq!(entries[1].child("/data").as_deref(), Some("/data/ب"));
        assert!(
            entries[1]
                .child(&format!("/{}", "a".repeat(4094)))
                .is_none()
        );
        assert_eq!(entries[2].child("/"), None);
        assert_eq!(entries[2].bytes, Some(42));
    }

    #[test]
    fn malformed_or_large_inventory_is_not_shown_as_an_empty_directory() {
        assert!(listing(json!([])).unwrap().is_empty());
        assert!(listing(json!(null)).is_err());
        assert!(listing(json!([{"Name":"foo","IsDir":true,"Path":"bar"}])).is_err());
        assert!(
            listing(Value::Array(vec![Value::Null; MAX_ITEMS + 1]))
                .err()
                .unwrap()
                .contains("4,096")
        );
    }

    #[test]
    fn provider_messages_are_not_echoed() {
        for kind in [
            io::ErrorKind::Other,
            io::ErrorKind::NotFound,
            io::ErrorKind::TimedOut,
            io::ErrorKind::InvalidData,
        ] {
            assert!(!browse_error(io::Error::new(kind, "private hostname")).contains("private"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn private_config_and_host_key_integrity_are_checked_locally() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("test");
        fs::write(&path, "fixture").unwrap();
        for (mode, config_ok, pins_ok) in [
            (0o600, true, true),
            (0o644, false, true),
            (0o664, false, false),
        ] {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(check_local(&path, LocalFile::Config).is_ok(), config_ok);
            assert_eq!(check_local(&path, LocalFile::Pins).is_ok(), pins_ok);
        }
        let link = tmp.path().join("link");
        symlink(&path, &link).unwrap();
        assert!(check_local(&link, LocalFile::Pins).is_err());
    }
}
