//! Desktop state for one explicit, bounded review of live files.
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context, FocusHandle, ScrollHandle};
use pira_core::duplicate::{self, Group, KeeperReview};
use std::{
    io,
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub const GROUPS_PER_PAGE: usize = 5;
pub const FILES_PER_PAGE: usize = 4;
// Keep the controls inside the stricter Linux provider's existing bounds.
pub const MAX_CANDIDATES: usize = 7;
pub const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Default)]
pub struct Selection {
    pub group: usize,
    pub file_page: usize,
    pub keeper: Option<usize>,
    pub candidates: Vec<usize>,
}

impl Selection {
    fn choose_keeper(&mut self, index: usize) -> bool {
        if self.keeper == Some(index) {
            return false;
        }
        self.candidates.retain(|&candidate| candidate != index);
        self.keeper = Some(index);
        true
    }

    fn toggle_candidate(&mut self, index: usize) -> bool {
        if self.keeper.is_none() || self.keeper == Some(index) {
            return false;
        }
        match self.candidates.binary_search(&index) {
            Ok(position) => {
                self.candidates.remove(position);
            }
            Err(position) if self.candidates.len() < MAX_CANDIDATES => {
                self.candidates.insert(position, index)
            }
            Err(_) => return false,
        }
        true
    }

    pub fn addable_on_page(&self, root: &Path, group: &Group) -> Vec<usize> {
        if self.keeper.is_none() || !eligible(group) {
            return Vec::new();
        }
        let start = self.file_page.saturating_mul(FILES_PER_PAGE);
        (start..start.saturating_add(FILES_PER_PAGE).min(group.paths.len()))
            .filter(|&index| {
                self.keeper != Some(index)
                    && self.candidates.binary_search(&index).is_err()
                    && relative_path(root, &group.paths[index]).is_some()
            })
            .take(MAX_CANDIDATES.saturating_sub(self.candidates.len()))
            .collect()
    }

    fn clear_candidates(&mut self) -> bool {
        if self.candidates.is_empty() {
            return false;
        }
        self.candidates.clear();
        true
    }

    fn request(&self, root: &Path, group: &Group) -> Option<Request> {
        if self.candidates.is_empty() || self.candidates.len() > MAX_CANDIDATES || !eligible(group)
        {
            return None;
        }
        let keeper = self.keeper?;
        if self.candidates.contains(&keeper) {
            return None;
        }
        Some(Request {
            root: root.to_owned(),
            keeper: relative_path(root, group.paths.get(keeper)?)?.to_owned(),
            candidates: self
                .candidates
                .iter()
                .map(|&i| relative_path(root, group.paths.get(i)?).map(Path::to_owned))
                .collect::<Option<_>>()?,
            expected_hash: group.hash.clone(),
        })
    }
}

pub(crate) struct DuplicateTrashRequest {
    pub root: PathBuf,
    pub keeper: PathBuf,
    pub candidate: PathBuf,
    pub hash: String,
    pub bytes: u64,
}

struct Request {
    root: PathBuf,
    keeper: PathBuf,
    candidates: Vec<PathBuf>,
    expected_hash: String,
}

pub fn relative_path<'a>(root: &Path, path: &'a Path) -> Option<&'a Path> {
    let relative = path.strip_prefix(root).ok()?;
    (!relative.as_os_str().is_empty()
        && relative.to_str().is_some()
        && relative
            .components()
            .all(|c| matches!(c, Component::Normal(_))))
    .then_some(relative)
}

pub fn eligible(group: &Group) -> bool {
    (1..=MAX_FILE_BYTES).contains(&group.bytes_per_file)
}

pub enum Outcome {
    Verified(KeeperReview),
    Changed,
    Unsupported,
    Unavailable,
    Cancelled,
}

impl Outcome {
    pub fn copyable_report(&self) -> Option<String> {
        let Self::Verified(report) = self else {
            return None;
        };
        // The review is a receipt of a past check, never an action plan.
        if report.removal_authorized {
            return None;
        }
        serde_json::to_string_pretty(report).ok()
    }
}

