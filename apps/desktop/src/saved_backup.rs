//! Explicit desktop access to saved snapshots in an existing local restic repository.
use crate::{
    search_input::SearchInput,
    workspace::{Page, Workspace},
};
use gpui::{
    AppContext, Context, Entity, FocusHandle, PathPromptOptions, Pixels, Point, ScrollHandle,
    Window, point, px,
};
use pira_core::backup::{self, BackupFailure, Operation};
use serde_json::Value;
use std::{
    io,
    path::{Path, PathBuf},
};

pub mod schedule;
pub mod snapshot_browser;
#[cfg(target_os = "linux")]
pub mod systemd_draft;

pub const PAGE_SIZE: usize = 8;
pub const RETENTION_PRESETS: [(u16, &str, &str); 3] = [
    (1, "backup-retention-1", "Keep latest 1"),
    (3, "backup-retention-3", "Keep latest 3"),
    (7, "backup-retention-7", "Keep latest 7"),
];
const RETENTION_GROUP_PAGE_SIZE: usize = 8;
const RETENTION_ID_PAGE_SIZE: usize = 8;

#[derive(Debug)]
pub struct RetentionPreview {
    pub keep_last: u16,
    pub kept: usize,
    pub candidates: usize,
    groups: Vec<RetentionGroup>,
    group_page: usize,
    details: Option<(usize, usize)>,
    source_page: usize,
}

#[derive(Debug)]
pub struct RetentionGroup {
    pub host: String,
    paths: Vec<String>,
    kept: Vec<String>,
    candidates: Vec<String>,
}

impl RetentionGroup {
    pub fn path_count(&self) -> usize {
        self.paths.len()
    }

    pub fn first_path(&self) -> &str {
        self.paths.first().map_or("", String::as_str)
    }

    pub fn source_pages(&self) -> usize {
        self.paths.len().div_ceil(PAGE_SIZE)
    }

    pub fn sources(&self, page: usize) -> impl Iterator<Item = (usize, &str)> {
        self.paths
            .iter()
            .enumerate()
            .skip(page.saturating_mul(PAGE_SIZE))
            .take(PAGE_SIZE)
            .map(|(index, path)| (index, path.as_str()))
    }

    pub fn counts(&self) -> (usize, usize) {
        (self.kept.len(), self.candidates.len())
    }

    pub fn id_pages(&self) -> usize {
        (self.kept.len() + self.candidates.len()).div_ceil(RETENTION_ID_PAGE_SIZE)
    }

    pub fn ids(&self, page: usize) -> impl Iterator<Item = (usize, &str, bool)> {
        self.kept
            .iter()
            .map(|id| (id, true))
            .chain(self.candidates.iter().map(|id| (id, false)))
            .enumerate()
            .skip(page.saturating_mul(RETENTION_ID_PAGE_SIZE))
            .take(RETENTION_ID_PAGE_SIZE)
            .map(|(index, (id, kept))| (index, id.as_str(), kept))
    }
}

impl RetentionPreview {
    pub fn group_count(&self) -> usize {
        self.groups.len()
    }

    pub fn group_pages(&self) -> usize {
        self.group_count().div_ceil(RETENTION_GROUP_PAGE_SIZE)
    }

    pub fn group_page(&self) -> usize {
        self.group_page
    }

    pub fn visible_groups(&self) -> impl Iterator<Item = (usize, &RetentionGroup)> {
        self.groups
            .iter()
            .enumerate()
            .skip(self.group_page * RETENTION_GROUP_PAGE_SIZE)
            .take(RETENTION_GROUP_PAGE_SIZE)
    }

    pub fn move_group_page(&mut self, step: isize) {
        self.group_page = self
            .group_page
            .saturating_add_signed(step)
            .min(self.group_pages().saturating_sub(1));
    }

    pub fn open_group(&mut self, group: usize) {
        if self.visible_groups().any(|(index, _)| index == group) {
            self.details = Some((group, 0));
            self.source_page = 0;
        }
    }

    pub fn close_group(&mut self) {
        self.details = None;
    }

    pub fn details(&self) -> Option<(usize, &RetentionGroup, usize)> {
        self.details
            .and_then(|(index, page)| self.groups.get(index).map(|group| (index, group, page)))
    }

    pub fn source_page(&self) -> usize {
        self.source_page
    }

    pub fn move_source_page(&mut self, step: isize) {
        if let Some((_, group, _)) = self.details() {
            self.source_page = self
                .source_page
                .saturating_add_signed(step)
                .min(group.source_pages().saturating_sub(1));
        }
    }

