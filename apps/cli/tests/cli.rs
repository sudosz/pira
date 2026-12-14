use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pira"))
        .args(args)
        .output()
        .unwrap()
}

fn json(output: Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn path(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn cli_compare_reports_metadata_without_touching_either_folder() {
    let area = tempfile::tempdir().unwrap();
    let left = area.path().join("first");
    let right = area.path().join("second");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    for (root, name, bytes) in [
        (&left, "left.txt", "a"),
        (&right, "right.txt", "b"),
        (&left, "equal-size.txt", "a"),
        (&right, "equal-size.txt", "b"),
        (&left, "different-size.txt", "a"),
        (&right, "different-size.txt", "bc"),
    ] {
        fs::write(root.join(name), bytes).unwrap();
    }
    let report = json(run(&["compare", path(&left), path(&right)]));
    let rows = report.as_array().unwrap();
    assert_eq!(rows.len(), 4);
    for (name, expected) in [
        ("left.txt", "left_only"),
        ("right.txt", "right_only"),
        ("equal-size.txt", "same_size_unverified"),
        ("different-size.txt", "size_changed"),
    ] {
        let row = rows
            .iter()
            .find(|row| row["relative_path"] == name)
            .unwrap();
        assert_eq!(row["difference"], expected);
    }
    assert_eq!(fs::read(left.join("equal-size.txt")).unwrap(), b"a");
    assert_eq!(fs::read(right.join("equal-size.txt")).unwrap(), b"b");
    let failed = run(&["compare", path(&left), path(&area.path().join("missing"))]);
    assert!(!failed.status.success());
    assert!(failed.stdout.is_empty());
}

#[test]
#[ignore = "requires a restic executable on PATH"]
fn cli_restic_round_trip_requires_explicit_id_and_does_not_overwrite() {
    let area = tempfile::tempdir().unwrap();
    let source = area.path().join("source");
    let repo = area.path().join("repo");
    let password = area.path().join("password");
    let destination = area.path().join("restored");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&repo).unwrap();
    fs::write(
        source.join("source.txt"),
        b"Pira's synthetic backup fixture",
    )
    .unwrap();
    fs::write(&password, b"fixture-only passphrase").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&password, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let backup = |action: &[&str]| {
        let mut args = vec![
            "backup",
            "--repository",
            path(&repo),
            "--password-file",
            path(&password),
        ];
        args.extend_from_slice(action);
        run(&args)
    };
    json(backup(&["init"]));
    json(backup(&["create", path(&source)]));
    json(backup(&["check"]));
    let snapshots = json(backup(&["list"]));
    let id = snapshots[0]["id"].as_str().unwrap();
    assert_eq!(id.len(), 64);
    assert!(
        !backup(&["restore", "latest", path(&destination)])
            .status
            .success()
    );
    assert!(!destination.exists());

    let result = json(backup(&["restore", id, path(&destination)]));
    assert_eq!(result["verified"], true);
    let restored =
        find_fixture(&destination, "source.txt").expect("restic did not restore the fixture");
    assert_eq!(
        fs::read(&restored).unwrap(),
        b"Pira's synthetic backup fixture"
    );
    fs::write(&restored, b"do not replace").unwrap();
    assert!(
        !backup(&["restore", id, path(&destination)])
            .status
            .success()
    );
    assert_eq!(fs::read(&restored).unwrap(), b"do not replace");
}

fn find_fixture(folder: &Path, name: &str) -> Option<std::path::PathBuf> {
    for entry in fs::read_dir(folder).ok()? {
        let entry = entry.ok()?;
        let kind = entry.file_type().ok()?;
        if kind.is_file() && entry.file_name() == name {
            return Some(entry.path());
        }
        if kind.is_dir()
            && let Some(found) = find_fixture(&entry.path(), name)
        {
            return Some(found);
        }
    }
    None
}

#[test]
#[ignore = "requires an rclone executable on PATH"]
fn cli_rclone_browses_local_fixture_and_rejects_bad_paths_and_unpinned_sftp() {
    let area = tempfile::tempdir().unwrap();
    let folder = area.path().join("fixture");
    let config = area.path().join("rclone.conf");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("fixture.txt"), b"fixture content").unwrap();
    fs::write(
        &config,
        "[fixture]\ntype = local\n[remote]\ntype = sftp\nhost = 127.0.0.1\n",
    )
    .unwrap();
    let remote = |action: &[&str]| {
        let mut args = vec!["remote", "--config", path(&config)];
        args.extend_from_slice(action);
        run(&args)
    };
    let listed = json(remote(&["list"]));
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "fixture")
    );
    let files = json(remote(&["browse", "fixture", path(&folder)]));
    assert_eq!(files[0]["Name"], "fixture.txt");
    assert!(
        !remote(&["browse", "fixture", "../fixture"])
            .status
            .success()
    );
    let refused = remote(&["browse", "remote", "/"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("known_hosts"));
}
#[test]
fn cli_scan_clean_and_copy() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("hello.txt"), b"hello").unwrap();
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