impl From<io::Result<KeeperReview>> for Outcome {
    fn from(result: io::Result<KeeperReview>) -> Self {
        match result {
            Ok(review) => Self::Verified(review),
            Err(error) => match error.kind() {
                io::ErrorKind::InvalidData
                | io::ErrorKind::NotFound
                | io::ErrorKind::UnexpectedEof => Self::Changed,
                io::ErrorKind::Unsupported => Self::Unsupported,
                _ => Self::Unavailable,
            },
        }
    }
}

#[derive(Default)]
struct Worker(Option<Arc<AtomicBool>>);

impl Worker {
    fn begin(&mut self) -> Option<Arc<AtomicBool>> {
        if self.0.is_some() {
            return None;
        }
        let token = Arc::new(AtomicBool::new(false));
        self.0 = Some(token.clone());
        Some(token)
    }

    fn cancel(&self) {
        if let Some(job) = &self.0 {
            job.store(true, Ordering::Relaxed);
        }
    }

    // None means this callback does not own the active worker. Some(false)
    // means this worker finished, but its result must never be displayed.
    fn finish(&mut self, token: &Arc<AtomicBool>) -> Option<bool> {
        if !self.0.as_ref().is_some_and(|job| Arc::ptr_eq(job, token)) {
            return None;
        }
        self.0 = None;
        Some(!token.load(Ordering::Relaxed))
    }
}

pub struct State {
    pub group_page: usize,
    pub selection: Option<Selection>,
    pub focus: FocusHandle,
    pub scroll: ScrollHandle,
    pub outcome: Option<Outcome>,
    // Keep this token until the worker returns, even when discarded. This
    // prevents rapidly switching groups from queuing overlapping disk reads.
    worker: Worker,
}

impl State {
    pub fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            group_page: 0,
            selection: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            outcome: None,
            worker: Worker::default(),
        }
    }

    pub fn working(&self) -> bool {
        self.worker.0.is_some()
    }

    pub fn cancelling(&self) -> bool {
        self.worker
            .0
            .as_ref()
            .is_some_and(|job| job.load(Ordering::Relaxed))
    }

    pub fn dismiss(&mut self) {
        self.worker.cancel();
        self.scroll.set_offset(gpui::Point::default());
        self.selection = None;
        self.outcome = None;
    }

    pub fn reset(&mut self) {
        self.dismiss();
        self.group_page = 0;
    }

    fn finish(&mut self, token: &Arc<AtomicBool>, on_page: bool, result: Outcome) -> bool {
        let Some(publish) = self.worker.finish(token) else {
            return false;
        };
        if on_page && publish && self.selection.is_some() {
            self.outcome = Some(result);
        }
        true
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.worker.cancel();
    }
}

impl Workspace {
    fn duplicate_group(&self, group: usize) -> Option<&Group> {
        let data = self.duplicates.as_ref()?;
        if data.cancelled || self.page != Page::Duplicates || self.scan.is_none() {
            return None;
        }
        data.groups.get(group)
    }

    /// A single explicitly clicked, non-keeper candidate; never derive a
    /// removal list from the byte-check selection or a previous receipt.
    pub(crate) fn duplicate_trash_request(
        &self,
        group: usize,
        index: usize,
    ) -> Option<DuplicateTrashRequest> {
        if self.duplicate_review.working()
            || self.overview_trash.duplicate_review_pending()
            || self.cancel.is_some()
            || self.picker_open
            || self.modal_open()
        {
            return None;
        }
        let selection = self
            .duplicate_review
            .selection
            .as_ref()
            .filter(|s| s.group == group)?;
        let data = self
            .duplicate_group(group)
            .filter(|group| eligible(group))?;
        let keeper = selection.keeper?;
        if keeper == index {
            return None;
        }
        let root = &self.scan.as_ref()?.root;
        let source = data.paths.get(index)?;
        if duplicate::protected_trash_candidate(source) {
            return None;
        }
        Some(DuplicateTrashRequest {
            root: root.clone(),
            keeper: relative_path(root, data.paths.get(keeper)?)?.to_owned(),
            candidate: relative_path(root, source)?.to_owned(),
            hash: data.hash.clone(),
            bytes: data.bytes_per_file,
        })
    }

