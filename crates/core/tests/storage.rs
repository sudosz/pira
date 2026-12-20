use pira_core::{
    classify::Category,
    duplicate, plan,
    scan::{self, ScanOptions},
    snapshot::{self, Snapshot},
    transfer,
};
use std::{fs, sync::atomic::AtomicBool};
use tempfile::tempdir;

fn scan_dir(p: &std::path::Path) -> scan::Scan {
    scan::scan(p, &ScanOptions::default(), &AtomicBool::new(false)).unwrap()
}

#[test]
fn scan_and_category() {
    let d = tempdir().unwrap();
    fs::write(d.path().join("document.pdf"), b"hello").unwrap();
    fs::write(d.path().join("photo.PNG"), b"world!").unwrap();
    let s = scan_dir(d.path());
    assert_eq!(s.logical_bytes, 11);
    assert_eq!(s.category_bytes[&Category::Document], 5);
    assert_eq!(s.category_bytes[&Category::Image], 6);
    assert_eq!(s.error_count, 0);
    assert_eq!(s.files[0].bytes, 6);
}
#[test]
fn duplicates_not_same_size_only() {
    let d = tempdir().unwrap();
    for (name, data) in [("a", b"abc"), ("b", b"abc"), ("c", b"xyz")] {
        fs::write(d.path().join(name), data).unwrap();
    }
    let r = duplicate::find_duplicates(&scan_dir(d.path()), &AtomicBool::new(false));
    assert_eq!(r.groups.len(), 1);
    assert_eq!(r.groups[0].paths.len(), 2);
    assert!(r.errors.is_empty());
    assert!(r.scan_complete);
    let mut partial = scan_dir(d.path());
    partial.truncated = true;
    assert!(!duplicate::find_duplicates(&partial, &AtomicBool::new(false)).scan_complete);
}
#[test]
fn proposals_never_select_or_execute() {
    let d = tempdir().unwrap();
    fs::create_dir_all(d.path().join(".cache")).unwrap();
    fs::create_dir_all(d.path().join("target")).unwrap();
    fs::write(d.path().join(".cache/a"), b"unclassified").unwrap();
    fs::create_dir(d.path().join("__pycache__")).unwrap();
    let candidate = d.path().join("__pycache__").join("example.cpython-312.pyc");
    fs::write(&candidate, b"fixture").unwrap();
    fs::write(d.path().join("target/b"), b"not a Rust project").unwrap();
    fs::write(d.path().join("important.tmp"), b"important").unwrap();
    let p = plan::propose(&scan_dir(d.path()));
    assert_eq!(p.candidates.len(), 1);
    // Scans use a canonical root; on Windows this includes the verbatim prefix.
    assert_eq!(p.candidates[0].path, fs::canonicalize(&candidate).unwrap());
    assert!(!p.executable);
    assert!(!p.candidates[0].selected);
    assert!(d.path().join("important.tmp").exists());
}
#[test]
fn snapshot_diff_and_incomplete_rejection() {
    let d = tempdir().unwrap();
    let file = d.path().join("file");
    fs::write(&file, b"abc").unwrap();
    let before = Snapshot::from(&scan_dir(d.path()));
    fs::write(&file, b"abcdef").unwrap();
    let mut after = Snapshot::from(&scan_dir(d.path()));
    let changes = snapshot::diff(&before, &after).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].delta, 3);
    after.complete = false;
    assert!(snapshot::diff(&before, &after).is_err());
}
#[test]
fn verified_copy_never_overwrites() {
    let d = tempdir().unwrap();
    let a = d.path().join("a");
    let b = d.path().join("b");
    fs::write(&a, b"hello").unwrap();
    let c = AtomicBool::new(false);
    assert_eq!(transfer::verified_copy(&a, &b, &c).unwrap(), 5);
    assert_eq!(fs::read(&b).unwrap(), b"hello");
    fs::write(&a, b"other").unwrap();
    assert!(transfer::verified_copy(&a, &b, &c).is_err());
    assert_eq!(fs::read(&b).unwrap(), b"hello");
    assert_eq!(fs::read(&a).unwrap(), b"other");
}
#[test]
fn cancelled_copy_has_no_destination() {
    let d = tempdir().unwrap();
    let a = d.path().join("a");
    let b = d.path().join("b");
    fs::write(&a, b"hello").unwrap();
    assert!(transfer::verified_copy(&a, &b, &AtomicBool::new(true)).is_err());
    assert!(!b.exists());
    assert!(a.exists());
}
#[test]
fn scan_entry_budget_and_cancel() {
    let d = tempdir().unwrap();
    fs::write(d.path().join("a"), b"a").unwrap();
    let s = scan::scan(
        d.path(),
        &ScanOptions {
            max_entries: 0,
            ..Default::default()
        },
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(s.truncated);
    assert!(s.files.is_empty());
    let s = scan::scan(d.path(), &ScanOptions::default(), &AtomicBool::new(true)).unwrap();
    assert!(s.cancelled);
}
#[cfg(unix)]
#[test]
fn links_not_followed_and_hardlinks_not_double_counted() {
    use std::os::unix::fs::symlink;
    let d = tempdir().unwrap();
    let outside = tempdir().unwrap();
    fs::write(outside.path().join("private"), b"secret").unwrap();
    symlink(outside.path(), d.path().join("escape")).unwrap();
    fs::write(d.path().join("a"), vec![42; 4096]).unwrap();
    fs::hard_link(d.path().join("a"), d.path().join("b")).unwrap();
    let s = scan_dir(d.path());
    assert_eq!(s.skipped_links, 1);
    assert_eq!(s.files.len(), 2);
    assert_eq!(s.allocated_bytes, s.files[0].allocated);
    assert!(
        duplicate::find_duplicates(&s, &AtomicBool::new(false))
            .groups
            .is_empty()
    );
    assert!(
        scan::scan(
            &d.path().join("escape"),
            &ScanOptions::default(),
            &AtomicBool::new(false)
        )
        .is_err()
    );
}

#[test]
fn skips_exact_relative_subtrees_without_hiding_similarly_named_folders() {
    let root = tempfile::tempdir().unwrap();
    for path in ["build/out", "build-log", "src/build", "src"] {
        std::fs::create_dir_all(root.path().join(path)).unwrap();
    }
    for path in [
        "build/out/no.txt",
        "build-log/yes.txt",
        "src/build/no.txt",
        "src/yes.txt",
    ] {
        std::fs::write(root.path().join(path), b"fixture").unwrap();
    }
    let options = ScanOptions {
        exclude_directories: ["build", "build/out", "src/build"]
            .into_iter()
            .map(Into::into)
            .collect(),
        ..Default::default()
    };
    let scan = pira_core::scan::scan(root.path(), &options, &AtomicBool::new(false)).unwrap();
    assert_eq!(scan.excluded_directories, 2);
    assert_eq!(scan.error_count, 0);
    assert_eq!(scan.logical_bytes, 14);
    assert_eq!(scan.files.len(), 2);
    assert!(
        scan.files
            .iter()
            .all(|entry| entry.path.ends_with("yes.txt"))
    );
}

#[test]
fn rejects_absolute_parent_and_root_exclusions() {
    let root = tempfile::tempdir().unwrap();
    for path in [root.path().to_owned(), "..".into(), ".".into(), "".into()] {
        let options = ScanOptions {
            exclude_directories: vec![path],
            ..Default::default()
        };
        assert_eq!(
            pira_core::scan::scan(root.path(), &options, &AtomicBool::new(false))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::InvalidInput,
        );
    }
}
