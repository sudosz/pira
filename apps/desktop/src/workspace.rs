use crate::table_order::{self, CompareColumn, Direction, FileColumn, TableOrder};
use crate::{
    appearance::ThemeMode,
    file_filter,
    folders::{FolderStep, FolderTrail, Folders},
    search_input::SearchInput,
    view::file_properties::FileInspection,
};
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, PathPromptOptions, ScrollStrategy, Task,
    TitlebarOptions, UniformListScrollHandle, Window, WindowAppearance, WindowBounds,
    WindowOptions, px, size,
};
use gpui::{AppContext, TaskExt};
use pira_core::{
    catalog,
    classify::{Category, ExtensionRules},
    compare, duplicate, health, plan, providers,
    scan::{Scan, ScanOptions, ScanProgress},
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

// An interrupted walk can still produce a useful inventory. Do not turn those
// captured results into a new set of filesystem probes after Stop.
fn prepare_cleanup<T>(
    scan: &Scan,
    cancel: &AtomicBool,
    prepare: impl FnOnce(&Scan) -> T,
) -> Option<T> {
    (!scan.cancelled && !cancel.load(Ordering::Relaxed)).then(|| prepare(scan))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Files,
    Cleanup,
    Duplicates,
    Compare,
    Health,
    Tools,
    Catalog,
    Backups,
    Remote,
    Organizer,
    History,
}
impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Files => "Files",
            Self::Cleanup => "Cleanup",
            Self::Duplicates => "Duplicates",
            Self::Compare => "Compare",
            Self::Health => "Health",
            Self::Tools => "Tools",
            Self::Remote => "Remote",
            Self::Organizer => "Organizer",
            Self::History => "Space history",
            Self::Catalog => "Catalog",
            Self::Backups => "Backups",
        }
    }
    pub fn description(self) -> &'static str {
        match self {
            Self::Overview => "Understand what occupies your storage.",
            Self::Files => "Browse your indexed files by path, category or size.",
            Self::Cleanup => "Review potential caches and build artifacts.",
            Self::Duplicates => "Find files with matching content fingerprints.",
            Self::Compare => "See how two folders differ without changing either.",
            Self::Health => "See your drives and their reported health.",
            Self::Tools => {
                if cfg!(target_os = "linux") {
                    "Review desktop apps and installed packages, and find optional tools."
                } else if cfg!(windows) {
                    "Review installed-program registry metadata and find optional tools."
                } else if cfg!(target_os = "macos") {
                    "Review application folders and find optional tools."
                } else {
                    "Find optional tools."
                }
            }
            Self::Remote => "Add an SSH server and browse its files without changing them.",
            Self::Organizer => "Batch-rename files or create category rules, with a preview first.",
            Self::History => "Track how a folder’s total storage changes over time.",
            Self::Catalog => "Search previously indexed files without scanning again.",
            Self::Backups => {
                "Inspect and restore saved snapshots from an existing local repository."
            }
        }
    }
}
#[derive(Clone)]
pub enum RecoveryAction {
    Review(String),
    Quarantine(String, String, u64),
    Restore(String),
}

pub enum RecoveryOutcome {
    Review {
        name: String,
        token: String,
        bytes: u64,
    },
    Quarantined {
        receipt: String,
        bytes: u64,
    },
    Restored,
}

fn recovery_operation(root: &Path, action: RecoveryAction) -> std::io::Result<RecoveryOutcome> {
    use pira_core::cargo_cleanup::{quarantine, restore};
    let failed = || std::io::Error::other("Unexpected response from Cargo recovery");
    match action {
        RecoveryAction::Review(name) => {
            let result = quarantine(root, &name, None)?;
            Ok(RecoveryOutcome::Review {
                name,
                token: result["approval"].as_str().ok_or_else(failed)?.to_owned(),
                bytes: result["logical_bytes"].as_u64().ok_or_else(failed)?,
            })
        }
        RecoveryAction::Quarantine(name, token, bytes) => {
            let result = quarantine(root, &name, Some(&token))?;
            let receipt = result["receipt"].as_str().ok_or_else(failed)?.to_owned();
            Ok(RecoveryOutcome::Quarantined { receipt, bytes })
        }
        RecoveryAction::Restore(receipt) => {
            restore(root, &receipt).map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    std::io::Error::new(error.kind(), "The original path is occupied. Nothing was overwritten; your receipt is still valid.")
                } else {
                    error
                }
            })?;
            Ok(RecoveryOutcome::Restored)
        }
    }
}

struct StoreReview {
    path: PathBuf,
    root: PathBuf,
}

pub struct SavedCatalog {
    pub root: Option<PathBuf>,
    pub store: Option<PathBuf>,
    pub query: Entity<SearchInput>,
    pub store_input: Entity<SearchInput>,
    pub store_form: bool,
    store_review: Option<StoreReview>,
    pub store_pending: bool,
    pub store_notice: Option<&'static str>,
    pub category: Option<Category>,
    pub size_bounds: (Option<u64>, Option<u64>),
    pub order: catalog::SearchOrder,
    pub persian: bool,
    pub pending: bool,
    pub refresh_confirm: bool,
    pub refresh_rules: Option<ExtensionRules>,
    pub rules_notice: Option<&'static str>,
    pub rules_loading: Option<Arc<()>>,
    pub refreshing: Option<Arc<AtomicBool>>,
    pub refresh_activity: Option<CatalogRefreshActivity>,
    pub refresh_result: Option<Result<catalog::Summary, String>>,
    pub result: Option<Result<(PathBuf, catalog::Results), String>>,
}

impl SavedCatalog {
    pub fn reviewed_store(&self) -> Option<(&Path, &Path)> {
        self.store_review
            .as_ref()
            .map(|review| (review.path.as_path(), review.root.as_path()))
    }
    pub fn can_review_store(&self, cx: &Context<Workspace>) -> bool {
        self.root.is_some()
            && crate::catalog_store::proposed_path(self.store_input.read(cx).query()).is_some()
    }
    pub fn dismiss_refresh_review(&mut self) {
        self.refresh_confirm = false;
        self.refresh_rules = None;
        self.rules_loading = None;
        self.rules_notice = None;
    }

    pub fn close_store_form(&mut self) {
        self.store_form = false;
        self.store_review = None;
    }
    pub fn edit_store_review(&mut self) {
        self.store_review = None;
    }
}
pub struct CatalogRefreshActivity {
    pub progress: catalog::RefreshProgress,
    latest: Arc<Mutex<catalog::RefreshProgress>>,
}
fn refresh_selected_catalog(
    store: &Path,
    root: &Path,
    cancel: &AtomicBool,
    rules: Option<&ExtensionRules>,
    observe: impl FnMut(catalog::RefreshProgress),
) -> std::io::Result<catalog::Summary> {
    let options = ScanOptions::default();
    match rules {
        Some(rules) => {
            catalog::refresh_with_rules(store, root, &options, false, cancel, rules, observe)
        }
        None => catalog::refresh_with_progress(store, root, &options, false, cancel, observe),
    }
}

pub fn catalog_clipboard_path(root: &Path, relative: &str) -> Option<String> {
    // The database is read-only here. Never let a malformed relative path point
    // outside the selected root, or use a normalized search key as file identity.
    let candidate = Path::new(relative);
    if candidate.as_os_str().is_empty()
        || !candidate
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return None;
    }
    root.join(candidate).into_os_string().into_string().ok()
}

/// Actual worker stages, not an estimated completion percentage.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ScanStage {
    #[default]
    Reading,
    PreparingInventory,
    Analyzing,
    BuildingFolders,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScanActivitySnapshot {
    pub progress: ScanProgress,
    pub stage: ScanStage,
}

impl ScanActivitySnapshot {
    fn observe(progress: ScanProgress) -> Self {
        Self {
            progress,
            stage: if progress.walk_finished {
                ScanStage::PreparingInventory
            } else {
                ScanStage::Reading
            },
        }
    }
}

pub struct ScanActivity {
    /// Last displayed worker snapshot; sampled independently of render frames.
    pub snapshot: ScanActivitySnapshot,
    latest: Arc<Mutex<ScanActivitySnapshot>>,
}

/// Volume space is a read-only observation, independent of the workspace
/// inventory. Choosing a volume folder never changes the scan root.
#[derive(Default)]
pub struct FolderVolume {
    selected: Option<PathBuf>,
    pub result: Option<Result<health::Capacity, String>>,
    pub pending: bool,
    pub picker_error: bool,
    generation: u64,
}

impl FolderVolume {
    pub fn path<'a>(&'a self, scan_root: Option<&'a Path>) -> Option<&'a Path> {
        self.selected.as_deref().or(scan_root)
    }

    fn invalidate(&mut self) {
        self.result = None;
        self.pending = false;
        self.generation = self.generation.wrapping_add(1);
    }

    fn select(&mut self, path: PathBuf) {
        self.selected = Some(path);
        self.picker_error = false;
        self.invalidate();
    }

    fn scan_root_changed(&mut self) {
        if self.selected.is_none() {
            self.invalidate();
        }
    }

    fn begin(&mut self, scan_root: Option<&Path>) -> Option<(PathBuf, u64)> {
        if self.pending {
            return None;
        }
        let path = self.path(scan_root)?.to_path_buf();
        self.generation = self.generation.wrapping_add(1);
        self.pending = true;
        // Keep a successful reading visible during refresh for the same
        // volume, but do not keep an obsolete error visible while retrying.
        if self.result.as_ref().is_some_and(Result::is_err) {
            self.result = None;
        }
        Some((path, self.generation))
    }

    fn finish(&mut self, generation: u64, result: Result<health::Capacity, String>) -> bool {
        if self.generation != generation || !self.pending {
            return false;
        }
        self.pending = false;
        self.result = Some(result);
        true
    }
}

#[cfg(test)]
mod folder_volume_tests {
    use super::*;

    fn sample(total: u64) -> Result<health::Capacity, String> {
        Ok(health::Capacity {
            total_bytes: total,
            free_bytes: total / 2,
            available_bytes: total / 2,
            inodes: None,
        })
    }