    pub fn open_duplicate_group(&mut self, group: usize, cx: &mut Context<Self>) -> bool {
        if self.duplicate_group(group).is_none() {
            return false;
        }
        self.duplicate_review.dismiss();
        self.duplicate_review.selection = Some(Selection {
            group,
            ..Selection::default()
        });
        cx.notify();
        true
    }

    pub fn select_duplicate_file(
        &mut self,
        group: usize,
        index: usize,
        keeper: bool,
        cx: &mut Context<Self>,
    ) {
        if self.duplicate_review.working() {
            return;
        }
        let Some(data) = self.duplicate_group(group).filter(|group| eligible(group)) else {
            return;
        };
        let Some(path) = data.paths.get(index) else {
            return;
        };
        if self
            .scan
            .as_ref()
            .and_then(|scan| relative_path(&scan.root, path))
            .is_none()
        {
            return;
        }
        let Some(selection) = self
            .duplicate_review
            .selection
            .as_mut()
            .filter(|s| s.group == group)
        else {
            return;
        };
        let changed = if keeper {
            selection.choose_keeper(index)
        } else {
            selection.toggle_candidate(index)
        };
        if changed {
            self.duplicate_review.outcome = None;
            cx.notify();
        }
    }

    pub fn add_duplicate_page(&mut self, cx: &mut Context<Self>) {
        if self.duplicate_review.working() {
            return;
        }
        let Some(selection) = self.duplicate_review.selection.as_ref() else {
            return;
        };
        let Some(group) = self.duplicate_group(selection.group) else {
            return;
        };
        let Some(scan) = &self.scan else {
            return;
        };
        let addable = selection.addable_on_page(&scan.root, group);
        if addable.is_empty() {
            return;
        }
        let Some(selection) = self.duplicate_review.selection.as_mut() else {
            return;
        };
        for index in addable {
            selection.toggle_candidate(index);
        }
        self.duplicate_review.outcome = None;
        cx.notify();
    }

    pub fn clear_duplicate_candidates(&mut self, cx: &mut Context<Self>) {
        if self.duplicate_review.working() || self.page != Page::Duplicates {
            return;
        }
        if self
            .duplicate_review
            .selection
            .as_mut()
            .is_some_and(Selection::clear_candidates)
        {
            self.duplicate_review.outcome = None;
            cx.notify();
        }
    }