    pub fn move_id_page(&mut self, step: isize) {
        if let Some((index, details, page)) = self.details() {
            let target = page
                .saturating_add_signed(step)
                .min(details.id_pages().saturating_sub(1));
            self.details = Some((index, target));
        }
    }
}

fn retention_preview(value: &Value, keep_last: u16) -> io::Result<RetentionPreview> {
    fn invalid() -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, "Unexpected retention preview")
    }
    fn ids(value: &Value) -> io::Result<Vec<String>> {
        value
            .as_array()
            .ok_or_else(invalid)?
            .iter()
            .map(|item| {
                item.as_str()
                    .filter(|id| {
                        id.len() == 64
                            && id
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    })
                    .map(str::to_owned)
                    .ok_or_else(invalid)
            })
            .collect()
    }
    if value["mode"] != "retention-preview"
        || value["keep_last"].as_u64() != Some(u64::from(keep_last))
        || value["recoverability_verification"] != "not_performed"
        || value["group_by"]
            .as_array()
            .is_none_or(|group| group.len() != 2 || group[0] != "host" || group[1] != "paths")
    {
        return Err(invalid());
    }
    let groups = value["groups"].as_array().ok_or_else(invalid)?;
    let mut preview = RetentionPreview {
        keep_last,
        kept: 0,
        candidates: 0,
        groups: Vec::with_capacity(groups.len()),
        group_page: 0,
        details: None,
        source_page: 0,
    };
    for group in groups {
        let host = group["host"].as_str().ok_or_else(invalid)?;
        let paths = group["paths"]
            .as_array()
            .filter(|paths| !paths.is_empty())
            .ok_or_else(invalid)?
            .iter()
            .map(|path| {
                path.as_str()
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned)
                    .ok_or_else(invalid)
            })
            .collect::<io::Result<Vec<_>>>()?;
        let kept = ids(&group["keep"])?;
        let candidates = ids(&group["candidates"])?;
        if kept.is_empty()
            || kept.len() > usize::from(keep_last)
            || (!candidates.is_empty() && kept.len() != usize::from(keep_last))
        {
            return Err(invalid());
        }
        preview.kept += kept.len();
        preview.candidates += candidates.len();
        preview.groups.push(RetentionGroup {
            host: host.to_owned(),
            paths,
            kept,
            candidates,
        });
    }
    Ok(preview)
}

#[derive(Debug)]
pub struct Snapshot {
    pub id: String,
    pub time: String,
}

fn snapshots(value: Value) -> io::Result<Vec<Snapshot>> {
    fn invalid() -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, "Unexpected snapshot listing")
    }
    if value.is_null() {
        return Ok(Vec::new());
    }
    value
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|row| {
            let id = row["id"]
                .as_str()
                .filter(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(invalid)?;
            let time = row["time"]
                .as_str()
                .filter(|time| {
                    (20..=40).contains(&time.len())
                        && time
                            .bytes()
                            .all(|b| b.is_ascii_digit() || b"-T:+.Z".contains(&b))
                })
                .ok_or_else(invalid)?;
            // Keep restic's ordering and the original timezone offset.
            Ok(Snapshot {
                id: id.to_owned(),
                time: time.to_owned(),
            })
        })
        .collect()
}

fn destination(raw: &str) -> Option<PathBuf> {
    let path = Path::new(raw);
    // Never interpret relative paths, a drive root, or trailing separators as a new folder.
    let name = path.file_name()?.to_str()?;
    (path.is_absolute()
        && raw.ends_with(name)
        && !name.ends_with([' ', '.'])
        && !name.contains(':')
        && !raw.chars().any(char::is_control))
    .then(|| path.to_owned())
}