    #[test]
    fn selecting_volume_does_not_replace_or_follow_scan_root() {
        let mut volume = FolderVolume::default();
        let root = Path::new("scan");
        assert_eq!(volume.path(Some(root)), Some(root));
        let (_, old) = volume.begin(Some(root)).unwrap();
        volume.select(PathBuf::from("volume"));
        let (path, generation) = volume.begin(Some(root)).unwrap();
        assert_eq!(path, Path::new("volume"));
        assert!(!volume.finish(old, sample(100)));
        assert!(volume.pending);
        volume.scan_root_changed();
        assert_eq!(
            volume.path(Some(Path::new("new-scan"))),
            Some(path.as_path())
        );
        assert!(volume.finish(generation, sample(200)));
        assert_eq!(volume.result, Some(sample(200)));
    }

    #[test]
    fn default_folder_root_change_rejects_stale_reading_and_same_folder_refresh_keeps_it() {
        let mut volume = FolderVolume::default();
        assert!(volume.begin(None).is_none());
        let (_, old) = volume.begin(Some(Path::new("old"))).unwrap();
        assert!(volume.begin(Some(Path::new("old"))).is_none());
        volume.scan_root_changed();
        let (_, fresh) = volume.begin(Some(Path::new("new"))).unwrap();
        assert!(!volume.finish(old, sample(100)));
        assert!(volume.finish(fresh, sample(200)));
        let (_, refresh) = volume.begin(Some(Path::new("new"))).unwrap();
        assert_eq!(volume.result, Some(sample(200)));
        assert!(!volume.finish(fresh, sample(150)));
        assert!(volume.pending);
        assert!(volume.finish(refresh, Err("unavailable".into())));
        assert_eq!(volume.result, Some(Err("unavailable".into())));
    }
}

pub struct Workspace {
    pub page: Page,
    pub intro_skipped: bool,
    pub quick_start: Option<crate::view::quick_start::QuickStart>,
    pub quick_start_close_focus: FocusHandle,
    pub quick_start_switch_focus: FocusHandle,
    pub quick_start_scan_focus: FocusHandle,
    pub header_tooltips: crate::view::tooltip_group::TooltipGroup,
    pub appearance_tooltips: crate::view::tooltip_group::TooltipGroup,
    pub folder_tooltips: crate::view::tooltip_group::TooltipGroup,
    pub navigation_palette: Option<crate::view::navigation_palette::NavigationPalette>,
    pub dark: bool,
    pub theme_mode: ThemeMode,
    pub focus: FocusHandle,
    pub bundled_fonts: bool,
    pub ring_navigation: crate::folder_rings::Navigation,
    pub motion: bool,
    pub motion_epoch: u64,
    pub modal_motion_epoch: u64,
    pub root: Option<PathBuf>,
    pub scan: Option<Arc<Scan>>,
    pub storage_purpose: Option<crate::storage_purpose::PurposeState>,
    pub folders: Option<Arc<Folders>>,
    pub folder_path: Option<PathBuf>,
    pub folder_trail: FolderTrail,
    pub include_subfolders: bool,
    pub file_inspection: Option<FileInspection>,
    pub largest_file_menu: Option<(PathBuf, Option<FocusHandle>)>,
    pub file_location_menu_open: bool,
    pub file_location_action_focus: [FocusHandle; 4],
    pub scan_coverage_dialog: Option<crate::view::overview_files::ScanCoverageDialog>,
    pub scan_coverage_trigger_focus: FocusHandle,
    pub overview_scan_issue_groups: [Option<bool>; 3],
    #[cfg(target_os = "linux")]
    pub overview_trash: crate::view::overview_trash::OverviewTrash,
    #[cfg(target_os = "linux")]
    pub overview_trash_cancel_focus: FocusHandle,
    #[cfg(target_os = "linux")]
    pub overview_trash_confirm_focus: FocusHandle,
    #[cfg(target_os = "linux")]
    pub overview_delete: crate::view::overview_delete::OverviewDelete,
    #[cfg(target_os = "linux")]
    pub overview_delete_input: Entity<SearchInput>,
    #[cfg(target_os = "linux")]
    pub overview_delete_cancel_focus: FocusHandle,
    #[cfg(target_os = "linux")]
    pub overview_delete_action_focus: FocusHandle,
    pub inspector_close_focus: FocusHandle,
    pub inspector_copy_focus: FocusHandle,
    pub inspector_preview_focus: FocusHandle,
    pub inspector_archive_page_focus: [FocusHandle; 2],
    pub inspector_tab_focus: [FocusHandle; 2],
    pub folder_properties_focus: FocusHandle,
    pub inspector_epoch: u64,
    pub cleanup: Option<crate::cleanup_review::CleanupReview>,
    pub cleanup_group_focus: [FocusHandle; crate::cleanup_review::FILTERS.len()],
    pub cleanup_purpose_focus: [FocusHandle; pira_core::storage_roles::StorageRole::ALL.len()],
    pub cleanup_purpose_clear_focus: FocusHandle,
    pub remote: crate::remote_browser::RemoteBrowser,
    pub organizer: crate::organizer::Organizer,
    #[cfg(target_os = "linux")]
    pub manual_hold: crate::organizer_actions::Flow,
    pub space_history: crate::space_history::SpaceHistory,
    #[cfg(target_os = "linux")]
    pub history_capture: Option<Arc<pira_core::history::CompleteCapture>>,
    pub saved_catalog: SavedCatalog,
    pub saved_backup: crate::saved_backup::SavedBackup,
    pub cargo_name: Entity<SearchInput>,
    pub cargo_receipt: Entity<SearchInput>,
    pub recovery_pending: bool,
    pub recovery_result: Option<(PathBuf, RecoveryOutcome)>,
    pub recovery_error: Option<(PathBuf, String)>,
    pub duplicates: Option<duplicate::Duplicates>,
    pub duplicate_message: Option<String>,
    duplicate_job_active: bool,
    pub duplicate_offsets: Vec<usize>,
    #[cfg(target_os = "linux")]
    pub duplicate_review: crate::duplicate_review::State,
    pub picker_open: bool,
    pub compare_right: Option<PathBuf>,
    pub compare_exclusions: Vec<PathBuf>,
    pub compare_scope_dialog: Option<crate::view::compare_scope::ScopeDialog>,
    pub compare_scope_focus: FocusHandle,
    pub comparison: Option<Arc<compare::Report>>,
    pub compare_filter: Option<compare::Difference>,
    pub compare_filter_focus: [FocusHandle; 4],
    pub file_order: TableOrder<FileColumn>,
    pub file_sort_focus: [FocusHandle; 5],
    pub file_select_all_focus: FocusHandle,
    pub file_query: Entity<SearchInput>,
    query_value: String,
    pub file_category: Option<Category>,
    pub file_size_band: Option<file_filter::SizeBand>,
    pub unclassified_filter: bool,
    pub unclassified_focus: FocusHandle,
    pub unclassified_clear_focus: FocusHandle,
    pub size_band_focus: [FocusHandle; 5],
    pub size_band_clear_focus: FocusHandle,
    pub categories_open: bool,
    pub category_focus: FocusHandle,
    pub matched_files: Option<Vec<usize>>,
    pub filter_pending: bool,
    filter_task: Option<Task<()>>,
    filter_cancel: Option<Arc<AtomicBool>>,
    filter_generation: file_filter::Generation,
    pub compare_order: TableOrder<CompareColumn>,
    pub compare_sort_focus: [FocusHandle; 3],
    pub navigation_scroll: gpui::ScrollHandle,
    pub navigation_focus: [FocusHandle; 12],
    pub files_scroll: UniformListScrollHandle,
    pub overview_scroll: gpui::ScrollHandle,
    pub catalog_scroll: gpui::ScrollHandle,
    pub cleanup_scroll: gpui::ScrollHandle,
    pub file_selection: crate::view::files_interactions::Selection,
    pub file_selection_epoch: u64,
    #[cfg(target_os = "linux")]
    pub live_browse: crate::view::live_browse::Browse,
    #[cfg(target_os = "linux")]
    pub live_query: Entity<SearchInput>,
    pub compare_scroll: UniformListScrollHandle,
    pub tools: Option<providers::Review>,
    pub tools_cancel: Option<Arc<AtomicBool>>,
    #[cfg(target_os = "linux")]
    pub package_inventory: crate::view::package_inventory::State,
    #[cfg(any(target_os = "linux", windows, target_os = "macos"))]
    pub app_inventory: crate::view::app_inventory::State,
    pub folder_volume: FolderVolume,
    #[cfg(windows)]
    pub windows_health: crate::view::windows_health::WindowsHealth,
    #[cfg(target_os = "macos")]
    pub macos_health: crate::view::macos_health::MacosHealth,
    #[cfg(target_os = "linux")]
    pub smart_input: Entity<SearchInput>,
    #[cfg(target_os = "linux")]
    pub smart_manual: bool,
    #[cfg(target_os = "linux")]
    pub smart_review: crate::smart_review::Review,
    #[cfg(target_os = "linux")]
    pub smart_discovery: crate::smart_discovery::Discovery,
    pub cancel: Option<Arc<AtomicBool>>,
    pub scan_activity: Option<ScanActivity>,
    pub message: String,
}
impl Workspace {
    /// The workspace's blocking surfaces are rendered over the page. Custom
    /// canvas overlays and global capture handlers must respect this state;
    /// ordinary GPUI hit testing does not gate their geometric hover tests.
    pub(crate) fn modal_open(&self) -> bool {
        let open = self.quick_start.is_some()
            || self.navigation_palette.is_some()
            || self.file_inspection.is_some()
            || self.scan_coverage_dialog.is_some()
            || self.compare_scope_dialog.is_some()
            || self.add_server_open()
            || self.picker_open;
        #[cfg(target_os = "linux")]
        let open = open || self.overview_trash.open() || self.overview_delete.open();
        open
    }

    /// A new modal session receives its own one-shot motion identity.
    /// In-dialog edits, focus changes and results must never restart it.
    pub(crate) fn begin_modal_motion(&mut self) {
        self.modal_motion_epoch = self.modal_motion_epoch.wrapping_add(1);
    }

