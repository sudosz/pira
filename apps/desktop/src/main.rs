#![forbid(unsafe_code)]
mod appearance;
mod brand;
mod catalog_store;
mod cleanup_review;
#[cfg(target_os = "linux")]
mod duplicate_review;
mod file_filter;
mod folder_rings;
mod folders;
mod organizer;
#[cfg(target_os = "linux")]
mod organizer_actions;
#[cfg(target_os = "linux")]
mod organizer_group;
#[cfg(target_os = "linux")]
mod organizer_impact;
mod remote_bookmarks;
mod remote_browser;
mod ring_math;
mod saved_backup;
mod search_input;
#[cfg(target_os = "linux")]
mod smart_discovery;
#[cfg(target_os = "linux")]
mod smart_review;
mod space_history;
mod storage_purpose;
mod table_order;
mod treemap;
mod typography;
mod view;
#[cfg(windows)]
mod windows_explorer;
mod workspace;
fn main() {
    workspace::run();
}