fn source_folder(raw: &str) -> Option<PathBuf> {
    let path = Path::new(raw);
    (path.is_absolute() && !raw.chars().any(char::is_control)).then(|| path.to_owned())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Location {
    Repository,
    Password,
    Source,
}

type Review = backup::RestoreReview;

struct CreateReview {
    repository: PathBuf,
    password: PathBuf,
    source: PathBuf,
}

struct CheckReview {
    id: u64,
    repository: PathBuf,
    password: PathBuf,
}

impl CheckReview {
    fn matches(&self, id: u64, repository: Option<&Path>, password: Option<&Path>) -> bool {
        self.id == id
            && repository == Some(self.repository.as_path())
            && password == Some(self.password.as_path())
    }
}

pub struct SavedBackup {
    pub repository: Option<PathBuf>,
    pub password: Option<PathBuf>,
    pub target: Entity<SearchInput>,
    pub source: Entity<SearchInput>,
    pub creating: bool,
    pub schedule: schedule::Draft,
    pub browser: Option<snapshot_browser::Browser>,
    pub scroll: ScrollHandle,
    pub browser_close_focus: FocusHandle,
    pub browse_row_focus: [FocusHandle; PAGE_SIZE],
    browser_return: Option<(usize, Point<Pixels>)>,
    pub retention_open: bool,
    pub retention: Option<RetentionPreview>,
    create_review: Option<CreateReview>,
    check_review: Option<CheckReview>,
    check_epoch: u64,
    pub results: Option<Vec<Snapshot>>,
    pub selected: Option<String>,
    pub page: usize,
    pub busy: Option<&'static str>,
    pub notice: Option<&'static str>,
    pub verified: Option<PathBuf>,
    review: Option<Review>,
}

impl SavedBackup {
    pub fn new(dark: bool, cx: &mut Context<Workspace>) -> Self {
        let target =
            cx.new(|cx| SearchInput::with_placeholder(dark, "Full path to a new folder", cx));
        let source =
            cx.new(|cx| SearchInput::with_placeholder(dark, "Full path to an existing folder", cx));
        cx.observe(&target, |_, _, cx| cx.notify()).detach();
        cx.observe(&source, |_, _, cx| cx.notify()).detach();
        Self {
            repository: None,
            password: None,
            target,
            source,
            creating: false,
            schedule: schedule::Draft::new(dark, cx),
            browser: None,
            scroll: ScrollHandle::new(),
            browser_close_focus: cx.focus_handle().tab_stop(true),
            browse_row_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            browser_return: None,
            retention_open: false,
            retention: None,
            create_review: None,
            check_review: None,
            check_epoch: 0,
            results: None,
            selected: None,
            page: 0,
            busy: None,
            notice: None,
            verified: None,
            review: None,
        }
    }
    pub fn review_target(&self) -> Option<&Path> {
        self.review.as_ref().map(Review::destination)
    }
    pub fn review_snapshot(&self) -> Option<&str> {
        self.review.as_ref().map(Review::snapshot)
    }
    pub fn create_details(&self) -> Option<(&Path, &Path)> {
        self.create_review
            .as_ref()
            .map(|review| (review.source.as_path(), review.repository.as_path()))
    }
    pub fn check_details(&self) -> Option<(u64, &Path)> {
        self.check_review
            .as_ref()
            .map(|review| (review.id, review.repository.as_path()))
    }
    pub fn dismiss_review(&mut self) {
        self.browser = None;
        if let Some((_, offset)) = self.browser_return.take() {
            self.scroll.set_offset(offset);
        }
        self.review = None;
        self.create_review = None;
        self.check_review = None;
        self.schedule.close();
        self.retention_open = false;
        self.retention = None;
    }
    pub fn possible_source(&self, cx: &Context<Workspace>) -> bool {
        source_folder(self.source.read(cx).query()).is_some()
    }
    pub fn possible_target(&self, cx: &Context<Workspace>) -> bool {
        backup::supports_pinned_restore() && destination(self.target.read(cx).query()).is_some()
    }
}

fn hint(error: &io::Error, restore: bool) -> &'static str {
    match (restore, error.kind()) {
        (false, io::ErrorKind::InvalidData) => "Restic returned an unexpected snapshot listing.",
        (false, io::ErrorKind::NotFound) => {
            "A selected path or the restic executable was not found."
        }
        (false, _) => {
            "Could not list snapshots. Check the repository, password file and restic installation."
        }
        (true, io::ErrorKind::AlreadyExists) => {
            "The destination already exists. Choose a new folder; the existing folder was not overwritten."
        }
        (true, io::ErrorKind::InvalidInput) => {
            "A reviewed path changed or is unsafe. Review a new destination before restoring."
        }
        (true, _) => {
            "Restore was not verified. It may have left files in the reviewed destination. Inspect that folder and choose a different new folder before retrying."
        }
    }
}

