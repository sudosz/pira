// Synthetic rule fixture only; never compiled or executed.
use std::fs;
use std::path::Path;

fn forbidden_tree_removal(path: &Path) {
    // ruleid: no-recursive-delete
    let _ = std::fs::remove_dir_all(path);
    // ruleid: no-recursive-delete
    let _ = fs::remove_dir_all(path);
}

fn directory_inspection(path: &Path) {
    // ok: no-recursive-delete
    let _ = fs::read_dir(path);
}