    pub fn start_duplicate_review(&mut self, cx: &mut Context<Self>) -> bool {
        if self.duplicate_review.working() || self.cancel.is_some() || self.picker_open {
            return false;
        }
        let Some(request) = self
            .duplicate_review
            .selection
            .as_ref()
            .and_then(|selection| {
                let scan = self.scan.as_ref()?;
                selection.request(&scan.root, self.duplicate_group(selection.group)?)
            })
        else {
            return false;
        };
        let Some(token) = self.duplicate_review.worker.begin() else {
            return false;
        };
        self.duplicate_review.outcome = None;
        self.duplicate_review
            .scroll
            .set_offset(gpui::Point::default());
        let worker_token = token.clone();
        let task = cx.background_spawn(async move {
            Outcome::from(duplicate::review_keeper(
                &request.root,
                &request.keeper,
                &request.candidates,
                &request.expected_hash,
                &worker_token,
            ))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                if this
                    .duplicate_review
                    .finish(&token, this.page == Page::Duplicates, result)
                {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
        true
    }

    pub fn cancel_duplicate_review(&mut self, cx: &mut Context<Self>) {
        self.duplicate_review.worker.cancel();
        self.duplicate_review.outcome = Some(Outcome::Cancelled);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_is_explicit_disjoint_and_bounded() {
        let mut selection = Selection::default();
        assert!(!selection.toggle_candidate(1));
        assert!(selection.choose_keeper(1));
        assert!(!selection.toggle_candidate(1));
        for index in 2..=8 {
            assert!(selection.toggle_candidate(index));
        }
        assert!(!selection.toggle_candidate(9));
        assert!(selection.choose_keeper(2));
        assert!(!selection.candidates.contains(&2));
        assert!(!selection.candidates.contains(&1));
        assert!(selection.toggle_candidate(9));
        assert!(selection.toggle_candidate(9));
        assert_eq!(selection.candidates, (3..=8).collect::<Vec<_>>());
    }

    #[test]
    fn page_selection_only_adds_visible_safe_paths_within_limit() {
        let root = Path::new("/fixture");
        let group = Group {
            bytes_per_file: 5,
            hash: "a".repeat(64),
            paths: [
                "keep",
                "one",
                "two",
                "three",
                "four",
                "../outside",
                "six",
                "seven",
                "eight",
                "nine",
            ]
            .map(|name| root.join(name))
            .into(),
        };
        let mut selection = Selection::default();
        assert!(selection.addable_on_page(root, &group).is_empty());
        selection.choose_keeper(0);
        selection.toggle_candidate(1);
        assert_eq!(selection.addable_on_page(root, &group), [2, 3]);
        selection.file_page = 1;
        assert_eq!(selection.addable_on_page(root, &group), [4, 6, 7]);
        for index in [2, 3, 4, 6, 7] {
            assert!(selection.toggle_candidate(index));
        }
        selection.file_page = 2;
        assert_eq!(selection.addable_on_page(root, &group), [8]);
        selection.toggle_candidate(8);
        assert!(selection.addable_on_page(root, &group).is_empty());
        assert!(selection.clear_candidates());
        assert_eq!(selection.keeper, Some(0));
        assert_eq!(selection.addable_on_page(root, &group), [8, 9]);
        assert!(!selection.clear_candidates());
        selection.file_page = usize::MAX;
        assert!(selection.addable_on_page(root, &group).is_empty());
    }

    #[test]
    fn copied_review_contains_exact_checked_paths_and_no_removal_approval() {
        let report = |removal_authorized| KeeperReview {
            state: "review_only",
            root: PathBuf::from("/fixture"),
            keeper: PathBuf::from("notes/گزارش.pdf"),
            byte_equal_to_keeper: vec![PathBuf::from("backup\ncopy.pdf")],
            bytes_per_file: 5,
            candidate_group_hash: "a".repeat(64),
            removal_authorized,
        };
        assert!(Outcome::Changed.copyable_report().is_none());
        assert!(Outcome::Cancelled.copyable_report().is_none());
        assert!(Outcome::Verified(report(true)).copyable_report().is_none());
        let report: serde_json::Value =
            serde_json::from_str(&Outcome::Verified(report(false)).copyable_report().unwrap())
                .unwrap();
        assert_eq!(report["keeper"], "notes/گزارش.pdf");
        assert_eq!(report["byte_equal_to_keeper"][0], "backup\ncopy.pdf");
        assert_eq!(report["removal_authorized"], false);
    }

    #[test]
    fn cancelled_or_stale_workers_cannot_publish_or_overlap() {
        let mut worker = Worker::default();
        let first = worker.begin().unwrap();
        worker.cancel();
        assert!(worker.begin().is_none(), "cancelled I/O is still draining");
        assert_eq!(worker.finish(&first), Some(false));
        let second = worker.begin().unwrap();
        assert_eq!(worker.finish(&first), None);
        assert!(worker.begin().is_none());
        assert_eq!(worker.finish(&second), Some(true));
    }

    #[test]
    fn request_carries_only_explicit_exact_paths_and_original_hash() {
        let root = Path::new("/fixture");
        let group = Group {
            bytes_per_file: 5,
            hash: "a".repeat(64),
            paths: ["first", "notes/گزارش.pdf", "copy.pdf", "../outside"]
                .map(|name| root.join(name))
                .into(),
        };
        let mut selection = Selection::default();
        assert!(selection.request(root, &group).is_none());
        selection.choose_keeper(1);
        selection.toggle_candidate(2);
        let request = selection.request(root, &group).unwrap();
        assert_eq!(request.keeper, Path::new("notes/گزارش.pdf"));
        assert_eq!(request.candidates, [PathBuf::from("copy.pdf")]);
        assert_eq!(request.expected_hash, group.hash);
        selection.toggle_candidate(3);
        assert!(selection.request(root, &group).is_none());
        assert!(relative_path(root, Path::new("/other/outside")).is_none());
    }
}