fn create_notice(result: io::Result<Value>) -> &'static str {
    match result {
        Ok(_) => {
            "Backup saved. Restore has not been tested for this snapshot. Use List snapshots to find it."
        }
        Err(error)
            if matches!(
                error
                    .get_ref()
                    .and_then(|cause| cause.downcast_ref::<BackupFailure>()),
                Some(BackupFailure::IncompleteSnapshot)
            ) =>
        {
            "Incomplete snapshot saved. Some source items could not be read. Check permissions and run a new backup; do not rely on this snapshot as a full copy."
        }
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
            "Backup not started. Choose a real source folder separate from the repository and password file, and keep the password file private."
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            "Backup not completed. A selected path or the restic executable was not found."
        }
        Err(_) => {
            "Backup not completed. Check the repository, password file, available space and restic installation."
        }
    }
}

fn check_notice(result: io::Result<()>) -> &'static str {
    match result {
        Ok(()) => {
            "Repository verification passed. Restic checked the stored data. This does not show whether the original backup omitted files."
        }
        Err(error) if error.kind() == io::ErrorKind::TimedOut => {
            "Repository verification timed out. No passed result was recorded. Check for a remaining restic lock before retrying; use the CLI for a longer check."
        }
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
            "Repository verification refused. Select a real repository folder and a separate private password file."
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            "Repository verification could not start. A selected path or the restic executable was not found."
        }
        Err(_) => {
            "Repository verification did not pass. Restic could not confirm integrity. Check the repository, password file and restic installation."
        }
    }
}

impl Workspace {
    pub fn open_snapshot_browser(
        &mut self,
        snapshot: String,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || self.picker_open
            || model.busy.is_some()
            || model.review.is_some()
            || model.check_review.is_some()
            || model.creating
            || model.schedule.open
            || model.retention_open
            || model.browser.is_some()
            || model.repository.is_none()
            || model.password.is_none()
            || !model
                .results
                .as_ref()
                .is_some_and(|list| list.get(index).is_some_and(|row| row.id == snapshot))
            || index / PAGE_SIZE != model.page
        {
            return;
        }
        model.browser_return = Some((index % PAGE_SIZE, model.scroll.offset()));
        model.browser = Some(snapshot_browser::Browser::new(snapshot));
        self.request_snapshot_browse(snapshot_browser::Action::Initial, window, cx);
    }

