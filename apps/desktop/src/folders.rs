use pira_core::scan::Scan;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct Folder {
    pub children: Vec<PathBuf>,
    pub files: Vec<usize>,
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
                continue;
            }
            let mut path = parent;
            folders.insert(
                path.to_owned(),
                Folder {
                    files: vec![index],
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
    }
}