    fn new(
        bundled_fonts: bool,
        focus: FocusHandle,
        system_appearance: WindowAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let appearance = crate::appearance::load();
        let dark = appearance.theme_mode.is_dark(system_appearance);
        // GPUI uses the explicit tracked handle's tab_stop, not the Div's
        // tab_index, for keyboard order. The default handle is not a tab stop.
        let navigation_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        for page in crate::view::STORAGE_PAGES
            .into_iter()
            .chain(crate::view::MORE_PAGES)
        {
            cx.on_focus(
                &navigation_focus[page as usize],
                window,
                move |this, window, cx| {
                    if this.navigation_focus[page as usize].is_focused(window) {
                        this.reveal_sidebar_focus(window, cx);
                    }
                },
            )
            .detach();
        }
        let file_query =
            cx.new(|cx| SearchInput::new(dark, cx).with_accessible_name("Search indexed files"));
        #[cfg(target_os = "linux")]
        let live_query = cx.new(|cx| {
            SearchInput::with_placeholder(dark, "Filter this folder by name", cx)
                .with_accessible_name("Filter live folder")
        });
        #[cfg(target_os = "linux")]
        cx.observe(&live_query, |this, field, cx| {
            this.live_browse.filter_changed(field.read(cx).query());
            cx.notify();
        })
        .detach();
        #[cfg(target_os = "linux")]
        let overview_delete_input =
            cx.new(|cx| SearchInput::with_path_placeholder(dark, "Exact confirmation text", cx));
        #[cfg(target_os = "linux")]
        cx.observe(&overview_delete_input, |_, _, cx| cx.notify())
            .detach();
        #[cfg(target_os = "linux")]
        let smart_input =
            cx.new(|cx| SearchInput::with_path_placeholder(dark, "/dev/sda or /dev/nvme0", cx));
        let cargo_name = cx.new(|cx| SearchInput::with_placeholder(dark, "e.g. pira.d", cx));
        let cargo_receipt =
            cx.new(|cx| SearchInput::with_placeholder(dark, "Paste a saved receipt", cx));
        let catalog_query =
            cx.new(|cx| SearchInput::with_placeholder(dark, "e.g. report or گزارش", cx));
        let catalog_store_input =
            cx.new(|cx| SearchInput::with_path_placeholder(dark, "Full path to a new folder", cx));
        cx.observe(&catalog_store_input, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&catalog_query, |this, _, cx| {
            this.saved_catalog.result = None;
            cx.notify();
        })
        .detach();
        cx.observe(&cargo_name, |_, _, cx| cx.notify()).detach();
        cx.observe(&cargo_receipt, |_, _, cx| cx.notify()).detach();
        #[cfg(target_os = "linux")]
        cx.observe(&smart_input, |this, _, cx| this.edit_smart_target(cx))
            .detach();
        cx.observe(&file_query, |this, field, cx| {
            let query = file_filter::normalized_query(field.read(cx).query());
            if query != this.query_value {
                this.query_value = query;
                this.queue_file_filter(file_filter::Trigger::Typing, cx);
            }
        })
        .detach();
        Self {
            page: Page::Overview,
            intro_skipped: crate::view::quick_start::intro_skipped(),
            quick_start: None,
            quick_start_close_focus: cx.focus_handle(),
            quick_start_switch_focus: cx.focus_handle(),
            quick_start_scan_focus: cx.focus_handle(),
            header_tooltips: Default::default(),
            appearance_tooltips: Default::default(),
            folder_tooltips: Default::default(),
            navigation_palette: None,
            dark,
            theme_mode: appearance.theme_mode,
            focus,
            bundled_fonts,
            ring_navigation: crate::folder_rings::Navigation::new(cx),
            motion: appearance.motion,
            motion_epoch: 0,
            modal_motion_epoch: 0,
            root: None,
            scan: None,
            storage_purpose: None,
            folders: None,
            folder_path: None,
            folder_trail: FolderTrail::default(),
            include_subfolders: false,
            file_inspection: None,
            largest_file_menu: None,
            file_location_menu_open: false,
            file_location_action_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            scan_coverage_dialog: None,
            scan_coverage_trigger_focus: cx.focus_handle(),
            overview_scan_issue_groups: [None; 3],
            #[cfg(target_os = "linux")]
            overview_trash: Default::default(),
            #[cfg(target_os = "linux")]
            overview_trash_cancel_focus: cx.focus_handle(),
            #[cfg(target_os = "linux")]
            overview_trash_confirm_focus: cx.focus_handle(),
            #[cfg(target_os = "linux")]
            overview_delete: Default::default(),
            #[cfg(target_os = "linux")]
            overview_delete_input,
            #[cfg(target_os = "linux")]
            overview_delete_cancel_focus: cx.focus_handle(),
            #[cfg(target_os = "linux")]
            overview_delete_action_focus: cx.focus_handle(),
            inspector_close_focus: cx.focus_handle(),
            inspector_copy_focus: cx.focus_handle(),
            inspector_preview_focus: cx.focus_handle(),
            inspector_archive_page_focus: [cx.focus_handle(), cx.focus_handle()],
            inspector_tab_focus: [cx.focus_handle(), cx.focus_handle()],
            folder_properties_focus: cx.focus_handle().tab_stop(true),
            inspector_epoch: 0,
            cleanup: None,
            cleanup_group_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            cleanup_purpose_focus: std::array::from_fn(|_| cx.focus_handle()),
            cleanup_purpose_clear_focus: cx.focus_handle(),
            remote: crate::remote_browser::RemoteBrowser::new(dark, cx),
            organizer: crate::organizer::Organizer::new(dark, cx),
            #[cfg(target_os = "linux")]
            manual_hold: crate::organizer_actions::Flow::new(
                dark,
                crate::organizer_actions::Purpose::Hold,
                cx,
            ),
            space_history: Default::default(),
            #[cfg(target_os = "linux")]
            history_capture: None,
            saved_catalog: SavedCatalog {
                root: None,
                store: None,
                query: catalog_query,
                store_input: catalog_store_input,
                store_form: false,
                store_review: None,
                store_pending: false,
                store_notice: None,
                category: None,
                size_bounds: (None, None),
                order: catalog::SearchOrder::Largest,
                persian: false,
                pending: false,
                refresh_confirm: false,
                refresh_rules: None,
                rules_notice: None,
                rules_loading: None,
                refreshing: None,
                refresh_activity: None,
                refresh_result: None,
                result: None,
            },
            saved_backup: crate::saved_backup::SavedBackup::new(dark, cx),
            cargo_name,
            cargo_receipt,
            recovery_pending: false,
            recovery_result: None,
            recovery_error: None,
            duplicates: None,
            duplicate_message: None,
            duplicate_job_active: false,
            duplicate_offsets: Vec::new(),
            #[cfg(target_os = "linux")]
            duplicate_review: crate::duplicate_review::State::new(cx),
            picker_open: false,
            compare_right: None,
            compare_exclusions: Vec::new(),
            compare_scope_dialog: None,
            compare_scope_focus: cx.focus_handle(),
            comparison: None,
            compare_filter: None,
            compare_filter_focus: std::array::from_fn(|_| cx.focus_handle()),
            file_order: TableOrder::new(FileColumn::Size, Direction::Descending),
            file_sort_focus: std::array::from_fn(|_| cx.focus_handle()),
            file_select_all_focus: cx.focus_handle(),
            file_query,
            query_value: String::new(),
            file_category: None,
            file_size_band: None,
            unclassified_filter: false,
            unclassified_focus: cx.focus_handle(),
            unclassified_clear_focus: cx.focus_handle(),
            size_band_focus: std::array::from_fn(|_| cx.focus_handle()),
            size_band_clear_focus: cx.focus_handle(),
            categories_open: false,
            category_focus: cx.focus_handle(),
            matched_files: None,
            filter_pending: false,
            filter_task: None,
            filter_cancel: None,
            filter_generation: Default::default(),
            compare_order: TableOrder::new(CompareColumn::Path, Direction::Ascending),
            compare_sort_focus: std::array::from_fn(|_| cx.focus_handle()),
            navigation_scroll: Default::default(),
            navigation_focus,
            files_scroll: UniformListScrollHandle::new(),
            overview_scroll: Default::default(),
            catalog_scroll: Default::default(),
            cleanup_scroll: Default::default(),
            file_selection: Default::default(),
            file_selection_epoch: 0,
            #[cfg(target_os = "linux")]
            live_browse: Default::default(),
            #[cfg(target_os = "linux")]
            live_query,
            compare_scroll: UniformListScrollHandle::new(),
            tools: None,
            tools_cancel: None,
            #[cfg(target_os = "linux")]
            package_inventory: Default::default(),
            #[cfg(any(target_os = "linux", windows, target_os = "macos"))]
            app_inventory: Default::default(),
            folder_volume: FolderVolume::default(),
            #[cfg(windows)]
            windows_health: Default::default(),
            #[cfg(target_os = "macos")]
            macos_health: Default::default(),
            #[cfg(target_os = "linux")]
            smart_input,
            #[cfg(target_os = "linux")]
            smart_manual: false,
            #[cfg(target_os = "linux")]
            smart_review: Default::default(),
            #[cfg(target_os = "linux")]
            smart_discovery: Default::default(),
            cancel: None,
            scan_activity: None,
            message: "Choose a location to begin. No background scanning.".into(),
        }
    }
    pub fn choose_catalog_location(&mut self, store: bool, cx: &mut Context<Self>) {
        if self.picker_open
            || self.saved_catalog.pending
            || self.saved_catalog.rules_loading.is_some()
            || self.saved_catalog.refreshing.is_some()
            || self.saved_catalog.store_pending
            || self.saved_catalog.store_form
        {
            return;
        }
        self.picker_open = true;
        cx.notify();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                if store {
                    "Select the private catalog store"
                } else {
                    "Select the indexed folder"
                }
                .into(),
            ),
        });
        cx.spawn(async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update(cx, |this, cx| {
                this.picker_open = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            if store {
                                this.saved_catalog.store = Some(path);
                            } else {
                                this.saved_catalog.root = Some(path);
                            }
                            this.saved_catalog.result = None;
                            this.saved_catalog.refresh_result = None;
                            this.saved_catalog.dismiss_refresh_review();
                            this.saved_catalog.store_notice = None;
                            this.saved_catalog.close_store_form();
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        this.message =
                            "Folder picker unavailable. You can launch with --catalog STORE FOLDER."
                                .into()
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Select the explicitly shown scan root, without reading or indexing it.
    pub fn use_catalog_scan_root(&mut self, shown_root: &Path, cx: &mut Context<Self>) {
        if self.page != Page::Catalog
            || self.picker_open
            || self.saved_catalog.pending
            || self.saved_catalog.rules_loading.is_some()
            || self.saved_catalog.refreshing.is_some()
            || self.saved_catalog.store_pending
            || self.saved_catalog.store_form
            || !self
                .scan
                .as_ref()
                .is_some_and(|scan| scan.root == shown_root)
        {
            return;
        }
        let model = &mut self.saved_catalog;
        model.root = Some(shown_root.to_path_buf());
        model.result = None;
        model.refresh_result = None;
        model.dismiss_refresh_review();
        model.store_notice = None;
        model.close_store_form();
        cx.notify();
    }

    pub fn open_catalog_store_form(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_catalog;
        if self.page != Page::Catalog
            || self.picker_open
            || model.pending
            || model.rules_loading.is_some()
            || model.refreshing.is_some()
            || model.store_pending
            || model.root.is_none()
        {
            return;
        }
        model.dismiss_refresh_review();
        model.store_notice = None;
        model
            .store_input
            .update(cx, |input, cx| input.set_exact_line("", cx));
        model.store_form = true;
        cx.notify();
    }

    pub fn review_new_catalog_store(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_catalog;
        if self.page != Page::Catalog
            || !model.store_form
            || model.store_review.is_some()
            || self.picker_open
            || model.pending
            || model.rules_loading.is_some()
            || model.refreshing.is_some()
            || model.store_pending
        {
            return;
        }
        let (Some(root), Some(path)) = (
            model.root.clone(),
            crate::catalog_store::proposed_path(model.store_input.read(cx).query()),
        ) else {
            return;
        };
        model.store_notice = None;
        model.store_review = Some(StoreReview { root, path });
        cx.notify();
    }

    pub fn create_reviewed_catalog_store(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_catalog;
        if self.page != Page::Catalog
            || !model.store_form
            || self.picker_open
            || model.pending
            || model.rules_loading.is_some()
            || model.refreshing.is_some()
            || model.store_pending
        {
            return;
        }
        let Some(StoreReview { root, path }) = model.store_review.take() else {
            return;
        };
        model.store_pending = true;
        let work = cx.background_spawn(async move { crate::catalog_store::create(&path, &root) });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_catalog;
                model.store_pending = false;
                model.store_notice = Some(match result {
                    Ok(store) => {
                        model.store = Some(store);
                        model.result = None;
                        model.refresh_result = None;
                        model.close_store_form();
                        "Empty store created. No index was built. Review a refresh separately to start scanning."
                    }
                    Err(error) => match error.kind() {
                        std::io::ErrorKind::AlreadyExists =>
                            "That path already exists. The existing item was not changed. Choose a new folder name.",
                        std::io::ErrorKind::NotFound =>
                            "The parent and indexed folder must already exist. No folders were created.",
                        std::io::ErrorKind::InvalidInput =>
                            "Choose a new folder under a real parent, not through a link or in place of the indexed folder.",
                        _ => "Could not create the store. Check that the parent folder is accessible and writable.",
                    },
                });
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub fn query_saved_catalog(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_catalog;
        if model.pending
            || model.rules_loading.is_some()
            || model.refreshing.is_some()
            || self.picker_open
            || model.store_form
            || model.store_pending
        {
            return;
        }
        let (Some(root), Some(store)) = (model.root.clone(), model.store.clone()) else {
            return;
        };
        let query = model.query.read(cx).query().to_owned();
        let mode = if model.persian {
            catalog::SearchMode::Persian
        } else {
            catalog::SearchMode::Literal
        };
        let options = catalog::SearchOptions {
            category: model.category,
            mode,
            min_bytes: model.size_bounds.0,
            max_bytes: model.size_bounds.1,
            order: model.order,
            ..Default::default()
        };
        model.result = None;
        model.pending = true;
        let expected_query = query.clone();
        let expected_root = root.clone();
        let expected_store = store.clone();
        let job = cx.background_spawn(async move {
            (|| {
                let root = std::path::absolute(root)?;
                let found = catalog::search_with_options(&store, &root, &query, options)?;
                Ok::<_, std::io::Error>((root, found))
            })()
            .map_err(|error| error.to_string())
        });
        cx.spawn(async move |weak, cx| {
            let outcome = job.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_catalog;
                model.pending = false;
                if model.query.read(cx).query() == expected_query
                    && model.root.as_ref() == Some(&expected_root)
                    && model.store.as_ref() == Some(&expected_store)
                    && model.size_bounds == (options.min_bytes, options.max_bytes)
                    && model.order == options.order
                    && model.category == options.category
                    && model.persian == (options.mode == catalog::SearchMode::Persian)
                {
                    model.result = Some(outcome);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    pub fn review_catalog_rules(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_catalog;
        if self.page != Page::Catalog
            || self.picker_open
            || model.pending
            || model.rules_loading.is_some()
            || model.refreshing.is_some()
            || model.store_form
            || model.store_pending
            || model.root.is_none()
            || model.store.is_none()
        {
            return;
        }
        model.dismiss_refresh_review();
        model.refresh_result = None;
        self.catalog_scroll.set_offset(gpui::point(px(0.), px(0.)));
        let token = Arc::new(());
        model.rules_loading = Some(token.clone());
        let job = cx.background_spawn(async {
            let config = dirs::config_dir().ok_or("Could not locate the rule settings folder.")?;
            let rules = pira_core::category_rules_store::load(&config).map_err(
                |_| "Could not read saved category rules. Review them in Organizer and try again.",
            )?;
            if rules.rules().is_empty() {
                return Err(
                    "No saved category rules. Add one in Organizer or use the built-in categories.",
                );
            }
            Ok::<_, &'static str>(rules)
        });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_catalog;
                if this.page != Page::Catalog
                    || !model
                        .rules_loading
                        .as_ref()
                        .is_some_and(|active| Arc::ptr_eq(active, &token))
                {
                    return;
                }
                model.rules_loading = None;
                match result {
                    Ok(rules) => {
                        model.refresh_rules = Some(rules);
                        model.refresh_confirm = true;
                    }
                    Err(message) => model.rules_notice = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn sample_catalog_activity(
        latest: Arc<Mutex<catalog::RefreshProgress>>,
        cx: &mut Context<Self>,
    ) {
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(180));
        cx.spawn(async move |weak, cx| {
            timer.await;
            let _ = weak.update(cx, |this, cx| {
                let Some(active) = this.saved_catalog.refresh_activity.as_mut() else {
                    return;
                };
                if !Arc::ptr_eq(&active.latest, &latest) {
                    return;
                }
                if let Ok(progress) = latest.try_lock()
                    && active.progress != *progress
                {
                    active.progress = *progress;
                    cx.notify();
                }
                Self::sample_catalog_activity(latest, cx);
            });
        })
        .detach();
    }

    pub fn start_catalog_refresh(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_catalog;
        if !model.refresh_confirm
            || model.pending
            || model.rules_loading.is_some()
            || model.refreshing.is_some()
            || self.picker_open
            || model.store_form
            || model.store_pending
        {
            return;
        }
        let (Some(root), Some(store)) = (model.root.clone(), model.store.clone()) else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let rules = model.refresh_rules.take();
        model.dismiss_refresh_review();
        model.refresh_result = None;
        model.refreshing = Some(cancel.clone());
        let latest = Arc::new(Mutex::new(catalog::RefreshProgress::default()));
        model.refresh_activity = Some(CatalogRefreshActivity {
            progress: catalog::RefreshProgress::default(),
            latest: Arc::clone(&latest),
        });
        Self::sample_catalog_activity(Arc::clone(&latest), cx);
        let job = cx.background_spawn(async move {
            refresh_selected_catalog(&store, &root, &cancel, rules.as_ref(), |progress| {
                if let Ok(mut latest) = latest.lock() {
                    *latest = progress;
                }
            })
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::Interrupted {
                    "Refresh cancelled. The previous catalog was not replaced.".into()
                } else {
                    format!("Refresh did not complete: {err}")
                }
            })
        });
        cx.spawn(async move |weak, cx| {
            let outcome = job.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_catalog;
                model.refreshing = None;
                model.refresh_activity = None;
                if outcome.is_ok() {
                    model.result = None;
                    #[cfg(target_os = "linux")]
                    {
                        model.store_notice = None;
                    }
                }
                model.refresh_result = Some(outcome);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn stop_catalog_refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.saved_catalog.refreshing {
            cancel.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    pub fn recover_cargo(
        &mut self,
        target: PathBuf,
        action: RecoveryAction,
        cx: &mut Context<Self>,
    ) {
        if !cfg!(target_os = "linux")
            || self.recovery_pending
            || self.root.as_ref() != Some(&target)
        {
            return;
        }
        if let RecoveryAction::Quarantine(name, token, _) = &action
            && (!matches!(&self.recovery_result, Some((path, RecoveryOutcome::Review { name: reviewed, token: approval, .. })) if *path == target && reviewed == name && approval == token)
                || self.cargo_name.read(cx).query().trim() != name)
        {
            return;
        }
        self.recovery_pending = true;
        self.recovery_error = None;
        let root = target.clone();
        let work = cx.background_spawn(async move { recovery_operation(&root, action) });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                this.recovery_pending = false;
                match result {
                    Ok(outcome) => this.recovery_result = Some((target, outcome)),
                    Err(err) => this.recovery_error = Some((target, err.to_string())),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn choose_volume_folder(&mut self, cx: &mut Context<Self>) {
        if !health::SUPPORTED
            || self.cancel.is_some()
            || self.picker_open
            || self.compare_scope_dialog.is_some()
        {
            return;
        }
        self.folder_volume.picker_error = false;
        self.picker_open = true;
        cx.notify();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose folder to read filesystem space".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.picker_open = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.folder_volume.select(path);
                            this.read_capacity(cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => this.folder_volume.picker_error = true,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn read_capacity(&mut self, cx: &mut Context<Self>) {
        let Some((path, generation)) = self.folder_volume.begin(self.root.as_deref()) else {
            return;
        };
        let job = cx.background_spawn(async move {
            health::capacity(&path).map_err(|error| error.to_string())
        });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |this, cx| {
                if this.folder_volume.finish(generation, result) {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    pub fn invalidate_organizer_paths(&mut self, local: bool, compare: bool, catalog: bool) {
        if local {
            self.scan = None;
            self.storage_purpose = None;
            self.file_size_band = None;
            self.unclassified_filter = false;
            self.history_capture = None;
            self.folders = None;
            self.ring_navigation.reset();
            self.folder_path = None;
            self.folder_trail = FolderTrail::default();
            self.include_subfolders = false;
            self.file_inspection = None;
            self.cleanup = None;
            self.duplicates = None;
            self.duplicate_message = None;
            self.duplicate_offsets.clear();
            self.duplicate_review.reset();
            self.invalidate_file_filter();
            self.matched_files = None;
            self.file_order = TableOrder::new(FileColumn::Size, Direction::Descending);
            self.files_scroll = UniformListScrollHandle::new();
        }
        if compare {
            self.comparison = None;
            self.compare_filter = None;
            self.compare_order = TableOrder::new(CompareColumn::Path, Direction::Ascending);
            self.compare_scroll = UniformListScrollHandle::new();
        }
        if catalog {
            self.saved_catalog.result = None;
            self.saved_catalog.refresh_result = None;
            self.saved_catalog.refresh_confirm = false;
            self.saved_catalog.store_notice = Some(
                "File names may have changed. Refresh this saved catalog explicitly before relying on its paths.",
            );
        }
        if local || compare {
            self.message = "Earlier path results were cleared. Explicitly rescan or compare for current names.".into();
        }
    }

    pub fn hold_panel_active(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.page == Page::Cleanup && (self.manual_hold.open || !self.manual_hold.editable())
        }
        #[cfg(not(target_os = "linux"))]
        false
    }

    fn sample_scan_activity(latest: Arc<Mutex<ScanActivitySnapshot>>, cx: &mut Context<Self>) {
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(180));
        cx.spawn(async move |weak, cx| {
            timer.await;
            let _ = weak.update(cx, |this, cx| {
                let Some(active) = this.scan_activity.as_mut() else {
                    return;
                };
                // A timer started for an older scan cannot publish into a newer one.
                if !Arc::ptr_eq(&active.latest, &latest) {
                    return;
                }
                if let Ok(latest) = latest.try_lock()
                    && active.snapshot != *latest
                {
                    active.snapshot = *latest;
                    cx.notify();
                }
                Self::sample_scan_activity(latest, cx);
            });
        })
        .detach();
    }

    pub fn scan_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.cancel.is_some() || self.compare_scope_dialog.is_some() {
            return;
        }
        #[cfg(target_os = "linux")]
        self.live_browse.close();
        self.root = Some(root.clone());
        self.largest_file_menu = None;
        self.file_location_menu_open = false;
        self.file_selection = Default::default();
        self.scan_coverage_dialog = None;
        self.overview_scan_issue_groups = [None; 3];
        #[cfg(target_os = "linux")]
        {
            self.overview_trash.reset_for_scan();
            self.overview_delete.reset_for_scan();
        }
        self.folder_volume.scan_root_changed();
        self.scan = None;
        // The previous tall results view may have been scrolled far down.
        // Show the new live activity from its beginning, not the old offset.
        self.overview_scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.cleanup_scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.storage_purpose = None;
        self.file_size_band = None;
        self.unclassified_filter = false;
        #[cfg(target_os = "linux")]
        {
            self.history_capture = None;
        }
        self.folders = None;
        self.ring_navigation.reset();
        self.folder_path = None;
        self.folder_trail = FolderTrail::default();
        self.include_subfolders = false;
        self.invalidate_file_filter();
        self.matched_files = None;
        self.file_order = TableOrder::new(FileColumn::Size, Direction::Descending);
        self.files_scroll = UniformListScrollHandle::new();
        self.file_inspection = None;
        self.cleanup = None;
        self.duplicates = None;
        self.duplicate_message = None;
        self.duplicate_offsets.clear();
        #[cfg(target_os = "linux")]
        self.duplicate_review.reset();
        self.compare_right = None;
        self.compare_exclusions.clear();
        self.compare_scope_dialog = None;
        self.comparison = None;
        self.compare_filter = None;
        self.compare_order = TableOrder::new(CompareColumn::Path, Direction::Ascending);
        self.compare_scroll = UniformListScrollHandle::new();
        self.message = "Scanning selected location…".into();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        let latest = Arc::new(Mutex::new(ScanActivitySnapshot::default()));
        self.scan_activity = Some(ScanActivity {
            snapshot: ScanActivitySnapshot::default(),
            latest: Arc::clone(&latest),
        });
        Self::sample_scan_activity(Arc::clone(&latest), cx);
        let job = cx.background_spawn(async move {
            let observe = |progress| {
                if let Ok(mut latest) = latest.lock() {
                    *latest = ScanActivitySnapshot::observe(progress);
                }
            };
            #[cfg(target_os = "linux")]
            let scanned =
                pira_core::history::scan_for_history_with_progress(&root, &cancel, observe);
            #[cfg(not(target_os = "linux"))]
            let scanned = pira_core::scan::scan_with_progress(
                &root,
                &ScanOptions::default(),
                &cancel,
                observe,
            )
            .map(|s| (s, ()));
            scanned.map(|(s, capture)| {
                use crate::storage_purpose::{PurposeState, native_scope};
                let (purpose, p) = if s.cancelled || cancel.load(Ordering::Relaxed) {
                    (PurposeState::Stopped, None)
                } else {
                    if let Ok(mut latest) = latest.lock() {
                        latest.stage = ScanStage::Analyzing;
                    }
                    let (scope, origin) = native_scope();
                    match pira_core::storage_roles::role_summary_and_plan(&s, &scope) {
                        Ok((summary, cleanup_plan)) => {
                            let ready = prepare_cleanup(&s, &cancel, |_| {
                                crate::cleanup_review::CleanupReview::with_purpose(
                                    cleanup_plan,
                                    &summary.candidate_roles,
                                )
                            });
                            let state = if ready.is_some() {
                                PurposeState::Ready(
                                    crate::storage_purpose::PurposeSummary::from_summary(
                                        summary, origin,
                                    ),
                                )
                            } else {
                                PurposeState::Stopped
                            };
                            (state, ready)
                        }
                        Err(_) => {
                            let ready = prepare_cleanup(&s, &cancel, |scan| {
                                crate::cleanup_review::CleanupReview::new(plan::propose(scan))
                            });
                            (
                                if ready.is_some() {
                                    PurposeState::Unavailable
                                } else {
                                    PurposeState::Stopped
                                },
                                ready,
                            )
                        }
                    }
                };
                if let Ok(mut latest) = latest.lock() {
                    latest.stage = ScanStage::BuildingFolders;
                }
                let folders = Arc::new(Folders::from_scan(&s));
                (Arc::new(s), p, folders, capture, purpose)
            })
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.cancel = None;
                this.scan_activity = None;
                match result {
                    Ok((s, p, folders, capture, purpose)) => {
                        #[cfg(target_os = "linux")]
                        {
                            this.history_capture = capture.map(Arc::new);
                        }
                        #[cfg(not(target_os = "linux"))]
                        let () = capture;
                        this.message = if s.cancelled {
                            format!(
                                "Scan stopped · partial results · {} files · {} folders",
                                s.files.len(),
                                s.directories,
                            )
                        } else if s.truncated || s.error_count > 0 {
                            format!(
                                "Partial scan · {} errors · {} files",
                                s.error_count,
                                s.files.len()
                            )
                        } else {
                            format!(
                                "Scan complete · {} files · {} folders",
                                s.files.len(),
                                s.directories
                            )
                        };
                        this.scan = Some(s);
                        this.storage_purpose = Some(purpose);
                        this.folders = Some(folders);
                        this.filter_files(cx);
                        this.cleanup = p;
                    }
                    Err(e) => this.message = format!("Scan failed: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub fn choose(&mut self, cx: &mut Context<Self>) {
        if self.cancel.is_some() || self.picker_open || self.compare_scope_dialog.is_some() {
            return;
        }
        self.picker_open = true;
        cx.notify();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose a folder to scan".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.picker_open = false;
                cx.notify();
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.scan_root(path, cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        this.message =
                            "Folder picker unavailable. Launch Pira with a folder path.".into();
                    }
                }
            });
        })
        .detach();
    }
    pub(crate) fn duplicate_search_active(&self) -> bool {
        self.duplicate_job_active
    }

    pub fn find_duplicates(&mut self, cx: &mut Context<Self>) {
        if self.cancel.is_some() {
            return;
        }
        let Some(s) = self.scan.clone() else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        self.duplicate_job_active = true;
        self.duplicate_message = Some("Searching for duplicate files…".into());
        self.duplicates = None;
        self.duplicate_offsets.clear();
        #[cfg(target_os = "linux")]
        self.duplicate_review.reset();
        let job = cx.background_spawn(async move {
            let outcome = duplicate::find_duplicates(&s, &cancel);
            let mut offsets = Vec::with_capacity(outcome.groups.len() + 1);
            offsets.push(0);
            for group in &outcome.groups {
                offsets.push(offsets.last().copied().unwrap_or(0) + 1 + group.paths.len());
            }
            (outcome, offsets)
        });
        cx.spawn(async move |this, cx| {
            let (result, offsets) = job.await;
            let _ = this.update(cx, |this, cx| {
                this.cancel = None;
                this.duplicate_job_active = false;
                this.duplicate_message = Some(if result.cancelled {
                    "Duplicate search cancelled. No partial results shown.".into()
                } else if !result.scan_complete || !result.errors.is_empty() {
                    format!(
                        "Partial duplicate search · {} groups · {} hash errors",
                        result.groups.len(),
                        result.errors.len()
                    )
                } else {
                    format!(
                        "Duplicate search complete · {} matching groups",
                        result.groups.len()
                    )
                });
                this.duplicates = Some(result);
                this.duplicate_offsets = offsets;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub fn choose_compare_folder(&mut self, cx: &mut Context<Self>) {
        if self.cancel.is_some() || self.picker_open || self.compare_scope_dialog.is_some() {
            return;
        }
        let Some(left) = self.root.clone() else {
            return;
        };
        self.picker_open = true;
        cx.notify();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select the folder to compare".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.picker_open = false;
                cx.notify();
                match result {
                    Ok(Ok(Some(paths))) if this.root.as_ref() == Some(&left) => {
                        if let Some(right) = paths.into_iter().next() {
                            this.compare_folders(left, right, cx);
                        }
                    }
                    Ok(Ok(_)) => {}
                    _ => {
                        this.message = "Could not open the folder picker.".into();
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn compare_folders(
        &mut self,
        left: PathBuf,
        right: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if self.cancel.is_some() || self.compare_scope_dialog.is_some() {
            return;
        }
        self.comparison = None;
        self.compare_filter = None;
        self.compare_order = TableOrder::new(CompareColumn::Path, Direction::Ascending);
        self.compare_scroll = UniformListScrollHandle::new();
        if self.compare_right.as_ref() != Some(&right) {
            self.compare_exclusions.clear();
        }
        self.compare_right = Some(right.clone());
        let exclusions = self.compare_exclusions.clone();
        self.message = "Comparing folder inventories…".into();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        let job_cancel = cancel.clone();
        let job = cx.background_spawn(async move {
            compare::report_with_exclusions(&left, &right, &exclusions, &job_cancel)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.cancel = None;
                if cancel.load(Ordering::Relaxed) {
                    this.message = "Comparison cancelled.".into();
                } else {
                    match result {
                        Ok(report) => {
                            this.message = format!(
                                "Compared {} file paths · no changes made",
                                report.entries.len()
                            );
                            this.comparison = Some(Arc::new(report));
                        }
                        Err(error) => this.message = format!("Comparison failed: {error}"),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn set_files_folder(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.folder_path == path
            || path.as_ref().is_some_and(|path| {
                self.folders
                    .as_ref()
                    .and_then(|index| index.get(path))
                    .is_none()
            })
        {
            return;
        }
        self.folder_trail.visit(self.folder_path.clone());
        self.apply_files_folder(path, cx);
    }

    pub fn step_files_folder(&mut self, direction: FolderStep, cx: &mut Context<Self>) {
        if let Some(path) = self.folder_trail.step(direction, self.folder_path.clone()) {
            self.apply_files_folder(path, cx);
        }
    }

    fn apply_files_folder(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.file_inspection = None;
        self.folder_path = path;
        if self.folder_path.is_none() {
            self.include_subfolders = false;
        }
        self.files_scroll
            .scroll_to_item_strict(0, ScrollStrategy::Top);
        self.filter_files(cx);
        cx.notify();
    }

    pub fn files_in_folder(&self) -> Option<&crate::folders::Folder> {
        self.folders.as_ref()?.get(self.folder_path.as_deref()?)
    }

    pub fn toggle_file_subfolders(&mut self, cx: &mut Context<Self>) {
        if self.folder_path.is_some() {
            self.include_subfolders = !self.include_subfolders;
            self.file_inspection = None;
            self.filter_files(cx);
        }
    }

    pub fn files_folder_up(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.folder_path.as_deref().and_then(Path::parent) {
            self.set_files_folder(Some(path.to_owned()), cx);
        }
    }

    /// Open one whole-scan size band. The summary counts refer to all indexed
    /// files, so reset the independent path and category filters at this entry.
    pub(crate) fn apply_size_band(
        &mut self,
        band: file_filter::SizeBand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.folder_path.is_some() {
            self.folder_trail.visit(self.folder_path.clone());
        }
        self.folder_path = None;
        self.include_subfolders = false;
        self.file_inspection = None;
        self.categories_open = false;
        self.file_category = None;
        self.file_size_band = Some(band);
        self.unclassified_filter = false;
        self.query_value.clear();
        self.file_query
            .update(cx, |field, cx| field.reset(window, cx));
        self.filter_files(cx);
        window.focus(&self.size_band_clear_focus, cx);
    }

    pub(crate) fn clear_size_band(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_size_band = None;
        self.filter_files(cx);
        window.focus(&self.file_query.read(cx).focus_handle(cx), cx);
    }

    /// Open exactly the unclassified members of the current whole-scan
    /// inventory. Like the size drilldown, start without independent filters.
    pub(crate) fn apply_unclassified_filter(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.unclassified_membership().is_none() {
            return;
        }
        if self.folder_path.is_some() {
            self.folder_trail.visit(self.folder_path.clone());
        }
        self.folder_path = None;
        self.include_subfolders = false;
        self.file_inspection = None;
        self.categories_open = false;
        self.file_category = None;
        self.file_size_band = None;
        self.unclassified_filter = true;
        // Preserve the existing sort preference, including a pending sort.
        self.query_value.clear();
        self.file_query
            .update(cx, |field, cx| field.reset(window, cx));
        self.filter_files(cx);
        window.focus(&self.unclassified_clear_focus, cx);
    }

    pub(crate) fn clear_unclassified_filter(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.unclassified_filter = false;
        self.filter_files(cx);
        window.focus(&self.file_query.read(cx).focus_handle(cx), cx);
    }

    pub(crate) fn unclassified_membership(&self) -> Option<Arc<[bool]>> {
        let crate::storage_purpose::PurposeState::Ready(summary) = self.storage_purpose.as_ref()?
        else {
            return None;
        };
        (summary.unclassified.len() == self.scan.as_ref()?.files.len())
            .then(|| Arc::clone(&summary.unclassified))
    }

    pub fn filter_files(&mut self, cx: &mut Context<Self>) {
        self.queue_file_filter(file_filter::Trigger::Action, cx);
    }

    pub fn clear_file_search(&mut self, window: &Window, cx: &mut Context<Self>) {
        // Match the next field notification first so Clear cannot enqueue a second,
        // debounced request that would supersede this immediate action.
        self.query_value.clear();
        self.file_query
            .update(cx, |field, cx| field.reset(window, cx));
        self.filter_files(cx);
    }

    fn invalidate_file_filter(&mut self) -> u64 {
        if let Some(cancel) = self.filter_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.filter_task = None;
        self.filter_pending = false;
        self.filter_generation.next()
    }

    fn queue_file_filter(&mut self, trigger: file_filter::Trigger, cx: &mut Context<Self>) {
        self.file_selection = Default::default();
        self.largest_file_menu = None;
        self.file_location_menu_open = false;
        let generation = self.invalidate_file_filter();
        let Some(scan) = self.scan.clone() else {
            return;
        };
        if self.query_value.is_empty()
            && self.file_category.is_none()
            && self.folder_path.is_none()
            && self.file_size_band.is_none()
            && !self.unclassified_filter
        {
            self.matched_files = None;
            self.files_scroll
                .scroll_to_item_strict(0, ScrollStrategy::Top);
            cx.notify();
            return;
        }
        let membership = if self.unclassified_filter {
            let Some(membership) = self.unclassified_membership() else {
                self.matched_files = Some(Vec::new());
                cx.notify();
                return;
            };
            Some(membership)
        } else {
            None
        };
        self.filter_pending = true;
        let folder = self.folder_path.clone().zip(self.folders.clone());
        let include_subfolders = self.include_subfolders;
        if folder.is_some() || self.file_size_band.is_some() || self.unclassified_filter {
            self.matched_files = Some(Vec::new());
        }
        let column = self.file_order.column;
        let direction = self.file_order.direction;
        let query = self.query_value.clone();
        let category = self.file_category;
        let band = self.file_size_band;
        let order = self.file_order.indices();
        let timer = trigger
            .debounce()
            .map(|delay| cx.background_executor().timer(delay));
        let cancel = Arc::new(AtomicBool::new(false));
        self.filter_cancel = Some(cancel.clone());
        let job = cx.background_spawn(async move {
            if let Some(timer) = timer {
                timer.await;
            }
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            if let Some((path, folders)) = folder {
                if let Some(folder) = folders.get(&path) {
                    let mut matches = if include_subfolders {
                        file_filter::matching_candidates_by_size_cancellable(
                            &scan,
                            folders.subtree_file_indices(&path),
                            &query,
                            category,
                            band,
                            &cancel,
                        )
                    } else {
                        file_filter::matching_indices_by_size_cancellable(
                            &scan,
                            Some(&folder.files),
                            &query,
                            category,
                            band,
                            &cancel,
                        )
                    }?;
                    if cancel.load(Ordering::Relaxed) {
                        return None;
                    }
                    if let Some(membership) = membership.as_deref()
                        && !crate::storage_purpose::retain_unclassified(
                            &mut matches,
                            membership,
                            &cancel,
                        )
                    {
                        return None;
                    }
                    table_order::sort_file_subset(&scan.files, &mut matches, column, direction);
                    return (!cancel.load(Ordering::Relaxed)).then_some(matches);
                }
                return Some(Vec::new());
            }
            let mut matches = file_filter::matching_indices_by_size_cancellable(
                &scan,
                order.as_deref().map(Vec::as_slice),
                &query,
                category,
                band,
                &cancel,
            )?;
            if let Some(membership) = membership.as_deref()
                && !crate::storage_purpose::retain_unclassified(&mut matches, membership, &cancel)
            {
                return None;
            }
            (!cancel.load(Ordering::Relaxed)).then_some(matches)
        });
        self.filter_task = Some(cx.spawn(async move |weak, cx| {
            let indices = job.await;
            let _ = weak.update(cx, |this, cx| {
                // Both new requests and invalidations advance the generation.
                // A result from a previous scan, folder, category, or query cannot publish.
                if !this.filter_generation.is_current(generation) {
                    return;
                }
                this.filter_pending = false;
                this.filter_cancel = None;
                let Some(indices) = indices else {
                    cx.notify();
                    return;
                };
                this.matched_files = Some(indices);
                this.files_scroll
                    .scroll_to_item_strict(0, ScrollStrategy::Top);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn visible_file_count(&self, scan: &Scan) -> usize {
        self.matched_files
            .as_ref()
            .map_or(scan.files.len(), Vec::len)
    }

    pub fn browsing_live(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.live_browse.active()
        }
        #[cfg(not(target_os = "linux"))]
        false
    }

    pub fn visible_file_index(&self, index: usize) -> Option<usize> {
        match &self.matched_files {
            Some(indices) => indices.get(index).copied(),
            None => self.file_order.visible_index(index),
        }
    }

    pub fn sort_files(&mut self, column: FileColumn, cx: &mut Context<Self>) {
        let Some(scan) = self.scan.clone() else {
            return;
        };
        if self.file_order.pending || scan.files.is_empty() {
            return;
        }
        let initial = if matches!(column, FileColumn::Size | FileColumn::Modified) {
            Direction::Descending
        } else {
            Direction::Ascending
        };
        self.file_selection = Default::default();
        self.largest_file_menu = None;
        self.file_location_menu_open = false;
        self.invalidate_file_filter();
        let direction = self.file_order.next_direction(column, initial);
        self.file_order.pending = true;
        let rows = scan.clone();
        let job =
            cx.background_spawn(
                async move { table_order::sort_files(&rows.files, column, direction) },
            );
        cx.spawn(async move |weak, cx| {
            let indices = job.await;
            let _ = weak.update(cx, |this, cx| {
                if this
                    .scan
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &scan))
                {
                    this.file_order.apply(column, direction, indices);
                    this.filter_files(cx);
                    this.files_scroll
                        .scroll_to_item_strict(0, ScrollStrategy::Top);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn sort_comparison(&mut self, column: CompareColumn, cx: &mut Context<Self>) {
        let initial = if column == CompareColumn::Sizes {
            Direction::Descending
        } else {
            Direction::Ascending
        };
        let direction = self.compare_order.next_direction(column, initial);
        self.update_comparison_order(column, direction, self.compare_filter, cx);
    }

    pub fn toggle_compare_filter(&mut self, status: compare::Difference, cx: &mut Context<Self>) {
        let filter = if self.compare_filter == Some(status) {
            None
        } else {
            Some(status)
        };
        self.update_comparison_order(
            self.compare_order.column,
            self.compare_order.direction,
            filter,
            cx,
        );
    }

    pub fn clear_compare_filter(&mut self, cx: &mut Context<Self>) {
        self.update_comparison_order(
            self.compare_order.column,
            self.compare_order.direction,
            None,
            cx,
        );
    }

    fn update_comparison_order(
        &mut self,
        column: CompareColumn,
        direction: Direction,
        filter: Option<compare::Difference>,
        cx: &mut Context<Self>,
    ) {
        let Some(comparison) = self.comparison.clone() else {
            return;
        };
        if self.compare_order.pending || comparison.entries.is_empty() {
            return;
        }
        self.compare_order.pending = true;
        let rows = comparison.clone();
        let job = cx.background_spawn(async move {
            table_order::sort_comparison(&rows.entries, column, direction, filter)
        });
        cx.spawn(async move |weak, cx| {
            let indices = job.await;
            let _ = weak.update(cx, |this, cx| {
                if this
                    .comparison
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &comparison))
                {
                    this.compare_filter = filter;
                    this.compare_order.apply(column, direction, indices);
                    this.compare_scroll
                        .scroll_to_item_strict(0, ScrollStrategy::Top);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn rescan(&mut self, cx: &mut Context<Self>) {
        if self.cancel.is_some() || self.picker_open || self.compare_scope_dialog.is_some() {
            return;
        }
        let Some(left) = self.root.clone() else {
            return;
        };
        if self.page == Page::Compare
            && let Some(right) = self.compare_right.clone()
        {
            self.compare_folders(left, right, cx);
        } else {
            self.scan_root(left, cx);
        }
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode, window: &mut Window, cx: &mut Context<Self>) {
        if mode == self.theme_mode {
            return;
        }
        self.theme_mode = mode;
        self.apply_palette(mode.is_dark(window.appearance()), cx);
        self.save_appearance(cx);
    }

    pub fn toggle_motion(&mut self, cx: &mut Context<Self>) {
        self.motion = !self.motion;
        self.save_appearance(cx);
    }

    fn apply_palette(&mut self, dark: bool, cx: &mut Context<Self>) {
        if dark == self.dark {
            return;
        }
        self.dark = dark;
        #[cfg(target_os = "linux")]
        {
            self.app_inventory.set_dark(dark, cx);
            self.package_inventory.set_dark(dark, cx);
        }
        if let Some(state) = &self.navigation_palette {
            state.query.update(cx, |input, cx| {
                input.dark = dark;
                cx.notify();
            });
        }
        if let Some(state) = &self.compare_scope_dialog {
            state.input.update(cx, |input, cx| {
                input.dark = dark;
                cx.notify();
            });
        }
        for input in [
            &self.file_query,
            #[cfg(target_os = "linux")]
            &self.live_query,
            &self.remote.input,
            &self.remote.bookmark_name,
            &self.remote.listing_query,
            &self.remote.server_host,
            &self.remote.server_user,
            &self.remote.server_port,
            &self.cargo_name,
            &self.cargo_receipt,
            &self.saved_catalog.query,
            &self.saved_catalog.store_input,
            &self.organizer.prefix,
            &self.organizer.first,
            &self.organizer.rule_suffix,
            &self.saved_backup.target,
            &self.saved_backup.source,
            &self.saved_backup.schedule.at,
            &self.saved_backup.schedule.offset,
            #[cfg(target_os = "linux")]
            &self.smart_input,
            #[cfg(target_os = "linux")]
            &self.organizer.actions.receipt_input,
            #[cfg(target_os = "linux")]
            &self.manual_hold.receipt_input,
            #[cfg(target_os = "linux")]
            &self.overview_delete_input,
        ] {
            input.update(cx, |field, cx| {
                field.dark = dark;
                cx.notify();
            });
        }
        cx.notify();
    }

    fn save_appearance(&mut self, cx: &mut Context<Self>) {
        let value = crate::appearance::Appearance {
            theme_mode: self.theme_mode,
            motion: self.motion,
        };
        if crate::appearance::save(value).is_err() {
            self.message = "Appearance changed for this session; could not save it.".into();
        }
        cx.notify();
    }

    pub(crate) fn check_optional_tools(&mut self, cx: &mut Context<Self>) {
        if self.tools_cancel.is_some() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.tools_cancel = Some(Arc::clone(&cancel));
        self.tools = None;
        let job = cx.background_spawn(async move { providers::review(&cancel) });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |this, cx| {
                let cancelled = this
                    .tools_cancel
                    .take()
                    .is_some_and(|flag| flag.load(Ordering::Relaxed));
                if !cancelled && !result.cancelled && this.page == Page::Tools {
                    this.tools = Some(result);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn leave_optional_tools(&mut self) {
        if let Some(cancel) = &self.tools_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        self.tools = None;
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = &self.cancel {
            c.store(true, Ordering::Relaxed);
            if self.duplicate_job_active {
                self.duplicate_message = Some("Cancelling duplicate search…".into());
            } else {
                self.message = "Cancelling…".into();
            }
            cx.notify();
        }
    }
}
pub fn run() {
    enum Launch {
        Organizer(crate::organizer::Selection),
        #[cfg(target_os = "linux")]
        OrganizerReceipt(PathBuf),
        #[cfg(target_os = "linux")]
        HoldFile(PathBuf),
        #[cfg(target_os = "linux")]
        HoldReceipt(PathBuf),
        History(PathBuf, PathBuf),
        Health,
        Overview(Option<PathBuf>),
        Compare(PathBuf, PathBuf),
        Remote(PathBuf, PathBuf),
        Catalog(PathBuf, PathBuf),
        Backups(PathBuf, PathBuf),
    }
    let mut args = std::env::args_os().skip(1);
    let launch = match args.next() {
        #[cfg(windows)]
        Some(flag) if flag == "--transfer-explorer-file" => {
            let Some(path) = crate::windows_explorer::one_explorer_file(args) else {
                eprintln!(
                    "Pira Transfer requires a single existing Explorer file on a drive-letter path without reparse points."
                );
                std::process::exit(2);
            };
            crate::view::transfer_window::run(std::iter::once(path.into_os_string()));
            return;
        }
        Some(flag) if flag == "--transfer" => {
            crate::view::transfer_window::run(args);
            return;
        }
        Some(flag) if flag == "--health" => {
            if args.next().is_some() {
                eprintln!("Usage: pira-desktop --health");
                std::process::exit(2);
            }
            Launch::Health
        }

        #[cfg(target_os = "linux")]
        Some(flag) if flag == "--hold-file" || flag == "--hold-receipt" => {
            match (args.next(), args.next()) {
                (Some(path), None) if flag == "--hold-file" => Launch::HoldFile(path.into()),
                (Some(folder), None) => Launch::HoldReceipt(folder.into()),
                _ => {
                    eprintln!("Usage: pira-desktop --hold-file PATH | --hold-receipt FOLDER");
                    std::process::exit(2);
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        Some(flag) if flag == "--hold-file" || flag == "--hold-receipt" => {
            eprintln!("Desktop manual hold currently requires Linux.");
            std::process::exit(2);
        }
        #[cfg(target_os = "linux")]
        Some(flag) if flag == "--organize-receipt" => match (args.next(), args.next()) {
            (Some(folder), None) => Launch::OrganizerReceipt(folder.into()),
            _ => {
                eprintln!("Usage: pira-desktop --organize-receipt FOLDER");
                std::process::exit(2);
            }
        },
        #[cfg(not(target_os = "linux"))]
        Some(flag) if flag == "--organize-receipt" => {
            eprintln!("Desktop Organizer receipts currently require Linux.");
            std::process::exit(2);
        }
        Some(flag) if flag == "--organize" => {
            let folder = args.next().map(PathBuf::from);
            let files = args
                .map(|arg| arg.into_string())
                .collect::<Result<Vec<_>, _>>();
            match (folder, files) {
                (Some(folder), Ok(files)) if !files.is_empty() && files.len() <= 256 => {
                    Launch::Organizer(crate::organizer::Selection { folder, files })
                }
                _ => {
                    eprintln!("Usage: pira-desktop --organize FOLDER FILE...");
                    std::process::exit(2);
                }
            }
        }
        Some(flag)
            if flag == "--remote"
                || flag == "--compare"
                || flag == "--catalog"
                || flag == "--backup"
                || flag == "--history" =>
        {
            match (args.next(), args.next(), args.next()) {
                (Some(a), Some(b), None) if flag == "--remote" => {
                    Launch::Remote(a.into(), b.into())
                }
                (Some(a), Some(b), None) if flag == "--catalog" => {
                    Launch::Catalog(a.into(), b.into())
                }
                (Some(a), Some(b), None) if flag == "--history" => {
                    Launch::History(a.into(), b.into())
                }
                (Some(a), Some(b), None) if flag == "--backup" => {
                    Launch::Backups(a.into(), b.into())
                }
                (Some(a), Some(b), None) => Launch::Compare(a.into(), b.into()),
                _ => {
                    eprintln!(
                        "Usage: pira-desktop [FOLDER] | --health | --compare LEFT RIGHT | --remote CONFIG KNOWN_HOSTS | --catalog STORE FOLDER | --backup REPOSITORY PASSWORD_FILE | --history STORE FOLDER"
                    );
                    std::process::exit(2);
                }
            }
        }
        path => Launch::Overview(path.map(PathBuf::from)),
    };
    gpui_platform::application()
        .with_assets(crate::brand::BrandAssets)
        .run(move |cx: &mut App| {
            crate::view::bind(cx);
            crate::search_input::bind(cx);
            let bundled_fonts = crate::typography::load(cx);
            let bounds = Bounds::centered(None, size(px(1160.), px(800.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(850.), px(550.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Pira".into()),
                        appears_transparent: false,
                        traffic_light_position: None,
                    }),
                    app_id: Some("io.github.sudosz.pira".into()),
                    ..Default::default()
                },
                move |window, cx| {
                    cx.new(|cx| {
                        let focus = cx.focus_handle();
                        window.focus(&focus, cx);
                        let mut app =
                            Workspace::new(bundled_fonts, focus, window.appearance(), window, cx);
                        cx.observe_window_appearance(window, |app, window, cx| {
                            if app.theme_mode == ThemeMode::System {
                                app.apply_palette(
                                    ThemeMode::System.is_dark(window.appearance()),
                                    cx,
                                );
                            }
                        })
                        .detach();
                        match launch {
                            Launch::Health => {
                                app.page = Page::Health;
                                #[cfg(target_os = "linux")]
                                app.find_smart_devices(cx);
                            }
                            Launch::History(store, scope) => {
                                app.page = Page::History;
                                app.space_history.store = Some(store);
                                app.space_history.scope = Some(scope);
                            }
                            #[cfg(target_os = "linux")]
                            Launch::HoldFile(path) => {
                                app.page = Page::Cleanup;
                                app.manual_hold.hold_selection = Some(path);
                            }
                            #[cfg(target_os = "linux")]
                            Launch::HoldReceipt(folder) => {
                                app.page = Page::Cleanup;
                                app.manual_hold.open = true;
                                app.manual_hold.receipt_folder = Some(folder);
                            }
                            #[cfg(target_os = "linux")]
                            Launch::OrganizerReceipt(folder) => {
                                app.page = Page::Organizer;
                                app.organizer.actions.open = true;
                                app.organizer.actions.receipt_folder = Some(folder);
                            }
                            Launch::Organizer(selection) => {
                                app.page = Page::Organizer;
                                app.organizer.selection = Some(selection);
                            }
                            Launch::Remote(config, pins) => {
                                app.page = Page::Remote;
                                app.remote.setup = Some(crate::remote_browser::Setup::Import);
                                app.remote.config = Some(config);
                                app.remote.pins = Some(pins);
                            }
                            Launch::Compare(left, right) => {
                                app.page = Page::Compare;
                                app.root = Some(left.clone());
                                app.compare_folders(left, right, cx);
                            }
                            Launch::Overview(Some(path)) => app.scan_root(path, cx),
                            Launch::Overview(None) => {}
                            Launch::Backups(repository, password) => {
                                app.page = Page::Backups;
                                app.saved_backup.repository = Some(repository);
                                app.saved_backup.password = Some(password);
                            }
                            Launch::Catalog(store, root) => {
                                app.page = Page::Catalog;
                                app.saved_catalog.store = Some(store);
                                app.saved_catalog.root = Some(root);
                            }
                        }
                        app
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

#[cfg(test)]
mod stopped_cleanup_tests {
    use super::*;
    use std::{cell::Cell, fs};

    #[test]
    fn scan_activity_observer_reports_actual_walk_boundary() {
        let progress = ScanProgress {
            files: 12,
            directories: 3,
            logical_bytes: 1234,
            errors: 1,
            walk_finished: false,
        };
        let reading = ScanActivitySnapshot::observe(progress);
        assert_eq!(reading.stage, ScanStage::Reading);
        assert_eq!(reading.progress, progress);
        let finished = ScanProgress {
            walk_finished: true,
            ..progress
        };
        let preparing = ScanActivitySnapshot::observe(finished);
        assert_eq!(preparing.stage, ScanStage::PreparingInventory);
        assert_eq!(preparing.progress, finished);
        assert_ne!(reading, preparing);
    }

    #[test]
    fn stopped_inventory_is_kept_without_entering_the_cleanup_planner() {
        let root = tempfile::tempdir().unwrap();
        for path in [
            "project/Cargo.toml",
            "project/target/debug/crate.d",
            "project/target/debug/deps/hash.d",
            "ordinary.txt",
        ] {
            let file = root.path().join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"synthetic fixture").unwrap();
        }
        let cancel = AtomicBool::new(false);
        let complete =
            pira_core::scan::scan(root.path(), &ScanOptions::default(), &cancel).unwrap();
        let mut stopped = complete.clone();
        stopped.cancelled = true;

        let planner_calls = Cell::new(0);
        let planner = |scan: &Scan| {
            planner_calls.set(planner_calls.get() + 1);
            plan::propose(scan)
        };
        assert!(prepare_cleanup(&stopped, &cancel, planner).is_none());
        assert_eq!(stopped.files.len(), 4);
        cancel.store(true, Ordering::Relaxed);
        assert!(prepare_cleanup(&complete, &cancel, planner).is_none());
        assert_eq!(planner_calls.get(), 0);

        cancel.store(false, Ordering::Relaxed);
        let review = prepare_cleanup(&complete, &cancel, planner).unwrap();
        assert_eq!(planner_calls.get(), 1);
        assert_eq!(review.candidates.len(), 2);
        assert!(review.scan_complete);
        assert!(!review.executable);
    }
}

#[cfg(test)]
mod catalog_view_tests {
    use super::*;

    #[test]
    fn cancelled_desktop_refresh_preserves_saved_results() {
        let area = tempfile::tempdir().unwrap();
        let root = area.path().join("root");
        let store = area.path().join("store");
        std::fs::create_dir(&root).unwrap();
        let builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder.create(&store).unwrap();
        std::fs::write(root.join("original.txt"), b"old").unwrap();
        let cancel = AtomicBool::new(false);
        let first = refresh_selected_catalog(&store, &root, &cancel, None, |_| {}).unwrap();
        assert_eq!(first.entries, 1);
        std::fs::write(root.join("new.txt"), b"new").unwrap();
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            refresh_selected_catalog(&store, &root, &cancel, None, |_| {})
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::Interrupted
        );
        let result = catalog::search(&store, &root, "", None, 50).unwrap();
        assert_eq!(result.matches.len(), 1);
        assert_eq!(result.matches[0].relative_path, "original.txt");
    }

    #[test]
    fn clipboard_keeps_each_exact_path_and_rejects_escape() {
        let root = std::env::current_dir().unwrap();
        let first = catalog_clipboard_path(&root, "کوییز-۱.pdf").unwrap();
        let second = catalog_clipboard_path(&root, "كوييز-۱.pdf").unwrap();
        assert_eq!(Path::new(&first), root.join("کوییز-۱.pdf"));
        assert_eq!(Path::new(&second), root.join("كوييز-۱.pdf"));
        assert_ne!(first, second);
        assert!(catalog_clipboard_path(&root, "../outside.txt").is_none());
        assert!(catalog_clipboard_path(&root, root.to_str().unwrap()).is_none());
        assert!(catalog_clipboard_path(&root, "").is_none());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod recovery_tests {
    use super::{RecoveryAction, RecoveryOutcome, recovery_operation};
    use std::fs;

    #[test]
    fn recovery_is_read_first_and_no_overwrite_even_after_reopening() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let profile = root.join("target/debug");
        fs::create_dir_all(&profile).unwrap();
        fs::create_dir(root.join("src")).unwrap();
        let manifest = root.join("Cargo.toml");
        let source = root.join("src/lib.rs");
        fs::write(&manifest, b"[workspace]\n").unwrap();
        fs::write(&source, b"pub fn keep() {}\n").unwrap();
        fs::write(
            root.join("target/CACHEDIR.TAG"),
            b"Signature: 8a477f597d28d172789f06886806bc55\n",
        )
        .unwrap();
        fs::write(profile.join(".cargo-lock"), b"").unwrap();
        let artifact = profile.join("fixture.d");
        fs::write(&artifact, b"dep-info").unwrap();

        let RecoveryOutcome::Review { name, token, bytes } =
            recovery_operation(root, RecoveryAction::Review("fixture.d".into())).unwrap()
        else {
            panic!("expected review")
        };
        assert_eq!(bytes, 8);
        assert!(!profile.join(".pira-quarantine").exists());
        assert_eq!(fs::read(&artifact).unwrap(), b"dep-info");

        let RecoveryOutcome::Quarantined { receipt, bytes } =
            recovery_operation(root, RecoveryAction::Quarantine(name, token, bytes)).unwrap()
        else {
            panic!("expected quarantine")
        };
        assert_eq!(bytes, 8);
        assert!(!artifact.exists());

        fs::write(&artifact, b"new artifact").unwrap();
        let err = recovery_operation(root, RecoveryAction::Restore(receipt.clone()))
            .err()
            .unwrap();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&artifact).unwrap(), b"new artifact");
        assert_eq!(
            fs::read(
                profile
                    .join(".pira-quarantine")
                    .join(&receipt)
                    .join("payload")
            )
            .unwrap(),
            b"dep-info"
        );
        fs::rename(&artifact, root.join("saved")).unwrap();
        assert!(matches!(
            recovery_operation(root, RecoveryAction::Restore(receipt)).unwrap(),
            RecoveryOutcome::Restored
        ));
        assert_eq!(fs::read(&artifact).unwrap(), b"dep-info");
        assert_eq!(fs::read(root.join("saved")).unwrap(), b"new artifact");
        assert_eq!(fs::read(source).unwrap(), b"pub fn keep() {}\n");
        assert_eq!(fs::read(manifest).unwrap(), b"[workspace]\n");
    }
}
