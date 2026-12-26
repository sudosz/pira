//! Bounded, read-only cleanup review over the completed inventory. Never a move plan.
use pira_core::{
    plan::{Candidate, CandidateKind, CleanupPlan},
    storage_roles::StorageRole,
};
use std::{cmp::Reverse, collections::BinaryHeap, sync::Arc};

const LIMIT: usize = 50;
pub const FILTERS: [&str; 7] = [
    "All suggestions",
    "Cargo",
    "CPython",
    "npm",
    "Vite",
    "Ruff",
    "pytest",
];

/// Explain the planner's recorded match, without inspecting the file again.
/// Neither the evidence nor the size is authorization to remove the file.
pub fn candidate_evidence(candidate: &Candidate) -> &'static str {
    match candidate.kind {
        CandidateKind::Cargo => {
            "Cargo .d record under target/debug or target/release; project Cargo.toml was indexed, not read."
        }
        CandidateKind::PythonBytecode => "CPython .pyc filename in __pycache__.",
        CandidateKind::NpmContent => "Digest-shaped path in npm’s _cacache/content-v2 layout.",
        CandidateKind::VitePrebundle => {
            "Direct .js/.js.map in default Vite deps cache; project package.json, cache package.json and _metadata.json were indexed, not read."
        }
        CandidateKind::RuffCache => {
            "Numeric versioned Ruff cache key; project config, CACHEDIR.TAG and .gitignore were indexed, not read."
        }
        CandidateKind::PytestCache => {
            "Direct pytest nodeids/lastfailed in .pytest_cache/v/cache; project configuration and cache marker names were indexed, not read."
        }
        // Not desktop suggestions. Keep the planner's cautious wording if the
        // presentation is ever reused for another review.
        CandidateKind::FirefoxHttp | CandidateKind::CacheDirectory => candidate.reason,
    }
}

fn group(kind: CandidateKind) -> Option<usize> {
    match kind {
        CandidateKind::Cargo => Some(1),
        CandidateKind::PythonBytecode => Some(2),
        CandidateKind::NpmContent => Some(3),
        CandidateKind::VitePrebundle => Some(4),
        CandidateKind::RuffCache => Some(5),
        CandidateKind::PytestCache => Some(6),
        CandidateKind::FirefoxHttp | CandidateKind::CacheDirectory => None,
    }
}

#[derive(Default)]
pub struct Group {
    pub count: usize,
    pub bytes: u64,
    pub rows: Vec<usize>,
}

/// Percentage of all visible candidate logical bytes (not disk capacity or
/// reclaimable space). Saturating totals and an all-zero inventory cannot
/// truthfully express a proportional share.
pub fn group_share(bytes: u64, total: u64) -> Option<(f32, String)> {
    if total == 0 || total == u64::MAX || bytes > total {
        return None;
    }
    Some((
        (bytes as f64 / total as f64) as f32,
        crate::folders::indexed_share(bytes, total),
    ))
}

#[derive(Clone, Copy, Default)]
pub enum Impact {
    #[default]
    Idle,
    Loading,
    Finished(Option<pira_core::cleanup_impact::SpaceImpact>),
}

pub struct CleanupReview {
    pub plan: CleanupPlan,
    pub groups: [Group; FILTERS.len()],
    pub selected: usize,
    purpose_groups: [Group; StorageRole::ALL.len()],
    pub purpose_filter: Option<StorageRole>,
    pub shown_path: Option<usize>,
    pub copied_path: bool,
    pub summary_copied: bool,
    pub path_epoch: u64,
    pub impact: Impact,
    instance: Arc<()>,
}

impl CleanupReview {
    pub fn new(plan: CleanupPlan) -> Self {
        Self::with_purpose(plan, &[])
    }

    pub fn with_purpose(plan: CleanupPlan, candidate_roles: &[StorageRole]) -> Self {
        let mut purpose_groups: [Group; StorageRole::ALL.len()] =
            std::array::from_fn(|_| Group::default());
        let mut purpose_heaps: [BinaryHeap<_>; StorageRole::ALL.len()] =
            std::array::from_fn(|_| BinaryHeap::new());
        let mut groups = std::array::from_fn(|_| Group::default());
        let mut heaps: [BinaryHeap<_>; FILTERS.len()] = std::array::from_fn(|_| BinaryHeap::new());
        for (index, item) in plan.candidates.iter().enumerate() {
            let Some(bucket) = group(item.kind) else {
                continue;
            };
            for bucket in [0, bucket] {
                add_rank(&mut groups[bucket], &mut heaps[bucket], item, index);
            }
            if candidate_roles.len() == plan.candidates.len()
                && let Some(role @ (StorageRole::DeveloperArtifact | StorageRole::CacheLocation)) =
                    candidate_roles.get(index).copied()
            {
                add_rank(
                    &mut purpose_groups[role.index()],
                    &mut purpose_heaps[role.index()],
                    item,
                    index,
                );
            }
        }
        for (group, heap) in purpose_groups.iter_mut().zip(purpose_heaps) {
            group.rows = heap
                .into_sorted_vec()
                .into_iter()
                .map(|Reverse((_, Reverse(index)))| index)
                .collect();
        }
        for (group, heap) in groups.iter_mut().zip(heaps) {
            group.rows = heap
                .into_sorted_vec()
                .into_iter()
                .map(|Reverse((_, Reverse(index)))| index)
                .collect();
        }
        Self {
            plan,
            groups,
            selected: 0,
            purpose_groups,
            purpose_filter: None,
            shown_path: None,
            copied_path: false,
            summary_copied: false,
            path_epoch: 0,
            impact: Impact::Idle,
            instance: Arc::new(()),
        }
    }

