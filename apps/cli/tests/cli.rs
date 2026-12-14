use std::{fs, process::Command};
#[test]
fn cli_scan_clean_and_copy() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("hello.txt"), b"hello").unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_pira"))
            .args(args)
            .output()
            .unwrap()
    };
    let root = d.path().to_str().unwrap();
    let scan = run(&["scan", root]);
    assert!(scan.status.success());
    let v: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    assert_eq!(v["logical_bytes"], 5);
    let clean = run(&["clean", root, "--dry-run"]);
    assert!(clean.status.success());
    let v: serde_json::Value = serde_json::from_slice(&clean.stdout).unwrap();
    assert_eq!(v["executable"], false);
    let src = d.path().join("hello.txt");
    let dst = d.path().join("copy.txt");
    assert!(
        run(&["copy", src.to_str().unwrap(), dst.to_str().unwrap()])
            .status
            .success()
    );
    assert_eq!(fs::read(dst).unwrap(), b"hello");
}
