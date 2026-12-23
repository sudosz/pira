//! One explicit read-only SFTP request at a time. The reviewed snapshot, not a
//! mutable file path, is the authority for a connection and its host keys.
use crate::{
    remote_bookmarks::{self, Bookmark, DirectServer},
    search_input::SearchInput,
    workspace::{Page, Workspace},
};
use gpui::{AppContext, Context, Entity, FocusHandle, Focusable, PathPromptOptions, Window};
use pira_core::remote::{self, DirectEndpointField, PreparedSftp};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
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
    DirectPins,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Setup {
    Direct,
    Import,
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
            LocalFile::Pins | LocalFile::DirectPins if mode & 0o022 != 0 => {
                return Err("Choose a known_hosts file that others cannot modify.");
            }
            _ => {}
        }
    }
    #[cfg(not(unix))]
    let _ = kind;
    Ok(())
}

pub(super) fn folder_allowed(path: &str) -> bool {
    path.len() <= 4096
        && path.starts_with('/')
        && (path == "/" || path[1..].split('/').all(valid_name))
}

pub(super) fn valid_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.contains(['/', '\\'])
        && !name.chars().any(|ch| ch.is_control()
            || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

pub struct Item {
    pub name: String,
    search_key: String,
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

/// A read-only aggregate of the already loaded listing. Names are lexical
/// category hints, not content or evidence that a remote file is safe to remove.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LoadedTotals {
    pub files: usize,
    pub unknown: usize,
    pub known_bytes: Option<u64>,
}

impl LoadedTotals {
    fn add(&mut self, size: Option<u64>) {
        if self.files == 0 {
            self.known_bytes = Some(0);
        }
        self.files += 1;
        match size {
            Some(bytes) => {
                self.known_bytes = self.known_bytes.and_then(|sum| sum.checked_add(bytes))
            }
            None => self.unknown += 1,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LoadedSummary {
    pub folders: usize,
    pub excluded: usize,
    pub totals: LoadedTotals,
    pub categories: BTreeMap<pira_core::classify::Category, LoadedTotals>,
}

pub(crate) fn loaded_summary(items: &[Item]) -> LoadedSummary {
    let mut names = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    for item in items {
        if !names.insert(&item.name) {
            duplicates.insert(&item.name);
        }
    }
    let mut out = LoadedSummary::default();
    for item in items {
        if !valid_name(&item.name) || duplicates.contains(&item.name) {
            out.excluded += 1;
        } else if item.directory {
            out.folders += 1;
        } else {
            out.totals.add(item.bytes);
            out.categories
                .entry(pira_core::classify::classify(Path::new(&item.name)))
                .or_default()
                .add(item.bytes);
        }
    }
    out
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
            search_key: remote_search_key(name),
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

fn in_scope(root: &str, path: &str) -> bool {
    folder_allowed(root)
        && folder_allowed(path)
        && (root == "/"
            || path == root
            || path
                .strip_prefix(root)
                .is_some_and(|suffix| suffix.starts_with('/')))
}

pub struct Selection {
    pub profile: String,
    pub bookmark_label: Option<String>,
    pub root: String,
    config: Option<PathBuf>,
    pins: PathBuf,
    pub connection: Arc<PreparedSftp>,
    pub folder: String,
    pub items: Option<Vec<Item>>,
    history: NavigationHistory,
}

const HISTORY_LIMIT: usize = 32;

#[derive(Default)]
struct NavigationHistory {
    back: VecDeque<String>,
    forward: VecDeque<String>,
}

impl NavigationHistory {
    fn push(stack: &mut VecDeque<String>, folder: String) {
        if stack.len() == HISTORY_LIMIT {
            stack.pop_front();
        }
        stack.push_back(folder);
    }

    fn destination(&self, direction: Browse) -> Option<&str> {
        match direction {
            Browse::Back => self.back.back().map(String::as_str),
            Browse::Forward => self.forward.back().map(String::as_str),
            _ => None,
        }
    }

    fn accept(&mut self, direction: Browse, previous: String) {
        match direction {
            Browse::Back => {
                self.back.pop_back();
                Self::push(&mut self.forward, previous);
            }
            Browse::Forward => {
                self.forward.pop_back();
                Self::push(&mut self.back, previous);
            }
            Browse::Parent | Browse::Child(_) => {
                Self::push(&mut self.back, previous);
                self.forward.clear();
            }
            Browse::Current => {}
        }
    }
}

impl Selection {
    pub fn imported(&self) -> bool {
        self.config.is_some()
    }

    pub fn can_go_back(&self) -> bool {
        self.history
            .destination(Browse::Back)
            .is_some_and(|path| in_scope(&self.root, path))
    }

    pub fn can_go_forward(&self) -> bool {
        self.history
            .destination(Browse::Forward)
            .is_some_and(|path| in_scope(&self.root, path))
    }

    pub fn can_go_up(&self) -> bool {
        self.items.is_some() && self.folder != self.root && in_scope(&self.root, &self.folder)
    }
}

fn prepare_selection(
    config: PathBuf,
    pins: PathBuf,
    profile: String,
    root: String,
    saved: Option<Bookmark>,
) -> Outcome<Selection> {
    check_local(&config, LocalFile::Config)?;
    check_local(&pins, LocalFile::Pins)?;
    let config =
        std::path::absolute(config).map_err(|_| "Could not resolve the chosen config path.")?;
    let pins =
        std::path::absolute(pins).map_err(|_| "Could not resolve the chosen host keys path.")?;
    let connection = remote::prepare_sftp(&config, &profile, &pins)
        .map_err(|_| "Cannot prepare this profile. Check the configuration, identity and verified known_hosts file.")?;
    if saved
        .as_ref()
        .is_some_and(|saved| saved.trust != connection.review_fingerprint())
    {
        return Err(
            "This bookmark's host, login or verified keys changed. Verify them independently, then review and save a new bookmark.",
        );
    }
    Ok(Selection {
        profile,
        config: Some(config),
        pins,
        folder: root.clone(),
        root,
        bookmark_label: saved.map(|bookmark| bookmark.label),
        connection: Arc::new(connection),
        items: None,
        history: NavigationHistory::default(),
    })
}

fn direct_field_message(field: DirectEndpointField) -> &'static str {
    match field {
        DirectEndpointField::Host => {
            "Enter a hostname or IP address without ssh://, a username or a port."
        }
        DirectEndpointField::User => {
            "Enter an SSH username using letters, numbers, dots, underscores, hyphens or @."
        }
        DirectEndpointField::Port => "Enter a port between 1 and 65535.",
    }
}

fn prepare_direct_selection(
    server: DirectServer,
    pins: PathBuf,
    root: String,
    saved: Option<Bookmark>,
) -> Outcome<Selection> {
    remote::validate_direct_endpoint(&server.host, &server.user, server.port)
        .map_err(direct_field_message)?;
    check_local(&pins, LocalFile::DirectPins)?;
    let pins =
        std::path::absolute(pins).map_err(|_| "Could not resolve the chosen host keys path.")?;
    let connection = remote::prepare_sftp_agent(&server.host, &server.user, server.port, &pins)
        .map_err(|_| "Could not review the selected host keys. Choose a readable, nonempty known_hosts file no larger than 1 MiB.")?;
    if saved
        .as_ref()
        .is_some_and(|item| item.trust != connection.review_fingerprint())
    {
        return Err(
            "This bookmark’s server, login or verified keys changed. Verify them independently before saving a new bookmark.",
        );
    }
    Ok(Selection {
        profile: "SSH / SFTP".into(),
        bookmark_label: saved.map(|item| item.label),
        folder: root.clone(),
        root,
        config: None,
        pins,
        connection: Arc::new(connection),
        items: None,
        history: NavigationHistory::default(),
    })
}

// Match Arabic keyboard variants only in search keys. Equivalence does not
// merge rows or alter the names passed to the provider.
fn remote_search_key(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|ch| match ch {
            'ي' => 'ی',
            'ك' => 'ک',
            ch => ch,
        })
        .collect()
}

/// A filter applies only to the already-loaded listing. Keep source indices
/// so row actions never open an unrelated hidden entry.
#[derive(Default)]
struct ListingFilter {
    query: String,
    matches: Vec<usize>,
}

impl ListingFilter {
    fn set_query(&mut self, query: &str, items: &[Item]) -> bool {
        let query = remote_search_key(query.trim());
        if query == self.query {
            return false;
        }
        self.query = query;
        self.refresh(items);
        true
    }

    fn refresh(&mut self, items: &[Item]) {
        self.matches.clear();
        if self.active() {
            self.matches
                .extend(items.iter().enumerate().filter_map(|(index, item)| {
                    item.search_key.contains(&self.query).then_some(index)
                }));
        }
    }

    fn active(&self) -> bool {
        !self.query.is_empty()
    }

    fn count(&self, items: &[Item]) -> usize {
        if self.active() {
            self.matches.len()
        } else {
            items.len()
        }
    }

    fn clamp_page(&self, page: usize, items: &[Item]) -> usize {
        page.min(self.count(items).div_ceil(PAGE_SIZE).max(1) - 1)
    }

    fn source_index(&self, position: usize) -> usize {
        if self.active() {
            self.matches[position]
        } else {
            position
        }
    }
}

pub struct RemoteBrowser {
    pub setup: Option<Setup>,
    pub server_advanced: bool,
    pub add_server_focus: FocusHandle,
    pub import_focus: FocusHandle,
    pub advanced_focus: FocusHandle,
    pub keys_focus: FocusHandle,
    pub cancel_server_focus: FocusHandle,
    pub review_server_focus: FocusHandle,
    pub server_host: Entity<SearchInput>,
    pub server_user: Entity<SearchInput>,
    pub server_port: Entity<SearchInput>,
    pub server_pins: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub pins: Option<PathBuf>,
    pub input: Entity<SearchInput>,
    pub bookmark_name: Entity<SearchInput>,
    pub listing_query: Entity<SearchInput>,
    listing_filter: ListingFilter,
    pub bookmarks: Option<Vec<Bookmark>>,
    pub remove_bookmark: Option<usize>,
    pub profiles: Vec<String>,
    pub page: usize,
    pub summary_open: bool,
    pub selection: Option<Selection>,
    pub busy: Option<&'static str>,
    pub notice: Option<&'static str>,
    discard: bool,
}

impl RemoteBrowser {
    pub fn new(dark: bool, cx: &mut Context<Workspace>) -> Self {
        let listing_query = cx.new(|cx| {
            SearchInput::with_placeholder(dark, "Filter this folder…", cx)
                .with_accessible_name("Filter loaded remote entries")
        });
        cx.observe(&listing_query, |this, field, cx| {
            let Some(items) = this
                .remote
                .selection
                .as_ref()
                .and_then(|selection| selection.items.as_ref())
            else {
                return;
            };
            if this
                .remote
                .listing_filter
                .set_query(field.read(cx).query(), items)
            {
                this.remote.page = 0;
                cx.notify();
            }
        })
        .detach();
        Self {
            setup: None,
            server_advanced: false,
            add_server_focus: cx.focus_handle(),
            import_focus: cx.focus_handle(),
            advanced_focus: cx.focus_handle(),
            keys_focus: cx.focus_handle(),
            cancel_server_focus: cx.focus_handle(),
            review_server_focus: cx.focus_handle(),
            server_host: cx.new(|cx| {
                SearchInput::with_placeholder(dark, "server.example.com", cx)
                    .with_accessible_name("Hostname or IP")
            }),
            server_user: cx.new(|cx| {
                SearchInput::with_placeholder(dark, "e.g. alex", cx)
                    .with_accessible_name("SSH username")
            }),
            server_port: cx.new(|cx| {
                SearchInput::with_placeholder(dark, "22", cx)
                    .with_accessible_name("Port (optional)")
            }),
            server_pins: None,
            config: None,
            pins: None,
            input: cx.new(|cx| {
                SearchInput::with_placeholder(dark, "Absolute folder (default: /)", cx)
                    .with_accessible_name("Starting folder (optional)")
            }),
            bookmark_name: cx.new(|cx| {
                SearchInput::with_placeholder(dark, "e.g. Studio archive", cx)
                    .with_accessible_name("Bookmark name")
            }),
            listing_query,
            listing_filter: ListingFilter::default(),
            bookmarks: None,
            remove_bookmark: None,
            profiles: Vec::new(),
            page: 0,
            summary_open: false,
            selection: None,
            busy: None,
            notice: None,
            discard: false,
        }
    }

    pub fn has_listing_filter(&self) -> bool {
        self.listing_filter.active()
    }

    pub fn visible_entries(&self, items: &[Item]) -> usize {
        self.listing_filter.count(items)
    }

    pub fn page_entries<'a>(
        &self,
        items: &'a [Item],
    ) -> impl Iterator<Item = (usize, &'a Item)> + use<'_, 'a> {
        let first = self.page * PAGE_SIZE;
        (first..self.visible_entries(items))
            .take(PAGE_SIZE)
            .map(|position| {
                let index = self.listing_filter.source_index(position);
                (index, &items[index])
            })
    }

    pub fn clear_listing_filter(&mut self, cx: &mut Context<Workspace>) {
        self.listing_filter = ListingFilter::default();
        self.page = 0;
        self.listing_query.update(cx, |input, cx| {
            input.set_exact_line("", cx);
        });
        cx.notify();
    }

    pub fn change_profile(&mut self, cx: &mut Context<Workspace>) {
        self.clear_listing_filter(cx);
        self.selection = None;
        self.summary_open = false;
        self.notice = None;
    }

    pub fn leave(&mut self, window: &Window, cx: &mut Context<Workspace>) {
        self.change_profile(cx);
        self.setup = None;
        self.server_advanced = false;
        self.server_pins = None;
        for input in [&self.server_host, &self.server_user, &self.server_port] {
            input.update(cx, |input, cx| input.reset(window, cx));
        }
        self.profiles.clear();
        self.input.update(cx, |input, cx| input.reset(window, cx));
        self.bookmark_name
            .update(cx, |input, cx| input.reset(window, cx));
        self.bookmarks = None;
        self.remove_bookmark = None;
        // A launched provider may finish after navigation. Do not resurrect its
        // credentials or listing, even if Remote is opened again meanwhile.
        self.discard = true;
    }
}

impl Workspace {
    fn remote_ready(&self) -> bool {
        self.page == Page::Remote && !self.picker_open && self.remote.busy.is_none()
    }

    pub fn add_server_open(&self) -> bool {
        self.page == Page::Remote
            && self.remote.setup == Some(Setup::Direct)
            && self.remote.selection.is_none()
    }

    pub fn close_add_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.add_server_open() && self.remote_ready() {
            self.remote.setup = None;
            self.remote.notice = None;
            window.focus(&self.remote.add_server_focus, cx);
            cx.notify();
        }
    }

    pub fn focus_add_server_control(
        &self,
        previous: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.remote_ready() {
            return;
        }
        let remote = &self.remote;
        let mut controls = vec![
            remote.server_host.read(cx).focus_handle(cx),
            remote.server_user.read(cx).focus_handle(cx),
            remote.advanced_focus.clone(),
        ];
        if remote.server_advanced {
            controls.extend([
                remote.server_port.read(cx).focus_handle(cx),
                remote.input.read(cx).focus_handle(cx),
            ]);
        }
        controls.extend([
            remote.keys_focus.clone(),
            remote.cancel_server_focus.clone(),
            remote.review_server_focus.clone(),
        ]);
        let next = match controls.iter().position(|handle| handle.is_focused(window)) {
            Some(index) if previous => (index + controls.len() - 1) % controls.len(),
            Some(index) => (index + 1) % controls.len(),
            None if previous => controls.len() - 1,
            None => 0,
        };
        window.focus(&controls[next], cx);
    }

    pub fn review_direct_server(&mut self, cx: &mut Context<Self>) {
        if !self.remote_ready()
            || self.remote.selection.is_some()
            || self.remote.setup != Some(Setup::Direct)
        {
            return;
        }
        let host = self.remote.server_host.read(cx).query().trim().to_owned();
        let user = self.remote.server_user.read(cx).query().trim().to_owned();
        let port_text = self.remote.server_port.read(cx).query().trim();
        let port = if port_text.is_empty() {
            Some(22)
        } else {
            port_text.parse::<u16>().ok().filter(|port| *port > 0)
        };
        let Some(port) = port else {
            self.remote.server_advanced = true;
            self.remote.notice = Some("Enter a port between 1 and 65535.");
            cx.notify();
            return;
        };
        let path = self.remote.input.read(cx).query();
        let folder = if path.is_empty() { "/" } else { path }.to_owned();
        if !folder_allowed(&folder) {
            self.remote.server_advanced = true;
            self.remote.notice = Some("Enter a valid absolute starting folder.");
            cx.notify();
            return;
        }
        if let Err(field) = remote::validate_direct_endpoint(&host, &user, port) {
            self.remote.notice = Some(direct_field_message(field));
            cx.notify();
            return;
        }
        let Some(pins) = self.remote.server_pins.clone() else {
            self.remote.notice =
                Some("Choose a known_hosts file containing a host key you verified independently.");
            cx.notify();
            return;
        };
        self.run_remote(
            "Reviewing server details and host keys offline…",
            move || prepare_direct_selection(DirectServer { host, user, port }, pins, folder, None),
            |state, review, _| state.selection = Some(review),
            cx,
        );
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
                    LocalFile::Pins | LocalFile::DirectPins => "Choose a verified known_hosts file",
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
                            this.remote.change_profile(cx);
                            this.remote.profiles.clear();
                            match kind {
                                LocalFile::Config => this.remote.config = Some(path),
                                LocalFile::Pins => this.remote.pins = Some(path),
                                LocalFile::DirectPins => this.remote.server_pins = Some(path),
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
        apply: impl FnOnce(&mut RemoteBrowser, T, &mut Context<Self>) + 'static,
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
                        Ok(value) => apply(state, value, cx),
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
            |state, profiles, _| state.profiles = profiles,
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
            move || prepare_selection(config, pins, profile, folder, None),
            |state, review, _| {
                state.page = 0;
                state.selection = Some(review);
            },
            cx,
        );
    }

    pub fn load_remote_bookmarks(&mut self, cx: &mut Context<Self>) {
        if !self.remote_ready() || self.remote.selection.is_some() || self.add_server_open() {
            return;
        }
        self.remote.remove_bookmark = None;
        self.run_remote(
            "Reading local bookmarks…",
            || remote_bookmarks::list().map_err(|_| "Could not read private local bookmarks."),
            |state, bookmarks, _| state.bookmarks = Some(bookmarks),
            cx,
        );
    }

    pub fn open_remote_bookmark(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.remote_ready() || self.remote.selection.is_some() || self.add_server_open() {
            return;
        }
        let Some(item) = self
            .remote
            .bookmarks
            .as_ref()
            .and_then(|items| items.get(index))
            .cloned()
        else {
            return;
        };
        self.remote.remove_bookmark = None;
        self.run_remote(
            "Reviewing saved connection locally…",
            move || match (
                item.config.clone(),
                item.profile.clone(),
                item.server.clone(),
            ) {
                (Some(config), Some(profile), None) => prepare_selection(
                    config,
                    item.pins.clone(),
                    profile,
                    item.root.clone(),
                    Some(item),
                ),
                (None, None, Some(server)) => prepare_direct_selection(
                    server,
                    item.pins.clone(),
                    item.root.clone(),
                    Some(item),
                ),
                _ => Err("This local bookmark is not a supported server or profile."),
            },
            |state, review, _| {
                state.page = 0;
                state.selection = Some(review);
            },
            cx,
        );
    }

    pub fn save_remote_bookmark(&mut self, cx: &mut Context<Self>) {
        if !self.remote_ready() {
            return;
        }
        let Some(review) = self.remote.selection.as_ref() else {
            return;
        };
        if review.bookmark_label.is_some() || review.items.is_some() {
            return;
        }
        let label = self.remote.bookmark_name.read(cx).query().trim().to_owned();
        let item = Bookmark {
            label,
            config: review.config.clone(),
            pins: review.pins.clone(),
            profile: review.imported().then(|| review.profile.clone()),
            server: (!review.imported()).then(|| DirectServer {
                host: review.connection.host().to_owned(),
                user: review.connection.user().to_owned(),
                port: review.connection.port(),
            }),
            root: review.root.clone(),
            trust: review.connection.review_fingerprint(),
        };
        self.run_remote(
            "Saving local bookmark…",
            move || {
                remote_bookmarks::save(&item).map_err(|error| match error.kind() {
                    io::ErrorKind::AlreadyExists => "That bookmark name is already in use. It was not overwritten.",
                    io::ErrorKind::InvalidData => "Enter a plain bookmark name of up to 64 UTF-8 bytes. The references must be absolute local paths.",
                    _ => "Could not save the bookmark. Check private local storage and the 32-bookmark limit.",
                })?;
                Ok(item.label)
            },
            |state, name, _| {
                if let Some(review) = state.selection.as_mut() {
                    review.bookmark_label = Some(name);
                }
                state.bookmarks = None;
                state.notice = Some("Bookmark saved locally. No connection was started.");
            },
            cx,
        );
    }

    pub fn remove_remote_bookmark(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.remote_ready() || self.remote.selection.is_some() || self.add_server_open() {
            return;
        }
        let Some(bookmark) = self
            .remote
            .bookmarks
            .as_ref()
            .and_then(|items| items.get(index))
            .cloned()
        else {
            return;
        };
        if self.remote.remove_bookmark != Some(index) {
            self.remote.remove_bookmark = Some(index);
            cx.notify();
            return;
        }
        self.remote.remove_bookmark = None;
        self.run_remote(
            "Removing local bookmark…",
            move || {
                remote_bookmarks::remove(&bookmark)
                    .map_err(|_| "Could not remove this bookmark. Reload local bookmarks.")?;
                remote_bookmarks::list()
                    .map_err(|_| "Bookmark removed, but the local list could not reload.")
            },
            |state, bookmarks, _| {
                state.bookmarks = Some(bookmarks);
                state.notice = Some("Bookmark removed. Connection files were not changed.");
            },
            cx,
        );
    }

    pub fn browse_remote(&mut self, direction: Browse, cx: &mut Context<Self>) {
        if !self.remote_ready() {
            return;
        }
        let Some(review) = &self.remote.selection else {
            return;
        };
        let folder = match direction {
            Browse::Current => review.folder.clone(),
            Browse::Back | Browse::Forward => {
                let Some(path) = review.history.destination(direction) else {
                    return;
                };
                path.to_owned()
            }
            Browse::Parent if review.can_go_up() => {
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
        if !in_scope(&review.root, &folder) {
            return;
        }
        let connection = review.connection.clone();
        let requested = folder.clone();
        self.run_remote(
            "Requesting one directory from the reviewed host…",
            move || listing(connection.browse(&requested).map_err(browse_error)?),
            move |state, items, cx| {
                let Some(review) = state.selection.as_mut() else {
                    return;
                };
                let changed_folder = review.folder != folder;
                if changed_folder {
                    let previous = std::mem::replace(&mut review.folder, folder);
                    review.history.accept(direction, previous);
                }
                review.items = Some(items);
                if changed_folder {
                    state.summary_open = false;
                    state.clear_listing_filter(cx);
                } else {
                    let items = review.items.as_deref().unwrap_or_default();
                    state.listing_filter.refresh(items);
                    state.page = state.listing_filter.clamp_page(state.page, items);
                }
            },
            cx,
        );
    }
}

#[derive(Clone, Copy)]
pub enum Browse {
    Current,
    Back,
    Forward,
    Parent,
    Child(usize),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn loaded_remote_summary_counts_only_unambiguous_immediate_reported_files() {
        use pira_core::classify::Category;
        let items = listing(json!([
            {"Name":"folder", "Path":"folder", "IsDir":true, "Size":999},
            {"Name":"گزارش.txt", "Path":"گزارش.txt", "IsDir":false, "Size":12},
            {"Name":"photo.png", "Path":"photo.png", "IsDir":false, "Size":-1},
            {"Name":"empty.zip", "Path":"empty.zip", "IsDir":false, "Size":0},
            {"Name":"bad/name", "Path":"bad/name", "IsDir":false, "Size":9999},
            {"Name":"duplicate.txt", "Path":"duplicate.txt", "IsDir":false, "Size":777},
            {"Name":"duplicate.txt", "Path":"duplicate.txt", "IsDir":true, "Size":0}
        ]))
        .unwrap();
        let out = loaded_summary(&items);
        assert_eq!(out.folders, 1);
        assert_eq!(out.excluded, 3);
        assert_eq!(
            out.totals,
            LoadedTotals {
                files: 3,
                unknown: 1,
                known_bytes: Some(12)
            }
        );
        assert_eq!(
            out.categories[&Category::Image],
            LoadedTotals {
                files: 1,
                unknown: 1,
                known_bytes: Some(0)
            }
        );
        assert_eq!(out.categories[&Category::Document].known_bytes, Some(12));
        let huge = listing(json!([
            {"Name":"a.txt", "Path":"a.txt", "IsDir":false, "Size":u64::MAX},
            {"Name":"b.txt", "Path":"b.txt", "IsDir":false, "Size":1}
        ]))
        .unwrap();
        assert_eq!(loaded_summary(&huge).totals.known_bytes, None);
        assert_eq!(loaded_summary(&[]), LoadedSummary::default());
    }

    #[test]
    fn direct_field_feedback_is_specific_and_does_not_echo_private_input() {
        let host =
            remote::validate_direct_endpoint("ssh://private.invalid", "alice", 22).unwrap_err();
        let user =
            remote::validate_direct_endpoint("example.invalid", "private user", 22).unwrap_err();
        let port = remote::validate_direct_endpoint("example.invalid", "alice", 0).unwrap_err();
        assert!(direct_field_message(host).contains("hostname or IP"));
        assert!(direct_field_message(user).contains("SSH username"));
        assert!(direct_field_message(port).contains("65535"));
        for field in [host, user, port] {
            assert!(!direct_field_message(field).contains("private"));
        }
    }

    #[test]
    fn listing_filter_matches_names_and_preserves_exact_child_indices() {
        let items = listing(json!([
            {"Name":"Alpha","Path":"Alpha","IsDir":true},
            {"Name":"Zürich گزارش","Path":"Zürich گزارش","IsDir":true},
            {"Name":"گزارش.txt","Path":"گزارش.txt","IsDir":false,"Size":13},
            {"Name":"گزارش/invalid","Path":"گزارش/invalid","IsDir":true}
        ]))
        .unwrap();
        let mut filter = ListingFilter::default();
        assert_eq!(filter.count(&items), 4);
        assert!(filter.set_query(" ZÜRICH ", &items));
        assert_eq!(filter.count(&items), 1);
        let index = filter.source_index(0);
        assert_eq!(index, 1);
        assert_eq!(
            items[index].child("/reviewed").as_deref(),
            Some("/reviewed/Zürich گزارش")
        );
        assert!(!filter.set_query("zürich", &items));
        assert!(filter.set_query("گزارش", &items));
        assert_eq!(filter.count(&items), 3);
        assert_eq!(items[filter.source_index(1)].child("/reviewed"), None);
        assert_eq!(items[filter.source_index(2)].bytes, Some(13));
    }

    #[test]
    fn persian_keyboard_variants_match_without_changing_either_server_path() {
        let items = listing(json!([
            {"Name":"Other folder","Path":"Other folder","IsDir":true},
            {"Name":"پكيج","Path":"پكيج","IsDir":true},
            {"Name":"پکیج","Path":"پکیج","IsDir":true}
        ]))
        .unwrap();
        let mut filter = ListingFilter::default();
        assert!(filter.set_query("پکیج", &items));
        assert_eq!(filter.count(&items), 2);
        assert_eq!(filter.source_index(0), 1);
        assert_eq!(filter.source_index(1), 2);
        assert_eq!(
            items[filter.source_index(0)].child("/reviewed").as_deref(),
            Some("/reviewed/پكيج")
        );
        assert_eq!(
            items[filter.source_index(1)].child("/reviewed").as_deref(),
            Some("/reviewed/پکیج")
        );
        assert!(!filter.set_query(" پكيج ", &items));
    }

    #[test]
    fn filtered_refresh_rebuilds_source_indices_and_clamps_pager() {
        let initial = listing(Value::Array(
            (0..13)
                .map(|i| {
                    let name = format!("Archive {i:02}");
                    json!({"Name":name,"Path":name,"IsDir":true})
                })
                .collect(),
        ))
        .unwrap();
        let refreshed = listing(json!([
            {"Name":"Elsewhere","Path":"Elsewhere","IsDir":true},
            {"Name":"New archive","Path":"New archive","IsDir":true}
        ]))
        .unwrap();
        let mut filter = ListingFilter::default();
        assert!(filter.set_query("archive", &initial));
        assert_eq!(filter.clamp_page(1, &initial), 1);
        filter.refresh(&refreshed);
        assert_eq!(filter.clamp_page(1, &refreshed), 0);
        assert_eq!(filter.count(&refreshed), 1);
        assert_eq!(filter.source_index(0), 1);
        filter.refresh(&[]);
        assert_eq!(filter.clamp_page(1, &[]), 0);
        assert_eq!(filter.count(&[]), 0);
        assert!(filter.set_query("  ", &refreshed));
        assert_eq!(filter.count(&refreshed), 2);
        assert_eq!(filter.source_index(0), 0);
    }

    #[test]
    fn history_updates_only_on_acceptance_and_is_bounded() {
        let mut history = NavigationHistory::default();
        for n in 0..40 {
            history.accept(Browse::Child(0), format!("/root/{n}"));
        }
        assert_eq!(history.back.len(), 32);
        assert_eq!(history.back.front().map(String::as_str), Some("/root/8"));
        assert_eq!(history.destination(Browse::Back), Some("/root/39"));
        // Reading the request destination never consumes it when listing fails.
        assert_eq!(history.destination(Browse::Back), Some("/root/39"));
        history.accept(Browse::Back, "/root/40".into());
        assert_eq!(history.destination(Browse::Forward), Some("/root/40"));
        history.accept(Browse::Forward, "/root/39".into());
        assert!(history.destination(Browse::Forward).is_none());
        history.accept(Browse::Back, "/root/40".into());
        history.accept(Browse::Parent, "/root/39".into());
        assert!(history.destination(Browse::Forward).is_none());
    }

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
    fn scope_respects_exact_components_without_parent_traversal() {
        for path in ["/data", "/data/ب", "/data/one/two"] {
            assert!(in_scope("/data", path));
        }
        for path in [
            "/",
            "/data2",
            "/database/child",
            "/data/..",
            "/data/child/../../other",
        ] {
            assert!(!in_scope("/data", path));
        }
        assert!(in_scope("/", "/data"));
    }

    #[test]
    fn bookmark_pin_changes_need_fresh_review_but_password_rotation_does_not() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("rclone.conf");
        let pins = temp.path().join("known_hosts");
        let settings =
            "[example]\ntype = sftp\nhost = 127.0.0.1\nuser = local_test\npass = first_secret\n";
        fs::write(&config, settings).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
        }
        fs::write(&pins, b"synthetic first pin contents").unwrap();
        let original = remote::prepare_sftp(&config, "example", &pins).unwrap();
        let item = Bookmark {
            label: "Synthetic".into(),
            config: Some(config.clone()),
            pins: pins.clone(),
            profile: Some("example".into()),
            server: None,
            root: "/local".into(),
            trust: original.review_fingerprint(),
        };
        let open = |item: Bookmark| {
            prepare_selection(
                config.clone(),
                pins.clone(),
                "example".into(),
                "/local".into(),
                Some(item),
            )
        };
        fs::write(&config, settings.replace("first_secret", "second_secret")).unwrap();
        assert_eq!(open(item.clone()).ok().unwrap().folder, "/local");
        fs::write(&pins, b"synthetic replacement pin").unwrap();
        assert!(open(item.clone()).err().unwrap().contains("changed"));
        fs::write(&pins, b"synthetic first pin contents").unwrap();
        fs::write(&config, settings.replace("local_test", "changed_login")).unwrap();
        assert!(open(item).err().unwrap().contains("changed"));
    }

    #[test]
    fn direct_bookmark_reopens_offline_and_rejects_changed_pin_or_port() {
        let temp = tempfile::tempdir().unwrap();
        let pins = temp.path().join("known_hosts");
        fs::write(&pins, b"synthetic pinned identity").unwrap();
        let server = DirectServer {
            host: "2001:db8::7".into(),
            user: "reader".into(),
            port: 2222,
        };
        let first = prepare_direct_selection(server.clone(), pins.clone(), "/files".into(), None)
            .ok()
            .unwrap();
        let item = Bookmark {
            label: "Second server".into(),
            config: None,
            pins: pins.clone(),
            profile: None,
            server: Some(server.clone()),
            root: first.root.clone(),
            trust: first.connection.review_fingerprint(),
        };
        let open = |endpoint| {
            prepare_direct_selection(
                endpoint,
                pins.clone(),
                item.root.clone(),
                Some(item.clone()),
            )
        };
        let reopened = open(server.clone()).ok().unwrap();
        assert_eq!(reopened.bookmark_label.as_deref(), Some("Second server"));
        assert_eq!(reopened.connection.port(), 2222);
        assert_eq!(reopened.connection.host(), "2001:db8::7");
        assert!(
            reopened.items.is_none(),
            "opening a bookmark does not connect"
        );
        assert!(
            open(DirectServer {
                port: 22,
                ..server.clone()
            })
            .err()
            .unwrap()
            .contains("changed")
        );
        fs::write(&pins, b"replacement pin").unwrap();
        assert!(open(server).err().unwrap().contains("changed"));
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
