//! Build a bounded, read-only preview for mixed file and folder selections.
use super::{MAX_COPY_FILES, invalid, is_link, selected_path, validate_no_links};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

const MAX_FOLDERS: usize = 256;
const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionKind {
    File(u64),
    Folder,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectionEntry {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub kind: SelectionKind,
}

/// Lists exactly what a mixed selection would copy, including empty folders.
/// Refuses links, special files, and overlapping source trees. Nothing is
/// opened for writing and no unchecked destination components are created.
pub fn review_selection(
    sources: &[PathBuf],
    destination: &Path,
) -> io::Result<Vec<SelectionEntry>> {
    if sources.is_empty() || sources.len() > MAX_COPY_FILES {
        return Err(invalid("select between 1 and 256 files or folders"));
    }
    let destination = selected_path(destination, false)?;
    if !fs::symlink_metadata(&destination)?.is_dir() {
        return Err(invalid("select an existing destination folder"));
    }
    let mut roots = Vec::with_capacity(sources.len());
    let mut names = HashSet::with_capacity(sources.len());
    for source in sources {
        let source = selected_path(source, false)?;
        let name = source
            .file_name()
            .ok_or_else(|| invalid("select a file or named folder, not a volume root"))?;
        if destination.starts_with(&source) || source == destination.join(name) {
            return Err(invalid("destination must be outside the selected source"));
        }
        if roots
            .iter()
            .any(|other: &PathBuf| other.starts_with(&source) || source.starts_with(other))
        {
            return Err(invalid("select a folder or its contents, not both"));
        }
        if !names.insert(name.to_owned()) {
            return Err(invalid("two selected items have the same destination name"));
        }
        roots.push(source);
    }

    let mut files = 0;
    let mut folders = 0;
    let mut entries = Vec::new();
    for source in roots {
        let metadata = fs::symlink_metadata(&source)?;
        let target = destination.join(source.file_name().expect("checked named root"));
        let mut stack = vec![(source, target, 0)];
        while let Some((source, target, depth)) = stack.pop() {
            if depth > MAX_DEPTH {
                return Err(invalid("selected folder exceeds 32 levels"));
            }
            validate_no_links(&source)?;
            let current = fs::symlink_metadata(&source)?;
            if is_link(&current) || !same_device(&metadata, &current) {
                return Err(invalid(
                    "selected folders must not contain links or mounted volumes",
                ));
            }
            let kind = if current.is_dir() {
                folders += 1;
                if folders > MAX_FOLDERS {
                    return Err(invalid(
                        "selected folders exceed the 256-folder review limit",
                    ));
                }
                let mut children = Vec::new();
                for child in fs::read_dir(&source)? {
                    if entries.len() + stack.len() + children.len() + 1
                        >= MAX_COPY_FILES + MAX_FOLDERS
                    {
                        return Err(invalid("selected folders exceed the review limit"));
                    }
                    let name = child?.file_name();
                    children.push((source.join(&name), target.join(&name), depth + 1));
                }
                children.sort_unstable_by(|a, b| b.0.cmp(&a.0));
                stack.extend(children);
                SelectionKind::Folder
            } else if current.is_file() {
                files += 1;
                if files > MAX_COPY_FILES {
                    return Err(invalid("selected files exceed the 256-file review limit"));
                }
                SelectionKind::File(current.len())
            } else {
                return Err(invalid(
                    "selected folders must contain only regular files and folders",
                ));
            };
            entries.push(SelectionEntry {
                source,
                destination: target,
                kind,
            });
        }
    }
    Ok(entries)
}

#[cfg(unix)]
fn same_device(root: &fs::Metadata, child: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    root.dev() == child.dev()
}

// Windows mount points and junctions are covered by the reparse check.
#[cfg(not(unix))]
fn same_device(_root: &fs::Metadata, _child: &fs::Metadata) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_review_preserves_nesting_and_empty_folders_without_writing() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let to = base.join("to");
        let tree = base.join("tree");
        let file = base.join("standalone.txt");
        fs::create_dir(&to).unwrap();
        fs::create_dir_all(tree.join("empty")).unwrap();
        fs::write(tree.join("nested.txt"), b"abc").unwrap();
        fs::write(&file, b"q").unwrap();
        let plan = review_selection(&[tree.clone(), file], &to).unwrap();
        assert_eq!(plan.len(), 4);
        assert_eq!(plan[0].destination, to.join("tree"));
        assert_eq!(plan[1].destination, to.join("tree/empty"));
        assert_eq!(plan[1].kind, SelectionKind::Folder);
        assert_eq!(plan[2].kind, SelectionKind::File(3));
        assert_eq!(plan[3].kind, SelectionKind::File(1));
        assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
        assert!(review_selection(&[tree.clone(), tree.join("nested.txt")], &to).is_err());
        assert!(review_selection(std::slice::from_ref(&tree), &tree.join("empty")).is_err());
    }

    #[test]
    fn review_bounds_the_total_regular_files() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let to = base.join("to");
        let tree = base.join("tree");
        fs::create_dir(&to).unwrap();
        fs::create_dir(&tree).unwrap();
        for n in 0..=MAX_COPY_FILES {
            fs::write(tree.join(n.to_string()), b"").unwrap();
        }
        assert!(review_selection(&[tree], &to).is_err());
        assert_eq!(fs::read_dir(to).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn never_traverses_a_link_inside_a_selection() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let to = base.join("to");
        let tree = base.join("tree");
        fs::create_dir(&to).unwrap();
        fs::create_dir(&tree).unwrap();
        std::os::unix::fs::symlink(&to, tree.join("linked")).unwrap();
        assert!(review_selection(&[tree], &to).is_err());
        assert_eq!(fs::read_dir(to).unwrap().count(), 0);
    }
}
