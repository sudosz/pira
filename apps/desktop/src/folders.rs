use pira_core::{indexed_search::SizeBand, scan::Scan};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
};

pub const TOP_FOLDERS: usize = 6;
const CHART_PAGE_SIZE: usize = 12;
const MAX_FOLDER_HISTORY: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderStep {
    Back,
    Forward,
}

/// Navigation history for one snapshot. None means the unscoped All files
/// view; an empty path is instead the indexed root's direct-file view.
#[derive(Default)]
pub struct FolderTrail {
    earlier: VecDeque<Option<PathBuf>>,
    later: Vec<Option<PathBuf>>,
}

impl FolderTrail {
    pub fn visit(&mut self, previous: Option<PathBuf>) {
        if self.earlier.len() == MAX_FOLDER_HISTORY {
            self.earlier.pop_front();
        }
        self.earlier.push_back(previous);
        self.later.clear();
    }

    pub fn can_step(&self, step: FolderStep) -> bool {
        match step {
            FolderStep::Back => !self.earlier.is_empty(),
            FolderStep::Forward => !self.later.is_empty(),
        }
    }

    /// Preview a history step without committing it. Live Files only steps
    /// after the requested directory has been listed successfully.
    #[cfg(target_os = "linux")]
    pub(crate) fn step_target(&self, direction: FolderStep) -> Option<Option<&Path>> {
        let path = match direction {
            FolderStep::Back => self.earlier.back(),
            FolderStep::Forward => self.later.last(),
        };
        path.map(|p| p.as_deref())
    }

    pub fn step(
        &mut self,
        direction: FolderStep,
        current: Option<PathBuf>,
    ) -> Option<Option<PathBuf>> {
        match direction {
            FolderStep::Back => {
                let path = self.earlier.pop_back()?;
                self.later.push(current);
                Some(path)
            }
            FolderStep::Forward => {
                let path = self.later.pop()?;
                self.earlier.push_back(current);
                Some(path)
            }
        }
    }
}