    pub fn request_snapshot_browse(
        &mut self,
        action: snapshot_browser::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups || self.picker_open || model.busy.is_some() {
            return;
        }
        let (Some(repository), Some(password), Some(browser)) = (
            model.repository.clone(),
            model.password.clone(),
            model.browser.as_mut(),
        ) else {
            return;
        };
        let Some((token, folder)) = browser.begin(action) else {
            return;
        };
        let snapshot = browser.snapshot.clone();
        model.busy = Some("Reading snapshot folder metadata…");
        model.scroll.set_offset(point(px(0.), px(0.)));
        window.focus(&model.browser_close_focus, cx);
        let expected_repository = repository.clone();
        let expected_password = password.clone();
        let work = cx.background_spawn(async move {
            backup::browse_snapshot(&repository, &password, &snapshot, &folder)
        });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_backup;
                // The shared busy lease prevents another backup command from
                // overlapping even if the user leaves the page/browser.
                model.busy = None;
                if this.page == Page::Backups
                    && model.repository.as_ref() == Some(&expected_repository)
                    && model.password.as_ref() == Some(&expected_password)
                    && let Some(browser) = model.browser.as_mut()
                {
                    browser.finish(&token, result);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn close_snapshot_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if model.browser.take().is_some() {
            if let Some((row, offset)) = model.browser_return.take() {
                model.scroll.set_offset(offset);
                if model.busy.is_none() {
                    window.focus(&model.browse_row_focus[row], cx);
                } else {
                    window.focus(&self.navigation_focus[Page::Backups as usize], cx);
                }
            }
            cx.notify();
        }
    }

    pub fn open_backup_schedule(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || self.picker_open
            || model.busy.is_some()
            || model.browser.is_some()
            || model.review.is_some()
            || model.check_review.is_some()
            || model.creating
            || model.retention_open
            || model.schedule.open
        {
            return;
        }
        model.notice = None;
        model.schedule.open = true;
        cx.notify();
    }

    pub fn preview_backup_schedule(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page == Page::Backups
            && model.schedule.open
            && model.busy.is_none()
            && !self.picker_open
        {
            model.schedule.preview(cx);
            cx.notify();
        }
    }

    pub fn choose_backup_location(&mut self, location: Location, cx: &mut Context<Self>) {
        if self.picker_open
            || self.saved_backup.busy.is_some()
            || self.saved_backup.browser.is_some()
            || self.saved_backup.review.is_some()
            || self.saved_backup.create_review.is_some()
            || self.saved_backup.check_review.is_some()
            || self.saved_backup.schedule.open
            || self.saved_backup.retention_open
            || (location == Location::Source) != self.saved_backup.creating
        {
            return;
        }
        self.picker_open = true;
        self.saved_backup.dismiss_review();
        let directory = location != Location::Password;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: false,
            prompt: Some(
                match location {
                    Location::Repository => "Choose an existing restic repository",
                    Location::Password => "Choose a private restic password file",
                    Location::Source => "Choose the source folder to back up",
                }
                .into(),
            ),
        });
        cx.spawn(async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update(cx, |this, cx| {
                this.picker_open = false;
                let model = &mut this.saved_backup;
                match result {
                    Ok(Ok(Some(paths))) => if let Some(path) = paths.into_iter().next() {
                        if location == Location::Source {
                            model.notice = None;
                            let applied = path.to_str().is_some_and(|text| model.source.update(cx, |field, cx| field.set_exact_line(text, cx)));
                            if !applied {
                                model.source.update(cx, |field, cx| field.set_exact_line("", cx));
                                model.notice = Some("This path cannot be represented in the source field. Choose another path or use the CLI.");
                            }
                            cx.notify();
                            return;
                        }
                        if location == Location::Repository { model.repository = Some(path); } else { model.password = Some(path); }
                        model.results = None;
                        model.selected = None;
                        model.notice = None;
                        model.verified = None;
                        model.page = 0;
                    },
                    Ok(Ok(None)) => {},
                    _ => model.notice = Some(if location == Location::Source {
                        "Picker unavailable. Enter the full path to the source folder."
                    } else {
                        "Picker unavailable. Launch with --backup REPOSITORY PASSWORD_FILE, or try again."
                    }),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn list_backup_snapshots(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.picker_open
            || model.busy.is_some()
            || model.browser.is_some()
            || model.review.is_some()
            || model.check_review.is_some()
            || model.creating
            || model.schedule.open
            || model.retention_open
        {
            return;
        }
        let (Some(repository), Some(password)) = (model.repository.clone(), model.password.clone())
        else {
            return;
        };
        model.busy = Some("Reading snapshot metadata…");
        model.results = None;
        model.selected = None;
        model.notice = None;
        model.verified = None;
        model.page = 0;
        let work = cx.background_spawn(async move {
            backup::run(&repository, &password, Operation::List).and_then(snapshots)
        });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_backup;
                model.busy = None;
                match result {
                    Ok(list) => model.results = Some(list),
                    Err(error) => model.notice = Some(hint(&error, false)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn open_backup_retention(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || self.picker_open
            || model.busy.is_some()
            || model.browser.is_some()
            || model.review.is_some()
            || model.check_review.is_some()
            || model.creating
            || model.schedule.open
            || model.retention_open
            || model.repository.is_none()
            || model.password.is_none()
        {
            return;
        }
        model.retention_open = true;
        model.retention = None;
        model.notice = None;
        cx.notify();
    }

    pub fn run_backup_retention(&mut self, keep_last: u16, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || self.picker_open
            || model.busy.is_some()
            || !model.retention_open
            || !RETENTION_PRESETS
                .iter()
                .any(|(count, _, _)| *count == keep_last)
        {
            return;
        }
        let (Some(repository), Some(password)) = (model.repository.clone(), model.password.clone())
        else {
            return;
        };
        model.busy = Some("Reading retention candidates…");
        model.notice = None;
        model.retention = None;
        let work = cx.background_spawn(async move {
            backup::run(
                &repository,
                &password,
                Operation::RetentionPreview { keep_last },
            )
            .and_then(|value| retention_preview(&value, keep_last))
        });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_backup;
                model.busy = None;
                if model.retention_open {
                    match result {
                        Ok(preview) => model.retention = Some(preview),
                        Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                            model.notice = Some("Retention preview timed out. No results were recorded. Try again when the repository is idle.");
                        }
                        Err(_) => {
                            model.notice = Some("Could not preview retention. Check the repository, password file and restic installation.");
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn review_backup_check(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || self.picker_open
            || model.busy.is_some()
            || model.browser.is_some()
            || model.review.is_some()
            || model.check_review.is_some()
            || model.schedule.open
            || model.retention_open
            || model.creating
        {
            return;
        }
        let (Some(repository), Some(password)) = (model.repository.clone(), model.password.clone())
        else {
            return;
        };
        // Reviewing shows the selection only, without running restic or reading the password.
        model.check_epoch = model.check_epoch.wrapping_add(1);
        model.check_review = Some(CheckReview {
            id: model.check_epoch,
            repository,
            password,
        });
        model.notice = None;
        cx.notify();
    }

    pub fn run_backup_check(&mut self, id: u64, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || self.picker_open
            || model.busy.is_some()
            || !model.check_review.as_ref().is_some_and(|review| {
                review.matches(id, model.repository.as_deref(), model.password.as_deref())
            })
        {
            return;
        }
        let Some(review) = model.check_review.take() else {
            return;
        };
        model.busy = Some("Verifying stored repository data…");
        // Keep the snapshot results and restored-folder evidence intact;
        // this action does not create or restore a snapshot.
        let work = cx.background_spawn(async move {
            backup::check_bounded(&review.repository, &review.password)
        });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_backup;
                model.busy = None;
                model.notice = Some(check_notice(result));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn open_backup_create(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || self.picker_open
            || model.busy.is_some()
            || model.browser.is_some()
            || model.review.is_some()
            || model.check_review.is_some()
            || model.schedule.open
            || model.retention_open
            || model.repository.is_none()
            || model.password.is_none()
        {
            return;
        }
        model.creating = true;
        model.notice = None;
        model.verified = None;
        cx.notify();
    }

    pub fn review_backup_create(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || self.picker_open
            || model.busy.is_some()
            || !model.creating
            || model.create_review.is_some()
        {
            return;
        }
        let (Some(repository), Some(password), Some(source)) = (
            model.repository.clone(),
            model.password.clone(),
            source_folder(model.source.read(cx).query()),
        ) else {
            return;
        };
        model.notice = None;
        model.create_review = Some(CreateReview {
            repository,
            password,
            source,
        });
        cx.notify();
    }

    pub fn run_backup_create(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups || self.picker_open || model.busy.is_some() || !model.creating
        {
            return;
        }
        let Some(CreateReview {
            repository,
            password,
            source,
        }) = model.create_review.take()
        else {
            return;
        };
        model.busy = Some("Creating a snapshot…");
        // A failed backup can nevertheless publish an incomplete snapshot.
        model.results = None;
        model.selected = None;
        model.page = 0;
        let work = cx.background_spawn(async move {
            backup::run(&repository, &password, Operation::Create(&source))
        });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_backup;
                model.busy = None;
                model.creating = false;
                model.notice = Some(create_notice(result));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn review_backup_restore(&mut self, cx: &mut Context<Self>) {
        if !backup::supports_pinned_restore() {
            return;
        }
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || self.picker_open
            || model.busy.is_some()
            || model.browser.is_some()
            || model.review.is_some()
            || model.check_review.is_some()
            || model.schedule.open
            || model.retention_open
            || model.creating
        {
            return;
        }
        let (Some(repository), Some(password), Some(snapshot), Some(target)) = (
            model.repository.clone(),
            model.password.clone(),
            model.selected.clone(),
            destination(model.target.read(cx).query()),
        ) else {
            return;
        };
        model.verified = None;
        model.notice = None;
        model.busy = Some("Checking the reviewed destination…");
        let work = cx.background_spawn(async move {
            backup::review_restore(&repository, &password, &snapshot, &target)
        });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_backup;
                model.busy = None;
                if this.page == Page::Backups {
                    match result {
                        Ok(review) => model.review = Some(review),
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                            model.notice = Some("Choose a new folder; the destination already exists.");
                        }
                        Err(_) => {
                            model.notice = Some("Restore review unavailable. Choose a new folder inside an existing owned parent without links or shared-write permissions.");
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn run_backup_restore(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups || self.picker_open || model.busy.is_some() {
            return;
        }
        let Some(review) = model.review.take() else {
            return;
        };
        model.busy = Some("Restoring and verifying stored data…");
        let work = cx.background_spawn(async move {
            backup::restore_reviewed(review).and_then(|value| {
                if value["verified"] == true
                    && let Some(target) = value["restored_to"].as_str()
                {
                    return Ok(PathBuf::from(target));
                }
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Restore not verified",
                ))
            })
        });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_backup;
                model.busy = None;
                match result {
                    Ok(target) => model.verified = Some(target),
                    Err(error) => model.notice = Some(hint(&error, true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn repository_review_binds_only_the_current_token_and_selection() {
        let repository = PathBuf::from("reviewed-repository");
        let password = PathBuf::from("private-password");
        let review = CheckReview {
            id: 5,
            repository: repository.clone(),
            password: password.clone(),
        };
        assert!(review.matches(5, Some(&repository), Some(&password)));
        assert!(!review.matches(4, Some(&repository), Some(&password)));
        assert!(!review.matches(5, Some(Path::new("other-repo")), Some(&password)));
        assert!(!review.matches(5, Some(&repository), Some(Path::new("other-password"))));
        assert!(!review.matches(5, Some(&repository), None));
        let notice = check_notice(Err(io::Error::other("/private/password with realpath")));
        assert!(notice.contains("did not pass"));
        assert!(!notice.contains("/private/"));
        assert!(check_notice(Ok(())).contains("omitted files"));
    }

    #[test]
    fn partial_and_generic_errors_never_use_the_success_notice() {
        let partial = create_notice(Err(io::Error::other(BackupFailure::IncompleteSnapshot)));
        assert!(partial.starts_with("Incomplete snapshot saved."));
        assert!(partial.contains("do not rely"));
        let generic = create_notice(Err(io::Error::other("/private/sensitive-file")));
        assert!(generic.starts_with("Backup not completed."));
        assert!(!generic.contains("/private"));
        assert!(create_notice(Ok(json!({}))).starts_with("Backup saved."));
    }

    #[test]
    fn listings_require_full_ids_and_preserve_provider_timestamps() {
        let first = "a".repeat(64);
        let second = "b".repeat(64);
        let rows = snapshots(json!([
            {"id":first,"time":"2026-02-01T11:00:00+04:00"},
            {"id":second,"time":"2026-02-01T08:00:00Z"}
        ]))
        .unwrap();
        assert_eq!(rows[1].id, second);
        assert_eq!(rows[0].time, "2026-02-01T11:00:00+04:00");
        assert!(snapshots(json!([{"id":"latest","time":"2026-02-01T08:00:00Z"}])).is_err());
        assert!(snapshots(json!({"messages":[]})).is_err());
        assert!(snapshots(json!([])).unwrap().is_empty());
    }

    #[test]
    fn retention_preview_paginates_exact_ids_and_preserves_groups_and_status() {
        let groups: Vec<_> = (0..10)
            .map(|n| json!({
                "host": format!("host-{n}"),
                "paths": ["/fixture/first", "/fixture/second"],
                "keep": [format!("{:064x}", n * 100)],
                "candidates": (1..=12).map(|id| format!("{:064x}", n * 100 + id)).collect::<Vec<_>>(),
            }))
            .collect();
        let report = json!({
            "mode": "retention-preview",
            "keep_last": 1,
            "group_by": ["host", "paths"],
            "recoverability_verification": "not_performed",
            "groups": groups,
        });
        let mut shown = retention_preview(&report, 1).unwrap();
        assert_eq!(
            (shown.group_count(), shown.kept, shown.candidates),
            (10, 10, 120)
        );
        assert_eq!(shown.visible_groups().count(), 8);
        shown.open_group(8);
        assert!(shown.details().is_none());
        shown.move_group_page(1);
        assert_eq!(shown.visible_groups().count(), 2);
        shown.open_group(9);
        let (index, group, page) = shown.details().unwrap();
        assert_eq!(
            (index, group.host.as_str(), group.path_count(), page),
            (9, "host-9", 2, 0)
        );
        assert_eq!(
            group.ids(page).next(),
            Some((0, format!("{:064x}", 900).as_str(), true))
        );
        assert_eq!(group.ids(page).count(), 8);
        shown.move_id_page(10);
        let (_, group, page) = shown.details().unwrap();
        assert_eq!(page, 1);
        assert_eq!(group.ids(page).count(), 5);
        assert_eq!(
            group.ids(page).last(),
            Some((12, format!("{:064x}", 912).as_str(), false))
        );
        shown.close_group();
        assert!(shown.details().is_none());
        assert_eq!(shown.group_page(), 1);
    }

    #[test]
    fn retention_group_details_keep_exact_distinct_sources_and_reset_paging() {
        let second = "/fixture/یادداشت‌ها";
        let paths = std::iter::once("/fixture/Projects".to_owned())
            .chain((1..8).map(|i| format!("/fixture/Photos-{i}")))
            .chain(std::iter::once(second.to_owned()))
            .collect::<Vec<_>>();
        let mut other = paths.clone();
        let long = format!("/fixture/Photos 2026/{}", "x".repeat(1050));
        other[8] = long.clone();
        let report = json!({
            "mode": "retention-preview", "keep_last": 1, "group_by": ["host", "paths"],
            "recoverability_verification": "not_performed",
            "groups": [
                {"host":"same", "paths":paths, "keep":["a".repeat(64)], "candidates":[]},
                {"host":"same", "paths":other, "keep":["b".repeat(64)], "candidates":[]}
            ]
        });
        let mut preview = retention_preview(&report, 1).unwrap();
        for (index, last) in [second, long.as_str()].into_iter().enumerate() {
            preview.open_group(index);
            assert_eq!(preview.source_page(), 0);
            preview.move_source_page(1);
            assert_eq!(preview.source_page(), 1);
            let (_, group, id_page) = preview.details().unwrap();
            assert_eq!(id_page, 0);
            assert_eq!(group.first_path(), "/fixture/Projects");
            assert_eq!(group.sources(1).collect::<Vec<_>>(), [(8, last)]);
            preview.close_group();
        }
        let mut malformed = report;
        malformed["groups"][0]["paths"][8] = json!(null);
        assert!(retention_preview(&malformed, 1).is_err());
    }

    #[test]
    fn retention_preview_rejects_nonexact_ids_and_invalid_payloads() {
        let mut report = json!({
            "mode": "retention-preview",
            "keep_last": 1,
            "group_by": ["host", "paths"],
            "recoverability_verification": "not_performed",
            "groups": [{"host": "workstation", "paths": ["/fixture"], "keep": ["a".repeat(64)], "candidates": ["b".repeat(64)]}],
        });
        assert!(retention_preview(&report, 3).is_err());
        for malformed in [json!("latest"), json!("G".repeat(64)), json!(0)] {
            report["groups"][0]["candidates"][0] = malformed;
            assert!(retention_preview(&report, 1).is_err());
        }
        report["groups"][0]["candidates"][0] = json!("b".repeat(64));
        report["recoverability_verification"] = json!("passed");
        assert!(retention_preview(&report, 1).is_err());
        report["recoverability_verification"] = json!("not_performed");
        report["groups"][0]["keep"] = json!([]);
        assert!(retention_preview(&report, 1).is_err());
        report["groups"] = json!([]);
        assert_eq!(retention_preview(&report, 1).unwrap().group_count(), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires a trusted restic executable on PATH"]
    fn real_retention_backend_reaches_desktop_with_unchanged_repository() {
        use std::{fs, os::unix::fs::PermissionsExt};

        let area = tempfile::tempdir().unwrap();
        let repository = area.path().join("repository");
        let source = area.path().join("source");
        let password = area.path().join("password");
        fs::create_dir(&repository).unwrap();
        fs::create_dir(&source).unwrap();
        fs::write(&password, "Pira test fixture only").unwrap();
        fs::set_permissions(&password, fs::Permissions::from_mode(0o600)).unwrap();
        let run = |operation| backup::run(&repository, &password, operation).unwrap();
        run(Operation::Init);
        fs::write(source.join("content"), "first snapshot").unwrap();
        run(Operation::Create(&source));
        let first = snapshots(run(Operation::List)).unwrap().remove(0).id;
        fs::write(source.join("content"), "second snapshot").unwrap();
        run(Operation::Create(&source));
        let inventory = run(Operation::List);
        let second = snapshots(inventory.clone())
            .unwrap()
            .into_iter()
            .find(|snapshot| snapshot.id != first)
            .unwrap()
            .id;

        let mut displayed =
            retention_preview(&run(Operation::RetentionPreview { keep_last: 1 }), 1).unwrap();
        displayed.open_group(0);
        let (_, group, page) = displayed.details().unwrap();
        let shown = group.ids(page).collect::<Vec<_>>();
        assert_eq!(
            shown,
            [(0, second.as_str(), true), (1, first.as_str(), false)]
        );
        assert_eq!(run(Operation::List), inventory);
        assert!(
            fs::read_dir(repository.join("locks"))
                .unwrap()
                .next()
                .is_none()
        );
    }

    #[test]
    fn target_rejects_relative_paths_and_final_dot_components() {
        assert!(destination("relative/folder").is_none());
        assert!(destination("..").is_none());
        assert!(destination("").is_none());
        let current = std::env::current_dir().unwrap();
        assert!(destination(current.join("بازیابی").to_str().unwrap()).is_some());
        assert!(destination(current.join("folder/..").to_str().unwrap()).is_none());
        assert!(destination(current.join("folder:stream").to_str().unwrap()).is_none());
    }
}