    /// A report of all desktop-visible groups, not the currently displayed
    /// first 50 rows. It contains no root, file paths or arbitrary rule text.
    pub fn shareable_summary(&self) -> String {
        fn bytes(value: u64) -> String {
            if value == u64::MAX {
                format!("at least {value}")
            } else {
                value.to_string()
            }
        }

        let mut report = format!(
            "Pira cleanup suggestions (review only)\nScan: {}\nExcluded folders: {}\nDesktop suggestions: {}\nCandidate logical bytes: {}\n",
            if self.plan.scan_complete {
                "complete within scanned scope"
            } else {
                "partial; unvisited files unknown"
            },
            self.plan.excluded_directories,
            self.groups[0].count,
            bytes(self.groups[0].bytes),
        );
        for (name, group) in FILTERS.iter().zip(&self.groups).skip(1) {
            report.push_str(&format!(
                "{name}: {} {}, {} logical bytes\n",
                group.count,
                if group.count == 1 { "file" } else { "files" },
                bytes(group.bytes)
            ));
        }
        report.push_str("No files selected or removed by this review. Logical bytes are not guaranteed reclaimable space.\n");
        report
    }

    pub fn summary_identity(&self) -> std::sync::Weak<()> {
        Arc::downgrade(&self.instance)
    }

    pub fn copy_summary_if_current(&mut self, identity: &std::sync::Weak<()>) -> Option<String> {
        if !identity
            .upgrade()
            .is_some_and(|old| Arc::ptr_eq(&old, &self.instance))
        {
            return None;
        }
        self.summary_copied = true;
        Some(self.shareable_summary())
    }

    pub fn purpose_count(&self, role: StorageRole) -> usize {
        self.purpose_groups[role.index()].count
    }

    pub fn active_group(&self) -> &Group {
        self.purpose_filter
            .map_or(&self.groups[self.selected], |role| {
                &self.purpose_groups[role.index()]
            })
    }

    fn reset_details(&mut self) {
        self.shown_path = None;
        self.copied_path = false;
        self.impact = Impact::Idle;
        self.path_epoch = self.path_epoch.wrapping_add(1);
    }

    pub fn select_purpose(&mut self, role: StorageRole) -> bool {
        if self.purpose_count(role) == 0 {
            return false;
        }
        self.reset_details();
        self.purpose_filter = Some(role);
        true
    }

    pub fn clear_purpose(&mut self) {
        self.reset_details();
        self.purpose_filter = None;
        self.selected = 0;
    }

    pub fn select(&mut self, index: usize) {
        if self.groups.get(index).is_some_and(|group| group.count > 0) {
            if self.selected != index || self.purpose_filter.is_some() {
                self.reset_details();
            }
            self.purpose_filter = None;
            self.selected = index;
        }
    }

    pub fn toggle_path(&mut self, index: usize) {
        if self.active_group().rows.contains(&index) {
            self.shown_path = (self.shown_path != Some(index)).then_some(index);
            self.copied_path = false;
            self.path_epoch = self.path_epoch.wrapping_add(1);
            self.impact = Impact::Idle;
        }
    }
}

type RankHeap = BinaryHeap<Reverse<(u64, Reverse<usize>)>>;

fn add_rank(group: &mut Group, ranks: &mut RankHeap, item: &Candidate, index: usize) {
    group.count += 1;
    group.bytes = group.bytes.saturating_add(item.logical_bytes);
    let rank = (item.logical_bytes, Reverse(index));
    if ranks.len() < LIMIT {
        ranks.push(Reverse(rank));
    } else if ranks.peek().is_some_and(|worst| rank > worst.0) {
        ranks.pop();
        ranks.push(Reverse(rank));
    }
}

