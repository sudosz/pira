use pira_core::scan::Scan;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

pub const TOP_FOLDERS: usize = 6;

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
    pub largest: Vec<(PathBuf, SizeSummary)>,
}

pub struct Folders(HashMap<PathBuf, Folder>);

impl Folders {
    pub fn from_scan(scan: &Scan) -> Self {
        let mut folders = HashMap::<PathBuf, Folder>::new();
        folders.insert(PathBuf::new(), Folder::default());
        for (index, entry) in scan.files.iter().enumerate() {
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
            if let Some(parent) = path.parent().and_then(|path| folders.get_mut(path)) {
                parent.total.add(summary);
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
        Self(folders)
    }

    pub fn get(&self, path: &Path) -> Option<&Folder> {
        self.0.get(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pira_core::scan::{ScanOptions, scan};
    use std::{fs, sync::atomic::AtomicBool};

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