pub(crate) fn chart_folder_page(
    count: usize,
    requested: usize,
) -> (usize, usize, std::ops::Range<usize>) {
    let pages = count.div_ceil(CHART_PAGE_SIZE);
    let page = requested.min(pages.saturating_sub(1));
    let start = page * CHART_PAGE_SIZE;
    (
        page,
        pages,
        start..start.saturating_add(CHART_PAGE_SIZE).min(count),
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SizeSummary {
    pub bytes: u64,
    pub files: u64,
}

impl SizeSummary {
    fn add(&mut self, other: Self) {
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.files = self.files.saturating_add(other.files);
    }
}

#[derive(Default)]
pub struct Folder {
    pub children: Vec<PathBuf>,
    pub files: Vec<usize>,
    pub direct: SizeSummary,
    pub total: SizeSummary,
    /// Descendant branches in this index; empty/unseen folders are not included.
    pub descendants: u64,
    pub largest: Vec<(PathBuf, SizeSummary)>,
}

pub struct Folders(HashMap<PathBuf, Folder>, [SizeSummary; 5]);

impl Folders {
    pub fn from_scan(scan: &Scan) -> Self {
        let mut folders = HashMap::<PathBuf, Folder>::new();
        folders.insert(PathBuf::new(), Folder::default());
        let mut size_bands = [SizeSummary::default(); 5];
        for (index, entry) in scan.files.iter().enumerate() {
            size_bands[SizeBand::for_bytes(entry.bytes) as usize].add(SizeSummary {
                bytes: entry.bytes,
                files: 1,
            });
            let Some(parent) = entry
                .path
                .strip_prefix(&scan.root)
                .ok()
                .and_then(Path::parent)
            else {
                continue;
            };
            if let Some(folder) = folders.get_mut(parent) {
                folder.files.push(index);
                folder.direct.add(SizeSummary {
                    bytes: entry.bytes,
                    files: 1,
                });
                continue;
            }
            let mut path = parent;
            folders.insert(
                path.to_owned(),
                Folder {
                    files: vec![index],
                    direct: SizeSummary {
                        bytes: entry.bytes,
                        files: 1,
                    },
                    ..Folder::default()
                },
            );
            while let Some(ancestor) = path.parent() {
                let exists = folders.contains_key(ancestor);
                folders
                    .entry(ancestor.to_owned())
                    .or_default()
                    .children
                    .push(path.to_owned());
                if exists {
                    break;
                }
                path = ancestor;
            }
        }
        for folder in folders.values_mut() {
            folder.children.sort_unstable();
            folder.total = folder.direct;
        }
        // Traverse the index, not the filesystem. Reverse breadth-first order
        // visits every descendant before its parent without recursive stack growth.
        let mut paths = vec![PathBuf::new()];
        let mut index = 0;
        while index < paths.len() {
            if let Some(folder) = folders.get(&paths[index]) {
                paths.extend(folder.children.iter().cloned());
            }
            index += 1;
        }
        for path in paths.into_iter().rev() {
            let summary = folders[&path].total;
            let descendants = folders[&path].descendants;
            if let Some(parent) = path.parent().and_then(|path| folders.get_mut(path)) {
                parent.total.add(summary);
                parent.descendants = parent
                    .descendants
                    .saturating_add(descendants.saturating_add(1));
                let position = parent.largest.partition_point(|(other, size)| {
                    size.bytes > summary.bytes || (size.bytes == summary.bytes && other < &path)
                });
                if position < TOP_FOLDERS {
                    if parent.largest.len() == TOP_FOLDERS {
                        parent.largest.pop();
                    }
                    parent.largest.insert(position, (path, summary));
                }
            }
        }
        Self(folders, size_bands)
    }

    pub fn size_bands(&self) -> &[SizeSummary; 5] {
        &self.1
    }

    pub fn get(&self, path: &Path) -> Option<&Folder> {
        self.0.get(path)
    }

    /// Visit indexed descendants only; no filesystem enumeration or per-folder
    /// copies of the aggregate file list are needed.
    pub fn subtree_file_indices(&self, path: &Path) -> impl Iterator<Item = usize> + '_ {
        let mut pending: Vec<_> = self.get(path).into_iter().collect();
        std::iter::from_fn(move || {
            let folder = pending.pop()?;
            pending.extend(
                folder
                    .children
                    .iter()
                    .rev()
                    .filter_map(|child| self.get(child)),
            );
            Some(folder)
        })
        .flat_map(|folder| folder.files.iter().copied())
    }
}

/// The denominator is the full scan's indexed logical bytes, even while
/// drilling into a subfolder. Unknown and empty totals are not percentages.
pub fn indexed_share(bytes: u64, total: u64) -> String {
    if total == 0 || bytes > total {
        return "—".into();
    }
    if bytes == 0 {
        return "0.0%".into();
    }
    let tenths = (u128::from(bytes) * 1000 + u128::from(total) / 2) / u128::from(total);
    if tenths == 0 {
        return "<0.1%".into();
    }
    if tenths == 1000 && bytes < total {
        return ">99.9%".into();
    }
    format!("{}.{}%", tenths / 10, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_share_uses_full_scan_and_handles_small_or_unknown_values() {
        assert_eq!(indexed_share(248, 1000), "24.8%");
        assert_eq!(indexed_share(0, 1000), "0.0%");
        assert_eq!(indexed_share(0, 0), "—");
        assert_eq!(indexed_share(2, 1), "—");
        assert_eq!(indexed_share(1, 10000), "<0.1%");
        assert_eq!(indexed_share(9999, 10000), ">99.9%");
        assert_eq!(indexed_share(u64::MAX, u64::MAX), "100.0%");
    }

    use pira_core::scan::{ScanOptions, scan};
    use std::{fs, sync::atomic::AtomicBool};

    #[test]
    fn size_distribution_is_whole_index_and_never_reads_file_contents() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["empty", "small", "medium", "large", "huge"] {
            fs::write(dir.path().join(name), b"x").unwrap();
        }
        let mut snapshot =
            scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        for entry in &mut snapshot.files {
            entry.bytes = match entry.path.file_name().unwrap().to_str().unwrap() {
                "empty" => 0,
                "small" => 1,
                "medium" => 1_048_576,
                "large" => 104_857_600,
                "huge" => 1_073_741_824,
                _ => unreachable!(),
            };
        }
        let folders = Folders::from_scan(&snapshot);
        assert_eq!(folders.size_bands().map(|s| s.files), [1, 1, 1, 1, 1]);
        assert_eq!(
            folders.size_bands().map(|s| s.bytes),
            [0, 1, 1_048_576, 104_857_600, 1_073_741_824]
        );
        assert_eq!(
            folders.size_bands().iter().map(|s| s.bytes).sum::<u64>(),
            folders.get(Path::new("")).unwrap().total.bytes
        );
        assert!(
            fs::read_dir(dir.path())
                .unwrap()
                .all(|entry| entry.unwrap().metadata().unwrap().len() == 1)
        );
    }

    #[test]
    fn descendant_counts_are_exact_for_indexed_branches_and_skip_empty_folders() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("آزمایش");
        let b = a.join("B");
        let c = dir.path().join("C");
        fs::create_dir_all(&b).unwrap();
        fs::create_dir(&c).unwrap();
        fs::create_dir(dir.path().join("empty")).unwrap();
        fs::write(b.join("one.txt"), "hello").unwrap();
        fs::write(c.join("two.txt"), "goodbye").unwrap();
        let scan = scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let index = Folders::from_scan(&scan);
        assert_eq!(index.get(Path::new("")).unwrap().descendants, 3);
        let a = index.get(Path::new("آزمایش")).unwrap();
        assert_eq!(a.descendants, 1);
        assert_eq!(a.total, SizeSummary { files: 1, bytes: 5 });
        assert_eq!(index.get(Path::new("آزمایش/B")).unwrap().descendants, 0);
        assert!(index.get(Path::new("empty")).is_none());
    }

    #[test]
    fn file_history_distinguishes_all_files_from_indexed_root() {
        let mut trail = FolderTrail::default();
        let root = Some(PathBuf::new());
        let first = Some(PathBuf::from("گزارش‌ها"));
        let second = Some(PathBuf::from("گزارش‌ها").join("next"));
        assert!(!trail.can_step(FolderStep::Back));

        trail.visit(None);
        trail.visit(root.clone());
        trail.visit(first.clone());
        assert_eq!(
            trail.step(FolderStep::Back, second.clone()),
            Some(first.clone())
        );
        assert_eq!(
            trail.step(FolderStep::Back, first.clone()),
            Some(root.clone())
        );
        assert_eq!(trail.step(FolderStep::Back, root.clone()), Some(None));
        assert_eq!(trail.step(FolderStep::Back, None), None);
        assert_eq!(trail.step(FolderStep::Forward, None), Some(root.clone()));
        assert_eq!(trail.step(FolderStep::Forward, root), Some(first.clone()));
        assert!(trail.can_step(FolderStep::Forward));

        trail.visit(first);
        assert!(!trail.can_step(FolderStep::Forward));
        assert_eq!(trail.step(FolderStep::Forward, second), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn previewing_live_history_leaves_failed_steps_retryable() {
        let mut trail = FolderTrail::default();
        let root = PathBuf::new();
        let child = PathBuf::from("گزارش");
        trail.visit(Some(root.clone()));

        assert_eq!(
            trail.step_target(FolderStep::Back),
            Some(Some(root.as_path()))
        );
        assert_eq!(
            trail.step_target(FolderStep::Back),
            Some(Some(root.as_path()))
        );
        assert_eq!(trail.step_target(FolderStep::Forward), None);

        assert_eq!(
            trail.step(FolderStep::Back, Some(child.clone())),
            Some(Some(root))
        );
        assert_eq!(
            trail.step_target(FolderStep::Forward),
            Some(Some(child.as_path()))
        );
        trail.visit(None);
        assert_eq!(trail.step_target(FolderStep::Back), Some(None));
        assert_eq!(trail.step_target(FolderStep::Forward), None);
    }

    #[test]
    fn folder_history_evicts_oldest_scope_and_stays_bounded_when_stepping() {
        let mut trail = FolderTrail::default();
        for n in 0..64 {
            trail.visit(Some(PathBuf::from(n.to_string())));
        }
        let mut current = Some(PathBuf::from("current"));
        for n in (32..64).rev() {
            current = trail.step(FolderStep::Back, current).unwrap();
            assert_eq!(current, Some(PathBuf::from(n.to_string())));
        }
        assert!(!trail.can_step(FolderStep::Back));
        for n in 33..64 {
            current = trail.step(FolderStep::Forward, current).unwrap();
            assert_eq!(current, Some(PathBuf::from(n.to_string())));
        }
        assert_eq!(
            trail.step(FolderStep::Forward, current),
            Some(Some(PathBuf::from("current")))
        );
        assert!(!trail.can_step(FolderStep::Forward));
        assert_eq!(trail.earlier.len(), MAX_FOLDER_HISTORY);
    }

    #[test]
    fn chart_pages_are_bounded_complete_and_stable() {
        assert_eq!(chart_folder_page(0, usize::MAX), (0, 0, 0..0));
        assert_eq!(chart_folder_page(12, 7), (0, 1, 0..12));
        assert_eq!(chart_folder_page(25, 1), (1, 3, 12..24));
        assert_eq!(chart_folder_page(25, usize::MAX), (2, 3, 24..25));
        let mut paths = Vec::new();
        for page in 0..3 {
            paths.extend(chart_folder_page(25, page).2);
        }
        assert_eq!(paths, (0..25).collect::<Vec<_>>());
        assert_eq!(chart_folder_page(usize::MAX, usize::MAX).2.end, usize::MAX);
    }

    #[test]
    fn groups_only_direct_files_and_keeps_unique_sorted_ancestors() {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["b/inner", "a/empty"] {
            fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        for file in [
            "root.txt",
            "a/گزارش.txt",
            "b/inner/image.png",
            "b/inner/notes.txt",
        ] {
            fs::write(dir.path().join(file), file).unwrap();
        }
        let s = scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let index = Folders::from_scan(&s);
        let root = index.get(Path::new("")).unwrap();
        assert_eq!(root.children, [PathBuf::from("a"), PathBuf::from("b")]);
        assert!(s.files[root.files[0]].path.ends_with("root.txt"));
        assert_eq!(index.get(Path::new("a")).unwrap().files.len(), 1);
        assert!(index.get(Path::new("b")).unwrap().files.is_empty());
        assert_eq!(
            index
                .get(&Path::new("b").join("inner"))
                .unwrap()
                .files
                .len(),
            2
        );
        assert!(index.get(&Path::new("a").join("empty")).is_none());
        assert!(index.get(Path::new("..")).is_none());
        assert_eq!(root.total.files, 4);
        assert_eq!(root.total.bytes, s.logical_bytes);
        assert_eq!(root.direct.files, 1);
        assert_eq!(root.largest[0].0, Path::new("b"));
        assert_eq!(root.largest[0].1.files, 2);
    }
    #[test]
    fn chart_pages_find_zero_byte_and_unranked_folders_from_the_same_scan() {
        let tmp = tempfile::tempdir().unwrap();
        for n in (0..25).rev() {
            let leaf = tmp.path().join(format!("folder-{n:02}"));
            fs::create_dir(&leaf).unwrap();
            fs::write(
                leaf.join("sample.txt"),
                if n == 24 { &b""[..] } else { &b"x"[..] },
            )
            .unwrap();
        }
        let snapshot = scan(tmp.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let index = Folders::from_scan(&snapshot);
        let root = index.get(Path::new("")).unwrap();
        let zero = Path::new("folder-24");
        assert_eq!(root.total.files, 25);
        assert_eq!(root.total.bytes, 24);
        assert!(!root.largest.iter().any(|(path, _)| path == zero));
        let (_, _, last_page) = chart_folder_page(root.children.len(), 2);
        assert_eq!(&root.children[last_page], &[zero.to_owned()]);
        assert_eq!(
            index.get(zero).unwrap().total,
            SizeSummary { bytes: 0, files: 1 }
        );
    }

    #[test]
    fn ranked_folders_are_bounded_and_ties_stable() {
        let dir = tempfile::tempdir().unwrap();
        for n in (0..10).rev() {
            let folder = dir.path().join(format!("folder-{n}"));
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("file"), b"same").unwrap();
        }
        let s = scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let index = Folders::from_scan(&s);
        let root = index.get(Path::new("")).unwrap();
        assert_eq!(
            root.total,
            SizeSummary {
                bytes: 40,
                files: 10
            }
        );
        assert_eq!(root.children.len(), 10);
        assert_eq!(root.largest.len(), TOP_FOLDERS);
        for (n, (path, summary)) in root.largest.iter().enumerate() {
            assert_eq!(path, Path::new(&format!("folder-{n}")));
            assert_eq!(*summary, SizeSummary { bytes: 4, files: 1 });
        }
    }
}