pub fn inspect_impact(
    this: &mut crate::workspace::Workspace,
    index: usize,
    cx: &mut gpui::Context<crate::workspace::Workspace>,
) {
    use gpui::AppContext as _;
    let Some(review) = this.cleanup.as_mut() else {
        return;
    };
    if review.shown_path != Some(index) || !matches!(review.impact, Impact::Idle) {
        return;
    }
    let Some(candidate) = review.plan.candidates.get(index) else {
        return;
    };
    let (path, root, kind, bytes) = (
        candidate.path.clone(),
        review.plan.root.clone(),
        candidate.kind,
        candidate.logical_bytes,
    );
    let epoch = review.path_epoch;
    let instance = review.instance.clone();
    review.impact = Impact::Loading;
    cx.notify();
    let work_path = path.clone();
    let read = cx.background_spawn(async move {
        pira_core::cleanup_impact::inspect(&root, &work_path, kind, bytes)
    });
    cx.spawn(async move |owner, cx| {
        let result = read.await;
        let _ = owner.update(cx, |this, cx| {
            let Some(review) = this.cleanup.as_mut() else {
                return;
            };
            if Arc::ptr_eq(&review.instance, &instance)
                && review.path_epoch == epoch
                && review.shown_path == Some(index)
                && matches!(review.impact, Impact::Loading)
                && review
                    .plan
                    .candidates
                    .get(index)
                    .is_some_and(|candidate| candidate.path == path)
            {
                review.impact = Impact::Finished(result);
                cx.notify();
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use pira_core::classify::Category;

    #[test]
    fn recognized_files_show_rule_evidence_not_a_removal_approval() {
        use pira_core::{
            plan::propose,
            scan::{ScanOptions, scan},
        };
        use std::{fs, sync::atomic::AtomicBool};

        let root = tempfile::tempdir().unwrap();
        let npm = format!(
            "home/.npm/_cacache/content-v2/sha256/ab/cd/{}",
            "0".repeat(60)
        );
        let expected = [
            (
                "project/target/debug/deps/crate.d",
                "Cargo .d record under target/debug or target/release; project Cargo.toml was indexed, not read.",
            ),
            (
                "project/__pycache__/sample.cpython-313.pyc",
                "CPython .pyc filename in __pycache__.",
            ),
            (
                npm.as_str(),
                "Digest-shaped path in npm’s _cacache/content-v2 layout.",
            ),
        ];
        for path in expected.iter().map(|(path, _)| *path).chain([
            "project/Cargo.toml",
            "unrelated/target/debug/deps/lookalike.d",
            "project/sibling.cpython-313.pyc",
            "home/.npm/_cacache/content-v2/sha256/ab/cd/not-a-digest",
        ]) {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"test fixture").unwrap();
        }
        let scan = scan(
            root.path(),
            &ScanOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let review = CleanupReview::new(propose(&scan));
        assert!(!review.plan.executable);
        assert!(review.shown_path.is_none());
        assert_eq!(review.groups[0].count, expected.len());
        for (path, reason) in expected {
            // The scanner canonicalizes its root, including the verbatim
            // prefix on Windows. Build the expected path from that same root
            // and native components rather than comparing lexical roots.
            let expected_path = path
                .split('/')
                .fold(scan.root.clone(), |base, component| base.join(component));
            let candidate = review
                .plan
                .candidates
                .iter()
                .find(|item| item.path == expected_path)
                .unwrap_or_else(|| panic!("missing cleanup candidate: {expected_path:?}"));
            assert_eq!(candidate_evidence(candidate), reason);
            assert_eq!(candidate.risk, "unverified");
            assert!(!candidate.selected);
            assert_eq!(fs::read(&candidate.path).unwrap(), b"test fixture");
        }
    }

    #[test]
    fn purpose_review_is_exact_bounded_and_never_selects_removal() {
        use pira_core::storage_roles::StorageRole::*;
        let candidates = (0..55)
            .map(|index| Candidate {
                path: format!("/fixture/{index}").into(),
                logical_bytes: index as u64,
                kind: CandidateKind::PythonBytecode,
                file_category: Category::Other,
                reason: "fixture only",
                risk: "unverified",
                selected: false,
            })
            .collect();
        let plan = CleanupPlan {
            root: "/fixture".into(),
            candidates,
            candidate_logical_bytes: (0..55).sum(),
            executable: false,
            scan_complete: false,
            excluded_directories: 1,
        };
        let mut roles = vec![DeveloperArtifact; 55];
        roles[53] = AppDataLocation;
        roles[54] = CacheLocation;
        let before = serde_json::to_vec(&plan).unwrap();
        let mut review = CleanupReview::with_purpose(plan, &roles);
        assert_eq!(review.purpose_count(DeveloperArtifact), 53);
        assert_eq!(review.purpose_count(CacheLocation), 1);
        assert_eq!(review.purpose_count(AppDataLocation), 0);
        assert!(!review.select_purpose(Other));
        assert!(review.select_purpose(DeveloperArtifact));
        assert_eq!(
            review.active_group().rows,
            (3..53).rev().collect::<Vec<_>>()
        );
        assert_eq!(review.active_group().bytes, (0..53).sum::<u64>());
        review.toggle_path(54);
        assert!(review.shown_path.is_none());
        review.toggle_path(52);
        assert_eq!(review.shown_path, Some(52));
        assert!(review.select_purpose(CacheLocation));
        assert!(review.shown_path.is_none());
        assert_eq!(review.active_group().rows, vec![54]);
        review.clear_purpose();
        assert_eq!(review.active_group().count, 55);
        assert!(review.purpose_filter.is_none());
        assert_eq!(serde_json::to_vec(&review.plan).unwrap(), before);
    }

    #[test]
    fn group_share_is_relative_to_all_suggestions_and_never_invents_percentages() {
        assert_eq!(group_share(248, 1000), Some((0.248, "24.8%".into())));
        assert_eq!(group_share(0, 1000), Some((0., "0.0%".into())));
        assert_eq!(group_share(1000, 1000), Some((1., "100.0%".into())));
        assert_eq!(group_share(1, 10000).unwrap().1, "<0.1%");
        assert_eq!(group_share(0, 0), None);
        assert_eq!(group_share(2, 1), None);
        assert_eq!(group_share(u64::MAX, u64::MAX), None);
    }

    #[test]
    fn groups_keep_exact_totals_but_bound_rows_to_the_largest_fifty() {
        let mut candidates: Vec<_> = (0..55)
            .map(|index| Candidate {
                path: format!("/fixture/{index}").into(),
                logical_bytes: index,
                kind: CandidateKind::NpmContent,
                file_category: Category::Other,
                reason: "fixture only",
                risk: "unverified",
                selected: false,
            })
            .collect();
        candidates.push(Candidate {
            path: "/fixture/python".into(),
            logical_bytes: 99,
            kind: CandidateKind::PythonBytecode,
            file_category: Category::Other,
            reason: "fixture only",
            risk: "unverified",
            selected: false,
        });
        // Even an explicit CLI-only browser candidate is never shown by the desktop.
        candidates.push(Candidate {
            path: "/fixture/browser".into(),
            logical_bytes: 999,
            kind: CandidateKind::FirefoxHttp,
            file_category: Category::Other,
            reason: "fixture only",
            risk: "unverified",
            selected: false,
        });
        let mut review = CleanupReview::new(CleanupPlan {
            root: "/fixture".into(),
            candidate_logical_bytes: (0..55).sum::<u64>() + 1098,
            candidates,
            executable: false,
            scan_complete: false,
            excluded_directories: 2,
        });
        assert_eq!(review.groups[0].count, 56);
        assert_eq!(review.groups[0].rows[0], 55);
        assert_eq!(review.groups[3].count, 55);
        assert_eq!(review.groups[3].bytes, (0..55).sum::<u64>());
        assert_eq!(review.groups[3].rows, (5..55).rev().collect::<Vec<_>>());
        assert!(!review.plan.scan_complete);
        assert_eq!(review.plan.excluded_directories, 2);
        let report = review.shareable_summary();
        assert_eq!(
            report,
            concat!(
                "Pira cleanup suggestions (review only)\n",
                "Scan: partial; unvisited files unknown\n",
                "Excluded folders: 2\n",
                "Desktop suggestions: 56\n",
                "Candidate logical bytes: 1584\n",
                "Cargo: 0 files, 0 logical bytes\n",
                "CPython: 1 file, 99 logical bytes\n",
                "npm: 55 files, 1485 logical bytes\n",
                "Vite: 0 files, 0 logical bytes\n",
                "Ruff: 0 files, 0 logical bytes\n",
                "pytest: 0 files, 0 logical bytes\n",
                "No files selected or removed by this review. Logical bytes are not guaranteed reclaimable space.\n"
            )
        );
        let unrelated = Arc::new(());
        assert!(
            review
                .copy_summary_if_current(&Arc::downgrade(&unrelated))
                .is_none()
        );
        assert!(!review.summary_copied);
        let identity = review.summary_identity();
        assert_eq!(
            review.copy_summary_if_current(&identity),
            Some(report.clone())
        );
        assert!(review.summary_copied);
        review.select(3);
        assert_eq!(review.shareable_summary(), report);
        review.select(1);
        review.select(usize::MAX);
        assert_eq!(review.selected, 3);
        review.select(0);
        assert_eq!(review.selected, 0);
    }
}
