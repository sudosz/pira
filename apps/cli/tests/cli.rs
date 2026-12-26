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
fn cli_similar_names_reports_only_exact_siblings_and_preserves_files() {
    let area = tempfile::tempdir().unwrap();
    let root = area.path();
    let fixture = [
        ("report.pdf", "plain"),
        ("report (1).pdf", "different file"),
        ("report copy.pdf", "plain"),
        ("report (2024).pdf", "a year, not a copy suffix"),
        ("nested/report (2).pdf", "different folder"),
        ("excluded/note.pdf", "base"),
        ("excluded/note - Copy.pdf", "copy"),
    ];
    for (name, bytes) in fixture {
        let file = root.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("report.pdf"), root.join("report (3).pdf")).unwrap();

    let report = json(run(&[
        "similar-names",
        path(root),
        "--exclude-dir",
        "excluded",
    ]));
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["mode"], "similar_names");
    assert_eq!(report["complete"], true);
    assert_eq!(report["content_verified"], false);
    assert_eq!(report["removal_authorized"], false);
    assert_eq!(report["paths_relative_to_root"], true);
    assert_eq!(report["scope"]["files_scanned"], 5);
    assert_eq!(report["scope"]["excluded_directories"], 1);
    #[cfg(unix)]
    assert_eq!(report["scope"]["skipped_links"], 1);
    assert_eq!(report["matched_pairs"], 2);
    assert_eq!(report["omitted_pairs"], 0);
    let pairs = report["pairs"].as_array().unwrap();
    assert_eq!(pairs[0]["plain_name"], "report.pdf");
    assert_eq!(pairs[0]["copy_name"], "report (1).pdf");
    assert_eq!(pairs[0]["plain_name_bytes"], 5);
    assert_eq!(pairs[0]["copy_name_bytes"], 14);
    assert_eq!(pairs[0]["same_logical_size"], false);
    assert_eq!(pairs[1]["copy_name"], "report copy.pdf");
    assert_eq!(pairs[1]["same_logical_size"], true);
    for (name, bytes) in fixture {
        assert_eq!(fs::read(root.join(name)).unwrap(), bytes.as_bytes());
    }

    let partial = run(&["similar-names", path(root), "--max-entries", "1"]);
    assert!(!partial.status.success());
    let partial: serde_json::Value = serde_json::from_slice(&partial.stdout).unwrap();
    assert_eq!(partial["complete"], false);
    assert_eq!(partial["scan_complete"], false);
    assert_eq!(partial["scope"]["truncated"], true);
    assert_eq!(partial["scope"]["files_scanned"], 1);
    assert_eq!(partial["removal_authorized"], false);

    for invalid in ["0", "50001"] {
        let rejected = run(&["similar-names", path(root), "--max-entries", invalid]);
        assert!(!rejected.status.success());
        assert!(rejected.stdout.is_empty());
    }
}

#[test]
fn cli_clean_category_narrows_hints_without_suggesting_loose_temporary_files() {
    let area = tempfile::tempdir().unwrap();
    let root = area.path();
    let fixture = [
        (".cache/hint.TMP", "temporary"),
        (".cache/keep.txt", "document"),
        (".cache/ms-playwright/chromium/chrome", "browser"),
        ("package/Cargo.toml", "[package]"),
        ("package/target/debug/deps/module.d", "dependency record"),
        ("package/target/debug/hint.tmp", "unrecognized"),
        ("outside.tmp", "not a candidate"),
        (".cache/.pira-organizer/receipt.tmp", "recovery"),
    ];
    for (name, bytes) in fixture {
        let file = root.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }
    let temporary = json(run(&["clean", path(root), "--category", "temporary"]));
    assert_eq!(temporary["candidate_logical_bytes"], 0);
    assert!(temporary["candidates"].as_array().unwrap().is_empty());
    let generic_cache = json(run(&["clean", path(root), "--kind", "cache-directory"]));
    assert!(generic_cache["candidates"].as_array().unwrap().is_empty());
    let filtered = json(run(&[
        "clean",
        path(root),
        "--dry-run",
        "--category",
        "other",
        "--kind",
        "cargo",
    ]));
    assert_eq!(filtered["executable"], false);
    assert_eq!(filtered["candidate_logical_bytes"], 17);
    let rows = filtered["candidates"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["file_category"], "other");
    assert_eq!(rows[0]["kind"], "cargo");
    assert_eq!(rows[0]["selected"], false);
    assert_eq!(rows[0]["risk"], "unverified");
    assert!(rows[0]["path"].as_str().unwrap().ends_with("module.d"));
    for (name, bytes) in fixture {
        assert_eq!(fs::read(root.join(name)).unwrap(), bytes.as_bytes());
    }
    let invalid = run(&["clean", path(root), "--category", "not-a-category"]);
    assert!(!invalid.status.success());
}

#[test]
fn cli_clean_ruff_only_reports_marker_backed_versioned_numeric_cache() {
    let root = tempfile::tempdir().unwrap();
    for name in [
        "app/pyproject.toml",
        "app/.ruff_cache/CACHEDIR.TAG",
        "app/.ruff_cache/.gitignore",
        "app/.ruff_cache/0.12.3/42",
        "app/.ruff_cache/0.12.3/42.json",
        "app/.ruff_cache/0.12.3/nested/42",
        "app/.ruff_cache/0.12.3-beta/123",
        "other/.ruff_cache/0.12.3/42",
        "other/.ruff_cache/CACHEDIR.TAG",
        "other/.ruff_cache/.gitignore",
    ] {
        let file = root.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"fixture").unwrap();
    }
    let plan = json(run(&["clean", path(root.path()), "--kind", "ruff-cache"]));
    let entries = plan["candidates"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(plan["executable"], false);
    assert_eq!(plan["candidate_logical_bytes"], 7);
    assert_eq!(entries[0]["kind"], "ruff_cache");
    assert_eq!(entries[0]["selected"], false);
    assert_eq!(entries[0]["risk"], "unverified");
    assert_eq!(
        entries[0]["path"],
        path(
            &root
                .path()
                .join("app/.ruff_cache/0.12.3/42")
                .canonicalize()
                .unwrap()
        )
    );
    assert_eq!(
        fs::read(root.path().join("app/.ruff_cache/0.12.3/42")).unwrap(),
        b"fixture"
    );
}

#[test]
fn cli_clean_pytest_only_reports_marker_backed_builtin_values() {
    let root = tempfile::tempdir().unwrap();
    for name in [
        "project/pyproject.toml",
        "project/.pytest_cache/.gitignore",
        "project/.pytest_cache/CACHEDIR.TAG",
        "project/.pytest_cache/README.md",
        "project/.pytest_cache/v/cache/nodeids",
        "project/.pytest_cache/v/cache/lastfailed",
        "project/.pytest_cache/v/cache/stepwise",
        "project/.pytest_cache/v/plugin/fixture",
    ] {
        let file = root.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"opaque marker or value").unwrap();
    }
    let plan = json(run(&["clean", path(root.path()), "--kind", "pytest-cache"]));
    let entries = plan["candidates"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(plan["executable"], false);
    assert_eq!(
        plan["candidate_logical_bytes"],
        2 * b"opaque marker or value".len()
    );
    for entry in entries {
        assert_eq!(entry["kind"], "pytest_cache");
        assert_eq!(entry["selected"], false);
        assert_eq!(entry["risk"], "unverified");
        let path = Path::new(entry["path"].as_str().unwrap());
        assert!(matches!(
            path.file_name().unwrap().to_str(),
            Some("nodeids" | "lastfailed")
        ));
        assert_eq!(fs::read(path).unwrap(), b"opaque marker or value");
    }
    assert_eq!(
        fs::read(root.path().join("project/.pytest_cache/v/plugin/fixture")).unwrap(),
        b"opaque marker or value"
    );
}

#[test]
fn cli_clean_firefox_http_only_reports_exact_entry_layout() {
    let area = tempfile::tempdir().unwrap();
    let root = area.path();
    let profile = root.join(".cache/mozilla/firefox/fixture.default");
    let hash = "0123456789ABCDEF0123456789ABCDEF01234567";
    let exact = profile.join("cache2/entries").join(hash);
    let files = [
        (exact.clone(), "fixture bytes"),
        (profile.join("cookies.sqlite"), "unrelated"),
        (profile.join("places.sqlite"), "unrelated"),
        (profile.join("cache2/index"), "not an entry"),
        (profile.join("cache2/entries/readme.txt"), "not an entry"),
        (profile.join("cache2/entries/nested").join(hash), "too deep"),
        (
            root.join("other/firefox/profile/cache2/entries").join(hash),
            "lookalike",
        ),
    ];
    for (file, content) in &files {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        profile.join("cookies.sqlite"),
        profile.join("cache2/entries/1111111111111111111111111111111111111111"),
    )
    .unwrap();

    // Both a broad scan and a scan rooted at the selected browser profile
    // recognize the same entry without opening it or other profile files.
    for scope in [root, profile.as_path()] {
        let report = json(run(&["clean", path(scope), "--kind", "firefox-http"]));
        assert_eq!(report["executable"], false);
        assert_eq!(report["candidate_logical_bytes"], 13);
        let candidates = report["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 1);
        let candidate = &candidates[0];
        assert_eq!(candidate["kind"], "firefox_http");
        assert_eq!(candidate["selected"], false);
        assert_eq!(candidate["risk"], "unverified");
        assert_eq!(candidate["path"], path(&exact.canonicalize().unwrap()));
    }
    for (file, content) in files {
        assert_eq!(fs::read(file).unwrap(), content.as_bytes());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn cli_backup_schedule_condition_distinguishes_due_skip_and_error() {
    let dir = tempfile::tempdir().unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let hhmm = |when| format!("{:02}:{:02}", (when / 3600) % 24, (when / 60) % 60);
    let status = |when: &str| {
        Command::new(env!("CARGO_BIN_EXE_pira"))
            .current_dir(dir.path())
            .env("PATH", "")
            .args([
                "backup-schedule-due",
                "--at",
                when,
                "--utc-offset",
                "+00:00",
            ])
            .output()
            .unwrap()
            .status
            .code()
    };
    assert_eq!(status(&hhmm(now)), Some(0));
    assert_eq!(status(&hhmm(now - 3600)), Some(1));
    assert_eq!(status("24:00"), Some(255));
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn cli_systemd_backup_draft_does_not_touch_paths_or_run_commands() {
    let temporary = tempfile::tempdir().unwrap();
    let invoke = |source: &str, offset: &str, weekdays: &str, pin: Option<&str>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pira"));
        command.current_dir(temporary.path()).env("PATH", "").args([
            "backup-schedule-systemd",
            "--pira",
            "/opt/pira bin/pira",
            "--source",
            source,
            "--repository",
            "/missing-backup/repo",
            "--password-file",
            "/missing-keys/password",
            "--at",
            "02:00",
            "--utc-offset",
            offset,
            "--weekdays",
            weekdays,
        ]);
        if let Some(pin) = pin {
            command.args(["--expect-repository-fingerprint", pin]);
        }
        command.output().unwrap()
    };
    let report = json(invoke("/missing-docs/آرشیو", "+03:30", "mon,wed,fri", None));
    assert_eq!(report["configured"], false);
    assert_eq!(report["source_identity_verified"], false);
    assert_eq!(report["repository_identity_verified"], false);
    assert_eq!(report["repository_guarded_at_runtime"], false);
    assert_eq!(report["removable_media_supported"], false);
    let service = report["files"][0]["contents"].as_str().unwrap();
    let timer = report["files"][1]["contents"].as_str().unwrap();
    assert!(service.contains(r#"ExecStart="/opt/pira bin/pira" backup"#));
    assert!(service.contains(r#"create "/missing-docs/آرشیو""#));
    assert!(service.contains("Do not use removable or replaceable mounts."));
    assert!(!service.contains("forget"));
    assert!(!service.contains("--expect-repository-fingerprint"));
    assert!(timer.contains("OnCalendar=Tue,Thu,Sun *-*-* 22:30:00 UTC"));
    assert!(timer.contains("Persistent=no"));
    assert!(timer.contains("AccuracySec=1s"));
    assert_eq!(report["start_window_seconds"], 120);
    assert!(service.contains(
        r#"ExecCondition="/opt/pira bin/pira" backup-schedule-due --at "02:00" --utc-offset "+03:30" --weekdays "mon,wed,fri""#
    ));
    assert!(timer.contains("WakeSystem=no"));
    assert!(fs::read_dir(temporary.path()).unwrap().next().is_none());
    assert!(
        !invoke("/missing-backup", "+03:30", "mon", None)
            .status
            .success()
    );
    assert!(!invoke("/invalid%h", "+03:30", "mon", None).status.success());
    assert!(
        !invoke("/invalid$HOME", "+03:30", "mon", None)
            .status
            .success()
    );
    assert!(
        !invoke("/missing-docs", "+03:30", "mon,mon", None)
            .status
            .success()
    );

    let pin = format!("v1:1:2:{}", "a".repeat(64));
    let guarded = json(invoke(
        "/missing-docs/آرشیو",
        "+03:30",
        "mon,wed,fri",
        Some(&pin),
    ));
    assert_eq!(guarded["configured"], false);
    assert_eq!(guarded["source_identity_verified"], false);
    assert_eq!(guarded["repository_identity_verified"], false);
    assert_eq!(guarded["repository_guarded_at_runtime"], true);
    assert_eq!(guarded["removable_media_supported"], false);
    assert_eq!(guarded["files"][1], report["files"][1]);
    let service = guarded["files"][0]["contents"].as_str().unwrap();
    assert!(service.contains(&format!(
        r#"create "/missing-docs/آرشیو" --expect-repository-fingerprint "{pin}""#
    )));
    for bad in [
        String::new(),
        format!("{pin}\nExecStart=/invalid"),
        format!("{pin}%h"),
        format!("{pin}\""),
        format!("{pin}:another-field"),
        format!("v2:1:2:{}", "a".repeat(64)),
        format!("v1:0001:2:{}", "a".repeat(64)),
        format!("v1:10000000000000000:2:{}", "a".repeat(64)),
        format!("v1:1:2:{}", "A".repeat(64)),
        format!("v1:1:2:{}", "a".repeat(63)),
    ] {
        let rejected = invoke("/missing-docs", "+03:30", "mon", Some(&bad));
        assert!(!rejected.status.success());
        assert!(rejected.stdout.is_empty());
    }
    assert!(fs::read_dir(temporary.path()).unwrap().next().is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn cli_systemd_backup_draft_carries_a_real_pin_and_refuses_a_replacement() {
    use std::os::unix::fs::PermissionsExt;

    let area = tempfile::tempdir().unwrap();
    let root = area.path().canonicalize().unwrap();
    let source = root.join("fixture source");
    let repo = root.join("fixture repo");
    let displaced = root.join("old repo");
    let pass = root.join("fixture pass");
    let bin = root.join("fixture bin");
    let marker = root.join("provider-started");
    for directory in [&source, &repo, &bin] {
        fs::create_dir(directory).unwrap();
    }
    fs::write(source.join("payload"), b"fixture payload").unwrap();
    fs::write(repo.join("config"), b"fixture config").unwrap();
    fs::write(&pass, b"fixture password").unwrap();
    fs::set_permissions(&pass, fs::Permissions::from_mode(0o600)).unwrap();

    // A controlled restic stand-in refuses an unanchored repository pathname.
    let provider = bin.join("restic");
    fs::write(
        &provider,
        r#"#!/bin/sh
set -eu
test "$4" = "--repo"
case "$5" in /proc/*/fd/*) ;; *) exit 2 ;; esac
test -f "$5/config"
printf 'ran' > "$PIRA_FIXTURE_MARKER"
printf '{}\n'
"#,
    )
    .unwrap();
    fs::set_permissions(&provider, fs::Permissions::from_mode(0o700)).unwrap();

    let pira = Path::new(env!("CARGO_BIN_EXE_pira"))
        .canonicalize()
        .unwrap();
    let identity = json(run(&["backup-fingerprint", "--repository", path(&repo)]));
    let pin = identity["fingerprint"].as_str().unwrap();
    let draft = json(run(&[
        "backup-schedule-systemd",
        "--pira",
        path(&pira),
        "--source",
        path(&source),
        "--repository",
        path(&repo),
        "--password-file",
        path(&pass),
        "--at",
        "02:00",
        "--utc-offset",
        "+03:30",
        "--expect-repository-fingerprint",
        pin,
    ]));
    assert!(!marker.exists(), "rendering launched the provider");

    // Assert the unit emitted these exact literal arguments, then execute
    // them directly in the fixture; never ask systemd to install or run it.
    let exact = format!(
        r#"ExecStart="{}" backup --repository "{}" --password-file "{}" create "{}" --expect-repository-fingerprint "{}""#,
        pira.display(),
        repo.display(),
        pass.display(),
        source.display(),
        pin
    );
    let service = draft["files"][0]["contents"].as_str().unwrap();
    assert!(service.lines().any(|line| line == exact));
    let launch = || {
        Command::new(&pira)
            .env("PATH", &bin)
            .env("PIRA_FIXTURE_MARKER", &marker)
            .args([
                "backup",
                "--repository",
                path(&repo),
                "--password-file",
                path(&pass),
                "create",
                path(&source),
                "--expect-repository-fingerprint",
                pin,
            ])
            .output()
            .unwrap()
    };
    assert_eq!(json(launch())["repository_fingerprint_matched"], true);
    assert_eq!(fs::read(&marker).unwrap(), b"ran");
    fs::remove_file(&marker).unwrap();

    fs::rename(&repo, &displaced).unwrap();
    fs::create_dir(&repo).unwrap();
    // Even a same-config replacement must not reach the provider.
    fs::copy(displaced.join("config"), repo.join("config")).unwrap();
    let refused = launch();
    assert!(!refused.status.success());
    assert!(refused.stdout.is_empty());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("no backup started"));
    assert!(!marker.exists());
    assert_eq!(
        fs::read(source.join("payload")).unwrap(),
        b"fixture payload"
    );
}

#[test]
fn cli_backup_schedule_preview_is_password_free_and_does_not_write() {
    let area = tempfile::tempdir().unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_pira"))
            .current_dir(area.path())
            .env("PATH", "")
            .args(args)
            .output()
            .unwrap()
    };
    let plan = json(invoke(&[
        "backup-schedule-preview",
        "--at",
        "02:00",
        "--utc-offset",
        "-05:00",
    ]));
    assert_eq!(plan["configured"], false);
    assert_eq!(plan["observes_daylight_saving_time"], false);
    let dates = plan["next_runs"].as_array().unwrap();
    assert_eq!(dates.len(), 7);
    assert!(dates.iter().all(|date| {
        date["local_time"]
            .as_str()
            .unwrap()
            .ends_with("T02:00:00-05:00")
    }));
    assert!(dates.windows(2).all(|pair| {
        pair[1]["unix_seconds"].as_i64().unwrap() - pair[0]["unix_seconds"].as_i64().unwrap()
            == 86_400
    }));
    let weekly = json(invoke(&[
        "backup-schedule-preview",
        "--at",
        "02:00",
        "--utc-offset",
        "-05:00",
        "--weekdays",
        "sun",
    ]));
    assert_eq!(weekly["cadence"], "selected-weekdays");
    assert_eq!(weekly["configured"], false);
    assert_eq!(weekly["weekdays"], serde_json::json!(["sun"]));
    let weekly = weekly["next_runs"].as_array().unwrap();
    assert_eq!(weekly.len(), 7);
    assert!(weekly.windows(2).all(|pair| {
        pair[1]["unix_seconds"].as_i64().unwrap() - pair[0]["unix_seconds"].as_i64().unwrap()
            == 7 * 86_400
    }));
    let invalid = invoke(&[
        "backup-schedule-preview",
        "--at",
        "02:00",
        "--utc-offset",
        "local",
    ]);
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
    assert!(fs::read_dir(area.path()).unwrap().next().is_none());
}

#[test]
fn cli_clean_filters_cache_hints_and_preserves_every_file() {
    let area = tempfile::tempdir().unwrap();
    let root = area.path();
    let files = [
        ("pkg/__pycache__/module.cpython-312.pyc", "bytecode"),
        ("pkg/__pycache__/notes.txt", "not bytecode"),
        ("pkg/external.pyc", "not a cache directory"),
        (
            ".npm/_cacache/content-v2/sha1/ab/cd/0123456789abcdef0123456789abcdef0123",
            "npm data",
        ),
        (".npm/_cacache/content-v2/sha512/ab/data", "npm lookalike"),
        (".npm/_cacache/index-v5/ab/index", "npm index"),
        ("ignored/__pycache__/ignored.cpython-312.pyc", "excluded"),
        (
            "AppData/Local/Google/Chrome/User Data/__pycache__/browser.cpython-312.pyc",
            "protected browser fixture",
        ),
        (
            "project/.git/__pycache__/metadata.cpython-312.pyc",
            "protected version-control fixture",
        ),
        (".cache", "ordinary file"),
    ];
    for (name, content) in files {
        let file = root.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    let report = json(run(&[
        "clean",
        path(root),
        "--dry-run",
        "--kind",
        "python-bytecode",
        "--exclude-dir",
        "ignored",
    ]));
    let candidates = report["candidates"].as_array().unwrap();
    assert_eq!(report["scan_complete"], true);
    assert_eq!(report["excluded_directories"], 1);
    assert_eq!(report["executable"], false);
    assert_eq!(report["candidate_logical_bytes"], 8);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0]["kind"], "python_bytecode");
    assert_eq!(candidates[0]["selected"], false);
    assert!(
        candidates[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("module.cpython-312.pyc")
    );

    let report = json(run(&["clean", path(root), "--kind", "npm-content"]));
    let candidates = report["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0]["kind"], "npm_content");
    assert_eq!(report["candidate_logical_bytes"], 8);
    assert_eq!(report["executable"], false);

    let report = json(run(&["clean", path(root), "--kind", "cache-directory"]));
    assert_eq!(report["candidates"].as_array().unwrap().len(), 0);
    for (name, content) in files {
        assert_eq!(fs::read(root.join(name)).unwrap(), content.as_bytes());
    }
    let partial = json(run(&["clean", path(root), "--max-entries", "1"]));
    assert_eq!(partial["scan_complete"], false);
    assert_eq!(partial["executable"], false);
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
    let summary = json(run(&["compare", path(&left), path(&right), "--summary"]));
    assert_eq!(
        summary,
        serde_json::json!({
            "first_only": {"paths":1,"first_bytes":1,"second_bytes":0},
            "second_only": {"paths":1,"first_bytes":0,"second_bytes":1},
            "different_size": {"paths":1,"first_bytes":1,"second_bytes":2},
            "same_size_unverified": {"paths":1,"first_bytes":1,"second_bytes":1},
        })
    );
    assert_eq!(fs::read(left.join("equal-size.txt")).unwrap(), b"a");
    assert_eq!(fs::read(right.join("equal-size.txt")).unwrap(), b"b");
    let failed = run(&["compare", path(&left), path(&area.path().join("missing"))]);
    assert!(!failed.status.success());
    assert!(failed.stdout.is_empty());
    let failed_summary = run(&[
        "compare",
        path(&left),
        path(&area.path().join("missing")),
        "--summary",
    ]);
    assert!(!failed_summary.status.success());
    assert!(failed_summary.stdout.is_empty());

    fs::create_dir(left.join("cache")).unwrap();
    fs::write(left.join("cache/hidden"), "skip").unwrap();
    fs::write(right.join("cache"), "opposite type").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("right.txt", right.join("link")).unwrap();
    let scoped = json(run(&[
        "compare",
        path(&left),
        path(&right),
        "--exclude",
        "cache",
        "--scope-report",
    ]));
    assert_eq!(scoped["summary"], summary);
    assert_eq!(scoped["scope"]["requested_exclusions"], 1);
    assert_eq!(scoped["scope"]["first"]["excluded_directories"], 1);
    assert_eq!(scoped["scope"]["first"]["excluded_file_paths"], 0);
    assert_eq!(scoped["scope"]["second"]["excluded_directories"], 0);
    assert_eq!(scoped["scope"]["second"]["excluded_file_paths"], 1);
    #[cfg(unix)]
    assert_eq!(scoped["scope"]["second"]["skipped_links"], 1);
    assert_eq!(scoped["regular_files_only"], true);
    assert_eq!(scoped["cross_filesystems"], false);
    assert_eq!(scoped["content_verified"], false);
    assert!(!scoped.to_string().contains("hidden"));
    assert!(!scoped.to_string().contains("right.txt"));
    let scoped_rows = json(run(&[
        "compare",
        path(&left),
        path(&right),
        "--exclude",
        "cache",
    ]));
    assert_eq!(scoped_rows, report);
    assert_eq!(fs::read(left.join("cache/hidden")).unwrap(), b"skip");
    assert_eq!(fs::read(right.join("cache")).unwrap(), b"opposite type");
    let bad = run(&[
        "compare",
        path(&left),
        path(&right),
        "--exclude",
        "../outside",
        "--scope-report",
    ]);
    assert!(!bad.status.success());
    assert!(bad.stdout.is_empty());
}

#[test]
fn cli_snapshot_reports_a_created_file_and_never_overwrites_it() {
    let area = tempfile::tempdir().unwrap();
    let root = area.path().join("scan");
    let output = area.path().join("گزارش.json");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("file.txt"), b"abc").unwrap();
    let report = json(run(&["snapshot", path(&root), path(&output)]));
    assert_eq!(report["snapshot"], path(&output));
    assert_eq!(report["complete"], true);
    let original = fs::read(&output).unwrap();
    let snapshot: pira_core::snapshot::Snapshot = serde_json::from_slice(&original).unwrap();
    assert_eq!(snapshot.files.values().copied().collect::<Vec<_>>(), [3]);

    fs::write(root.join("file.txt"), b"longer").unwrap();
    let failed = run(&["snapshot", path(&root), path(&output)]);
    assert!(!failed.status.success());
    assert!(failed.stdout.is_empty());
    assert_eq!(fs::read(output).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn cli_snapshot_rejects_non_utf8_output_without_creating_a_file() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let area = tempfile::tempdir().unwrap();
    let root = area.path().join("scan");
    let output = area.path().join(OsStr::from_bytes(b"snapshot-\xff.json"));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("file.txt"), b"abc").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_pira"))
        .arg("snapshot")
        .arg(&root)
        .arg(&output)
        .output()
        .unwrap();

    assert!(!result.status.success());
    assert!(
        !output.exists(),
        "failed command still created the snapshot"
    );
    assert!(result.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("snapshot output path must be valid UTF-8"));
    assert!(!stderr.contains("panicked"));
}

#[test]
#[ignore = "requires a restic executable on PATH"]
fn cli_restic_round_trip_layered_retention_is_read_only() {
    use serde_json::Value;

    let area = tempfile::tempdir().unwrap();
    let source = area.path().join("source");
    let repo = area.path().join("repo");
    let password = area.path().join("password");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&repo).unwrap();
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
        Command::new(env!("CARGO_BIN_EXE_pira"))
            .args(args)
            .env("TZ", "UTC")
            .output()
            .unwrap()
    };
    json(backup(&["init"]));

    // Distinct fixtures for month, week, day, and multiple snapshots on the last day.
    let times = [
        "2024-01-03 12:00:00",
        "2024-02-07 12:00:00",
        "2024-04-01 12:00:00",
        "2024-04-08 12:00:00",
        "2024-04-09 10:00:00",
        "2024-04-09 12:00:00",
    ];
    for time in times {
        fs::write(source.join("content"), time).unwrap();
        let mut command = Command::new("restic");
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("RESTIC_")
            {
                command.env_remove(key);
            }
        }
        let result = command
            .env("TZ", "UTC")
            .args([
                "--no-cache",
                "--repo",
                path(&repo),
                "--password-file",
                path(&password),
                "backup",
                "--host",
                "fixture",
                "--time",
                time,
                "--",
                path(&source),
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let before = json(backup(&["list"]));
    let snapshots = before.as_array().unwrap();
    assert_eq!(snapshots.len(), times.len());
    let id = |index: usize| {
        let prefix = times[index].replace(' ', "T");
        snapshots
            .iter()
            .find(|row| row["time"].as_str().unwrap().starts_with(&prefix))
            .unwrap()["id"]
            .as_str()
            .unwrap()
    };

    let latest = json(backup(&["retention-preview", "--keep-last", "1"]));
    assert_eq!(latest["groups"][0]["keep"], serde_json::json!([id(5)]));
    assert_eq!(
        latest["groups"][0]["candidates"].as_array().unwrap().len(),
        5
    );
    assert!(latest.get("keep_daily").is_none());
    let layered = json(backup(&[
        "retention-preview",
        "--keep-last",
        "1",
        "--keep-daily",
        "2",
        "--keep-weekly",
        "2",
        "--keep-monthly",
        "3",
    ]));
    assert_eq!(layered["keep_daily"], 2);
    assert_eq!(layered["keep_weekly"], 2);
    assert_eq!(layered["keep_monthly"], 3);
    assert_eq!(layered["recoverability_verification"], "not_performed");
    let groups = layered["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    let mut kept = groups[0]["keep"]
        .as_array()
        .unwrap()
        .iter()
        .map(Value::as_str)
        .collect::<Option<Vec<_>>>()
        .unwrap();
    let mut expected = [id(0), id(1), id(2), id(3), id(5)];
    kept.sort_unstable();
    expected.sort_unstable();
    assert_eq!(kept, expected);
    assert_eq!(groups[0]["candidates"], serde_json::json!([id(4)]));
    assert_eq!(json(backup(&["list"])), before);
    assert!(fs::read_dir(repo.join("locks")).unwrap().next().is_none());

    for flag in ["--keep-daily", "--keep-weekly", "--keep-monthly"] {
        let invalid = backup(&["retention-preview", "--keep-last", "1", flag, "0"]);
        assert!(!invalid.status.success());
        assert!(invalid.stdout.is_empty());
    }
}

#[cfg(target_os = "linux")]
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
        source.join("نسخه-report.txt"),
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
    pira_core::backup::check_bounded(&repo, &password).unwrap();
    let snapshots = json(backup(&["list"]));
    let id = snapshots[0]["id"].as_str().unwrap();
    assert_eq!(id.len(), 64);
    let restore_preview = json(backup(&["preview-restore", id, path(&destination)]));
    assert_eq!(restore_preview["snapshot"], id);
    assert!(!destination.exists());
    assert_eq!(json(backup(&["list"])), snapshots);
    fs::write(
        source.join("نسخه-report.txt"),
        b"newer version with different size",
    )
    .unwrap();
    json(backup(&["create", path(&source)]));
    let updated = json(backup(&["list"]));
    assert_eq!(updated.as_array().unwrap().len(), 2);
    assert!(
        updated
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == id)
    );

    let preview = json(backup(&["retention-preview", "--keep-last", "1"]));
    assert_eq!(preview["mode"], "retention-preview");
    assert_eq!(preview["recoverability_verification"], "not_performed");
    assert_eq!(preview["keep_last"], 1);
    assert_eq!(preview["group_by"], serde_json::json!(["host", "paths"]));
    let groups = preview["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["candidates"], serde_json::json!([id]));
    assert_eq!(groups[0]["keep"].as_array().unwrap().len(), 1);
    assert_ne!(groups[0]["keep"][0], id);
    assert_eq!(json(backup(&["list"])), updated);
    assert!(fs::read_dir(repo.join("locks")).unwrap().next().is_none());
    let invalid = backup(&["retention-preview", "--keep-last", "0"]);
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());

    let unverified = area.path().join("unverified");
    let failed = backup(&["restore", &"f".repeat(64), path(&unverified)]);
    assert!(!failed.status.success());
    assert!(failed.stdout.is_empty());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("restore was not verified"));
    assert!(unverified.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            unverified.metadata().unwrap().permissions().mode() & 0o077,
            0
        );
    }
    assert!(
        !backup(&["restore", "latest", path(&destination)])
            .status
            .success()
    );
    assert!(!destination.exists());

    fs::write(&password, b"wrong fixture password").unwrap();
    let wrong_password = backup(&["list"]);
    assert!(!wrong_password.status.success());
    assert!(wrong_password.stdout.is_empty());
    fs::write(&password, b"fixture-only passphrase").unwrap();

    let result = json(backup(&["restore", id, path(&destination)]));
    assert_eq!(result["verified"], true);
    let restored =
        find_fixture(&destination, "نسخه-report.txt").expect("restic did not restore the fixture");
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
    assert_eq!(
        fs::read(source.join("نسخه-report.txt")).unwrap(),
        b"newer version with different size"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let denied = source.join("unreadable.txt");
        fs::write(&denied, b"not in the incomplete snapshot").unwrap();
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
        // Elevated processes can ignore these bits; they cannot exercise this case.
        if fs::File::open(&denied).is_err() {
            let incomplete = backup(&["create", path(&source)]);
            assert!(!incomplete.status.success());
            assert!(incomplete.stdout.is_empty());
            assert!(String::from_utf8_lossy(&incomplete.stderr).contains("incomplete snapshot"));
            let snapshots = json(backup(&["list"]));
            assert_eq!(snapshots.as_array().unwrap().len(), 3);
            let partial_id = snapshots
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| {
                    !updated
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|old| old["id"] == entry["id"])
                })
                .unwrap()["id"]
                .as_str()
                .unwrap();
            let preview = json(backup(&["retention-preview", "--keep-last", "1"]));
            assert_eq!(preview["recoverability_verification"], "not_performed");
            assert_eq!(
                preview["groups"][0]["keep"],
                serde_json::json!([partial_id])
            );
            assert!(
                preview["groups"][0]["candidates"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|candidate| candidate == id)
            );
            assert_eq!(json(backup(&["list"])), snapshots);
            assert!(fs::read_dir(repo.join("locks")).unwrap().next().is_none());
            // Repository integrity checks stored data, not the omitted file.
            json(backup(&["check"]));
        }
    }

    // Damage only a disposable pack and require the desktop helper to refuse
    // success without repairing or rewriting the pack.
    let pack = fs::read_dir(repo.join("data"))
        .unwrap()
        .map(Result::unwrap)
        .flat_map(|bucket| fs::read_dir(bucket.path()).unwrap())
        .map(Result::unwrap)
        .next()
        .unwrap()
        .path();
    let mut damaged = fs::read(&pack).unwrap();
    damaged[0] ^= 1;
    let original_permissions = fs::metadata(&pack).unwrap().permissions();
    let mut writable_permissions = original_permissions.clone();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        writable_permissions.set_mode(original_permissions.mode() | 0o200);
    }
    #[cfg(windows)]
    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "This Windows-only test clears FILE_ATTRIBUTE_READONLY on its disposable pack; Unix changes only the owner-write bit above"
    )]
    {
        writable_permissions.set_readonly(false);
    }
    fs::set_permissions(&pack, writable_permissions).unwrap();
    fs::write(&pack, &damaged).unwrap();
    fs::set_permissions(&pack, original_permissions).unwrap();
    assert!(pira_core::backup::check_bounded(&repo, &password).is_err());
    assert_eq!(fs::read(&pack).unwrap(), damaged);
}

#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
#[test]
fn cli_sync_reviews_fresh_plan_and_never_overwrites_or_follows_links() {
    use std::os::unix::fs::symlink;
    let area = tempfile::tempdir().unwrap();
    let source = area.path().join("source");
    let destination = area.path().join("destination");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&destination).unwrap();
    fs::write(source.join("fresh"), b"original").unwrap();
    fs::write(source.join("exists"), b"do not copy over").unwrap();
    fs::write(destination.join("exists"), b"keep").unwrap();
    fs::write(destination.join("destination-only"), b"keep this too").unwrap();
    fs::write(source.join(".secret"), b"not part of the default scope").unwrap();
    fs::create_dir(source.join("nested")).unwrap();
    symlink(destination.join("destination-only"), source.join("linked")).unwrap();
    let preview = || json(run(&["sync", path(&source), path(&destination)]));
    let first = preview();
    assert_eq!(first["plan"]["copy"][0]["name"], "fresh");
    assert_eq!(first["plan"]["copy"].as_array().unwrap().len(), 1);
    assert_eq!(first["plan"]["skipped"], 3);
    assert!(!destination.join("fresh").exists());
    let apply = |token: &str| {
        run(&[
            "sync",
            path(&source),
            path(&destination),
            "--approve",
            token,
        ])
    };
    fs::write(source.join("fresh"), b"changed!").unwrap();
    assert!(!apply(first["approval"].as_str().unwrap()).status.success());
    assert!(!destination.join("fresh").exists());
    let second = preview();
    symlink(area.path().join("outside"), destination.join("fresh")).unwrap();
    assert!(!apply(second["approval"].as_str().unwrap()).status.success());
    assert!(!area.path().join("outside").exists());
    fs::remove_file(destination.join("fresh")).unwrap();
    let third = preview();
    let result = json(apply(third["approval"].as_str().unwrap()));
    assert_eq!(result["complete"], true);
    assert_eq!(result["copied"][0], "fresh");
    assert_eq!(fs::read(destination.join("fresh")).unwrap(), b"changed!");
    assert_eq!(fs::read(destination.join("exists")).unwrap(), b"keep");
    assert!(destination.join("destination-only").exists());
    assert!(source.join("fresh").exists());
    assert!(!destination.join("linked").exists());
    assert!(!destination.join(".secret").exists());

    let alias = area.path().join("alias");
    symlink(&source, &alias).unwrap();
    assert!(
        !run(&["sync", path(&alias), path(&destination)])
            .status
            .success()
    );
    assert!(
        !run(&["sync", path(&source), path(&source.join("nested"))])
            .status
            .success()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn cli_cargo_quarantine_requires_review_and_restores_without_clobbering() {
    use std::os::unix::fs::symlink;
    let area = tempfile::tempdir().unwrap();
    let profile = area.path().join("target/debug");
    fs::create_dir_all(&profile).unwrap();
    fs::write(area.path().join("Cargo.toml"), "[workspace]\n").unwrap();
    fs::write(
        area.path().join("target/CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    )
    .unwrap();
    fs::write(profile.join(".cargo-lock"), "").unwrap();
    let selected = profile.join("proof.d");
    fs::write(&selected, "first version").unwrap();
    let project = path(area.path());
    let preview = || json(run(&["quarantine-cargo", project, "proof.d"]));
    let first = preview();
    assert_eq!(first["permanent_deletion"], false);
    assert_eq!(first["reclaimed_bytes"], 0);
    assert!(!profile.join(".pira-quarantine").exists());
    assert!(selected.exists());
    let apply = |id: &str| run(&["quarantine-cargo", project, "proof.d", "--approve", id]);
    fs::write(&selected, "second version").unwrap();
    assert!(!apply(first["approval"].as_str().unwrap()).status.success());
    assert!(selected.exists());
    assert!(!profile.join(".pira-quarantine").exists());
    fs::write(area.path().join("outside.d"), "outside").unwrap();
    symlink(area.path().join("outside.d"), profile.join("link.d")).unwrap();
    assert!(
        !run(&["quarantine-cargo", project, "link.d"])
            .status
            .success()
    );
    assert!(
        !run(&["quarantine-cargo", project, "../outside.d"])
            .status
            .success()
    );
    assert_eq!(fs::read(area.path().join("outside.d")).unwrap(), b"outside");
    let reviewed = preview();
    let id = reviewed["approval"].as_str().unwrap();
    let result = json(apply(id));
    assert_eq!(result["receipt"], id);
    assert_eq!(result["reclaimed_bytes"], 0);
    assert!(!selected.exists());
    let restore = || run(&["restore-cargo", project, id]);
    fs::write(&selected, "rebuilt").unwrap();
    assert!(!restore().status.success());
    assert_eq!(fs::read(&selected).unwrap(), b"rebuilt");
    fs::remove_file(&selected).unwrap();
    assert_eq!(json(restore())["mode"], "restored");
    assert_eq!(fs::read(&selected).unwrap(), b"second version");
    assert!(!restore().status.success());
}

#[cfg(target_os = "linux")]
#[test]
fn cli_cleanup_holds_refuse_known_protected_scopes_and_leave_no_journal() {
    use std::os::unix::fs::PermissionsExt;

    let area = tempfile::Builder::new()
        .prefix("pira-cleanup-policy-cli-")
        .tempdir_in(std::env::current_dir().unwrap())
        .unwrap();
    for scope in [
        "AppData/Local/Google/CHROMIUM/Nested",
        "Library/Caches/COM.APPLE.SAFARI/Project",
        "relocated/Trash/files/Project",
        "work/chrome-extension-project",
    ] {
        let project = area.path().join(scope);
        let debug = project.join("target/debug");
        fs::create_dir_all(&debug).unwrap();
        fs::set_permissions(&project, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(project.join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::write(
            project.join("target/CACHEDIR.TAG"),
            "Signature: 8a477f597d28d172789f06886806bc55\n",
        )
        .unwrap();
        fs::write(project.join("A.tmp"), "A fixture").unwrap();
        fs::write(project.join("B.tmp"), "B fixture").unwrap();
        fs::write(debug.join(".cargo-lock"), "").unwrap();
        fs::write(debug.join("proof.d"), "Cargo fixture").unwrap();
        let commands = [
            vec!["quarantine-file", path(&project), "A.tmp"],
            vec!["quarantine-batch", path(&project), "A.tmp", "B.tmp"],
            vec!["quarantine-cargo", path(&project), "proof.d"],
        ];
        if scope == "work/chrome-extension-project" {
            // Exact known path components, not substring matching.
            for args in commands {
                assert!(json(run(&args))["approval"].is_string(), "{args:?}");
            }
            fs::write(project.join("Cookies.sqlite"), "profile fixture").unwrap();
            for args in [
                vec!["quarantine-file", path(&project), "Cookies.sqlite"],
                vec![
                    "quarantine-batch",
                    path(&project),
                    "A.tmp",
                    "Cookies.sqlite",
                ],
            ] {
                let reply = run(&args);
                assert!(!reply.status.success(), "{args:?}");
                assert!(
                    String::from_utf8_lossy(&reply.stderr).contains("known browser profile files")
                );
            }
            assert_eq!(
                fs::read(project.join("Cookies.sqlite")).unwrap(),
                b"profile fixture"
            );
        } else {
            let old_approval = "0".repeat(64);
            for mut args in commands {
                for phase in ["preview", "apply"] {
                    if phase == "apply" {
                        args.extend(["--approve", old_approval.as_str()]);
                    }
                    let reply = run(&args);
                    assert!(!reply.status.success(), "{args:?} {phase}");
                    assert!(reply.stdout.is_empty(), "{args:?} {phase}");
                    assert!(
                        String::from_utf8_lossy(&reply.stderr).contains("protected folders"),
                        "{args:?} {phase}: {}",
                        String::from_utf8_lossy(&reply.stderr)
                    );
                }
            }
        }
        assert!(!project.join(".pira-organizer").exists(), "{scope}");
        assert!(!debug.join(".pira-quarantine").exists(), "{scope}");
        assert_eq!(fs::read(project.join("A.tmp")).unwrap(), b"A fixture");
        assert_eq!(fs::read(project.join("B.tmp")).unwrap(), b"B fixture");
        assert_eq!(fs::read(debug.join("proof.d")).unwrap(), b"Cargo fixture");
    }
}

#[test]
fn cli_new_file_types_are_consistent_across_scan_summary_catalog_and_cleanup_filters() {
    let area = tempfile::tempdir().unwrap();
    let root = area.path().join("fixture");
    let store = area.path().join("catalog");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&store).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&store, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let fixture = [
        ("weights.gguf", "ai_model"),
        ("libfoo.so.2", "compiled"),
        ("font.TTF", "font"),
        ("history.sqlite", "data"),
        ("disk.iso", "disk_image"),
        ("weights.pt", "other"),
        ("keep.txt", "document"),
    ];
    for (name, _) in fixture {
        fs::write(root.join(name), b"not a valid format body").unwrap();
    }
    let full = json(run(&["scan", path(&root)]));
    let summary = json(run(&["scan", path(&root), "--summary"]));
    assert_eq!(summary["category_bytes"], full["category_bytes"]);
    assert_eq!(
        summary["logical_bytes"],
        7 * b"not a valid format body".len()
    );
    let files = full["files"].as_array().unwrap();
    for (name, category) in fixture {
        let row = files
            .iter()
            .find(|row| {
                Path::new(row["path"].as_str().unwrap())
                    .file_name()
                    .unwrap()
                    == name
            })
            .unwrap();
        assert_eq!(row["category"], category);
        assert_eq!(
            summary["category_bytes"][category],
            b"not a valid format body".len()
        );
    }
    assert_eq!(
        json(run(&[
            "catalog",
            "--store",
            path(&store),
            "refresh",
            path(&root)
        ]))["entries"],
        7
    );
    for (name, category) in fixture {
        let result = json(run(&[
            "catalog",
            "--store",
            path(&store),
            "search",
            path(&root),
            "",
            "--category",
            category,
        ]));
        assert_eq!(result["matches"].as_array().unwrap().len(), 1);
        assert_eq!(result["matches"][0]["relative_path"], name);
        assert_eq!(result["matches"][0]["category"], category);
        let review = json(run(&["clean", path(&root), "--category", category]));
        assert_eq!(review["executable"], false);
        assert!(review["candidates"].as_array().unwrap().is_empty());
        assert_eq!(
            fs::read(root.join(name)).unwrap(),
            b"not a valid format body"
        );
    }
}

#[test]
fn cli_direct_scan_json_matches_typed_inventory_and_reports_partial_scan() {
    let root = tempfile::tempdir().unwrap();
    for (name, data) in [
        ("گزارش.txt", b"one".as_slice()),
        ("Photo.PNG", b"two".as_slice()),
        ("empty", b"".as_slice()),
    ] {
        fs::write(root.path().join(name), data).unwrap();
    }
    let opts = pira_core::scan::ScanOptions::default();
    let expected = serde_json::to_value(
        pira_core::scan::scan(
            root.path(),
            &opts,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(json(run(&["scan", path(root.path())])), expected);
    let partial = json(run(&["scan", path(root.path()), "--max-entries", "1"]));
    assert_eq!(partial["truncated"], true);
    assert_eq!(partial["files"].as_array().unwrap().len(), 1);
}

// A Unix OsString can contain bytes that a particular filesystem cannot store.
// APFS rejects invalid UTF-8 filenames with EILSEQ; other I/O errors remain
// fixture failures, not an excuse to omit the CLI assertions.
#[cfg(unix)]
fn write_non_utf8_fixture(root: &Path, name: &[u8], data: &[u8]) -> bool {
    use std::os::unix::ffi::OsStringExt;
    let path = root.join(std::ffi::OsString::from_vec(name.to_vec()));
    match fs::write(&path, data) {
        Ok(()) => true,
        Err(error) => {
            #[cfg(target_os = "macos")]
            if error.raw_os_error() == Some(92) {
                // Darwin EILSEQ
                eprintln!(
                    "Filesystem rejected the non-UTF-8 fixture (EILSEQ); the in-memory inventory test still exercises the JSON guard."
                );
                return false;
            }
            panic!("could not write non-UTF-8 fixture: {error}");
        }
    }
}

#[cfg(unix)]
#[test]
fn cli_scan_does_not_publish_partial_json_for_non_utf8_names() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("normal.txt"), b"one").unwrap();
    if !write_non_utf8_fixture(root.path(), b"raw-\xff.txt", b"two") {
        assert_eq!(json(run(&["scan", path(root.path())]))["logical_bytes"], 3);
        return;
    }
    let result = run(&["scan", path(root.path())]);
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("exact UTF-8 JSON"));
}

#[test]
fn cli_scan_summary_is_logical_only_and_has_no_file_rows() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("a.txt"), b"123").unwrap();
    fs::write(root.path().join("b.png"), b"45").unwrap();
    let full = json(run(&["scan", path(root.path())]));
    let summary = json(run(&["scan", path(root.path()), "--summary"]));
    assert_eq!(summary["mode"], "logical_summary");
    assert_eq!(summary["files"], 2);
    assert_eq!(summary["logical_bytes"], full["logical_bytes"]);
    assert_eq!(summary["category_bytes"], full["category_bytes"]);
    assert!(summary["allocated_bytes"].is_null());
    assert_eq!(summary["truncated"], false);
}

#[test]
fn cli_share_scan_summary_omits_paths_and_retains_coverage() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("private-exclusion")).unwrap();
    fs::write(root.path().join("private-exclusion/hidden.txt"), b"hidden").unwrap();
    fs::write(root.path().join("private-name.txt"), b"abc").unwrap();
    fs::write(root.path().join("private-photo.png"), b"de").unwrap();
    let args = [
        "scan",
        path(root.path()),
        "--share-summary",
        "--exclude-dir",
        "private-exclusion",
    ];
    let result = run(&args);
    assert!(result.status.success());
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(!text.contains(path(root.path())));
    assert!(!text.contains("private-"));
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["mode"], "logical_share_summary");
    assert_eq!(report["paths_omitted"], true);
    assert_eq!(report["files"], 2);
    assert_eq!(report["logical_bytes"], 5);
    assert_eq!(report["excluded_directories"], 1);
    assert_eq!(report["error_count"], 0);
    assert!(report.get("root").is_none());
    assert!(report.get("errors").is_none());
    assert!(report["allocated_bytes"].is_null());
    assert_eq!(report["truncated"], false);
    let limited = json(run(&[
        "scan",
        path(root.path()),
        "--share-summary",
        "--max-entries",
        "1",
    ]));
    assert_eq!(limited["truncated"], true);
    assert_eq!(limited["max_entries"], 1);
    assert_eq!(limited["files"], 1);
    let conflict = run(&["scan", path(root.path()), "--share-summary", "--summary"]);
    assert!(!conflict.status.success());
    assert!(conflict.stdout.is_empty());
    #[cfg(unix)]
    {
        if !write_non_utf8_fixture(root.path(), b"private-raw-\xff.txt", b"xyz") {
            return;
        }
        let result = run(&args);
        assert!(result.status.success());
        let text = String::from_utf8(result.stdout).unwrap();
        assert!(!text.contains("private-"));
        let report: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(report["files"], 3);
        assert_eq!(report["logical_bytes"], 8);
    }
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

#[test]
fn cli_scan_reports_excluded_folders_and_leaves_them_untouched() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("cache")).unwrap();
    fs::write(root.path().join("cache/private.txt"), b"keep").unwrap();
    fs::write(root.path().join("cache-summary.txt"), b"scan").unwrap();
    let report = json(run(&["scan", path(root.path()), "--exclude-dir", "cache"]));
    assert_eq!(report["excluded_directories"], 1);
    assert_eq!(report["logical_bytes"], 4);
    assert_eq!(report["files"].as_array().unwrap().len(), 1);
    assert_eq!(
        fs::read(root.path().join("cache/private.txt")).unwrap(),
        b"keep"
    );
    let invalid = run(&["scan", path(root.path()), "--exclude-dir", "../cache"]);
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn cli_smart_refuses_non_devices_and_requires_nvme_wake_consent() {
    let bad = run(&["smart", "/dev/sda1"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("InvalidDevice"));
    let nvme = run(&["smart", "/dev/nvme9999999"]);
    assert!(!nvme.status.success());
    assert!(String::from_utf8_lossy(&nvme.stderr).contains("WakeConsentRequired"));
    assert!(bad.stdout.is_empty() && nvme.stdout.is_empty());
}

#[test]
fn cli_history_records_and_lists_aggregate_growth_without_exposing_file_names() {
    let source = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(store.path(), fs::Permissions::from_mode(0o700)).unwrap();
    }
    let record = || {
        [
            "history",
            "--store",
            path(store.path()),
            "record",
            path(source.path()),
        ]
    };
    let file = source.path().join("private-file-name.txt");
    fs::write(&file, b"1").unwrap();
    assert_eq!(json(run(&record()))["logical_bytes"], 1);
    fs::write(&file, b"1234").unwrap();
    assert_eq!(json(run(&record()))["logical_bytes"], 4);
    fs::write(&file, b"not yet recorded").unwrap();
    let output = run(&[
        "history",
        "--store",
        path(store.path()),
        "list",
        path(source.path()),
    ]);
    assert!(!String::from_utf8_lossy(&output.stdout).contains("private-file-name"));
    let points = json(output);
    assert_eq!(points[1]["logical_change_bytes"], 3);
    assert_eq!(points[1]["logical_bytes"], 4);
}

#[test]
fn cli_catalog_search_uses_last_snapshot_and_keeps_incomplete_refresh_opt_in() {
    let root = tempfile::tempdir().unwrap();
    let area = tempfile::tempdir().unwrap();
    let store = area.path().join("index");
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder.create(&store).unwrap();
    fs::write(root.path().join("Overview.TXT"), b"contents").unwrap();
    fs::write(root.path().join("other.png"), b"img").unwrap();
    fs::write(root.path().join("کوییز-۱.pdf"), b"first").unwrap();
    fs::write(root.path().join("كوييز-۱.pdf"), b"second").unwrap();
    let r = path(root.path());
    let s = path(&store);
    assert_eq!(
        json(run(&["catalog", "--store", s, "refresh", r]))["entries"],
        4
    );
    let search = || {
        json(run(&[
            "catalog",
            "--store",
            s,
            "search",
            r,
            "overview",
            "--category",
            "document",
        ]))
    };
    assert_eq!(search()["matches"][0]["relative_path"], "Overview.TXT");
    assert_eq!(search()["matches"][0]["logical_bytes"], 8);
    let compatible = json(run(&[
        "catalog",
        "--store",
        s,
        "search",
        r,
        "کوییز",
        "--persian",
    ]));
    assert_eq!(compatible["matches"][0]["relative_path"], "كوييز-۱.pdf");
    assert_eq!(compatible["matches"][1]["relative_path"], "کوییز-۱.pdf");

    assert!(
        !run(&["catalog", "--store", s, "refresh", r, "--max-entries", "1"])
            .status
            .success()
    );
    fs::remove_file(root.path().join("Overview.TXT")).unwrap();
    assert_eq!(search()["summary"]["entries"], 4);
    assert_eq!(search()["matches"][0]["relative_path"], "Overview.TXT");
}

#[cfg(target_os = "linux")]
#[test]
fn cli_organizer_reviews_then_undoes_one_file_without_replacing_an_occupant() {
    use std::os::unix::fs::PermissionsExt;

    // A system temporary directory may be tmpfs; this disposable fixture uses
    // the checkout volume so the durable, local-filesystem path can be tested.
    let folder = tempfile::Builder::new()
        .prefix("pira-organizer-cli-")
        .tempdir_in(std::env::current_dir().unwrap())
        .unwrap();
    let root = folder.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    let source = "گزارش.tar.gz";
    let target = "مرتب-007.gz";
    let original = b"fixture bytes\0\xff";
    fs::write(root.join(source), original).unwrap();
    let command = [
        "organize-rename",
        path(root),
        source,
        "--prefix",
        "مرتب",
        "--start",
        "7",
    ];
    let review = json(run(&command));
    assert_eq!(review["state"], "review_only");
    assert_eq!(review["proposed"], target);
    assert!(!root.join(".pira-organizer").exists());
    let id = review["approval"].as_str().unwrap();
    let mut apply = command.to_vec();
    apply.extend(["--approve", id]);
    let applied = json(run(&apply));
    assert_eq!(applied["state"], "renamed");
    assert!(!root.join(source).exists());
    assert_eq!(fs::read(root.join(target)).unwrap(), original);

    let inspected = json(run(&["organize-receipt", path(root), id]));
    let undo_token = inspected["undo_approval"].as_str().unwrap();
    let undo = ["organize-receipt", path(root), id, "--undo", undo_token];
    fs::write(root.join(source), b"new occupant").unwrap();
    let failed = run(&undo);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("undo_blocked_original_occupied"));
    assert_eq!(fs::read(root.join(source)).unwrap(), b"new occupant");
    assert_eq!(fs::read(root.join(target)).unwrap(), original);

    fs::rename(root.join(source), root.join("separate-occupant")).unwrap();
    let restored = json(run(&undo));
    assert_eq!(restored["state"], "restored");
    assert_eq!(fs::read(root.join(source)).unwrap(), original);
    assert!(!root.join(target).exists());
    assert_eq!(
        fs::read(root.join("separate-occupant")).unwrap(),
        b"new occupant"
    );
    assert!(
        restored["saved_catalogs"]
            .as_str()
            .unwrap()
            .contains("explicitly")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn cli_manual_quarantine_holds_private_bytes_and_restores_without_clobber() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::Builder::new()
        .prefix("pira-manual-hold-cli-")
        .tempdir_in(std::env::current_dir().unwrap())
        .unwrap();
    let root = folder.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    let name = "گزارش.tmp";
    fs::write(root.join(name), b"fixture hold\0\x80").unwrap();
    let review = json(run(&["quarantine-file", path(root), name]));
    let id = review["approval"].as_str().unwrap();
    assert!(!root.join(".pira-organizer").exists());
    let held = json(run(&["quarantine-file", path(root), name, "--approve", id]));
    assert_eq!(held["state"], "quarantined");
    assert_eq!(held["reclaimed_bytes"], 0);
    let held_path = root.join(held["held_path"].as_str().unwrap());
    assert_eq!(fs::read(&held_path).unwrap(), b"fixture hold\0\x80");
    assert!(!root.join(name).exists());
    assert!(!run(&["organize-receipt", path(root), id]).status.success());
    let receipt = json(run(&["quarantine-receipt", path(root), id]));
    let approval = receipt["undo_approval"].as_str().unwrap();
    let restore = ["quarantine-receipt", path(root), id, "--restore", approval];
    fs::write(root.join(name), b"new occupant").unwrap();
    assert!(!run(&restore).status.success());
    assert_eq!(fs::read(root.join(name)).unwrap(), b"new occupant");
    assert_eq!(fs::read(&held_path).unwrap(), b"fixture hold\0\x80");
    fs::rename(root.join(name), root.join("separate")).unwrap();
    assert_eq!(json(run(&restore))["state"], "restored");
    assert_eq!(fs::read(root.join(name)).unwrap(), b"fixture hold\0\x80");
    assert_eq!(fs::read(root.join("separate")).unwrap(), b"new occupant");
    assert!(!held_path.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn cli_organizer_batch_round_trips_exact_names_and_never_overwrites() {
    use std::os::unix::fs::PermissionsExt;

    let area = tempfile::Builder::new()
        .prefix("pira-batch-cli-")
        .tempdir_in(std::env::current_dir().unwrap())
        .unwrap();
    let root = area.path().join("private");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let outside = area.path().join("outside.txt");
    fs::write(&outside, b"not selected").unwrap();
    let originals = ["گزارش.tar.gz", "B.JPG"];
    let targets = ["مرتب-۱۰-007.gz", "مرتب-۱۰-008.JPG"];
    let bytes = [b"binary\0\xff".as_slice(), b"independent data".as_slice()];
    for (file, data) in originals.iter().zip(bytes) {
        fs::write(root.join(file), data).unwrap();
    }
    let command = [
        "organize-batch",
        path(&root),
        "--prefix",
        "مرتب-۱۰",
        "--start",
        "7",
        originals[0],
        originals[1],
    ];
    let review = json(run(&command));
    assert_eq!(review["state"], "review_only");
    assert_eq!(review["atomic"], false);
    assert_eq!(review["rows"][0]["proposed"], targets[0]);
    assert_eq!(review["rows"][1]["proposed"], targets[1]);
    assert!(!root.join(".pira-organizer").exists());
    let batch = review["approval"].as_str().unwrap();
    let mut apply = command.to_vec();
    apply.extend(["--approve", batch]);

    fs::write(root.join(targets[1]), b"first destination collision").unwrap();
    assert!(!run(&apply).status.success());
    assert!(!root.join(".pira-organizer").exists());
    assert_eq!(fs::read(root.join(originals[0])).unwrap(), bytes[0]);
    fs::remove_file(root.join(targets[1])).unwrap();

    let applied = json(run(&apply));
    assert_eq!(applied["state"], "completed");
    let inspected = json(run(&["organize-batch-receipt", path(&root), batch]));
    for (i, row) in inspected["rows"].as_array().unwrap().iter().enumerate() {
        assert_eq!(row["state"], "renamed");
        assert_eq!(row["batch_receipt"], batch);
        assert_eq!(fs::read(root.join(targets[i])).unwrap(), bytes[i]);

        let receipt = row["receipt"].as_str().unwrap();
        let token = row["undo_approval"].as_str().unwrap();
        let undo = ["organize-receipt", path(&root), receipt, "--undo", token];
        fs::write(root.join(originals[i]), b"late original occupant").unwrap();
        assert!(!run(&undo).status.success());
        assert_eq!(fs::read(root.join(targets[i])).unwrap(), bytes[i]);
        assert_eq!(
            fs::read(root.join(originals[i])).unwrap(),
            b"late original occupant"
        );
        fs::rename(root.join(originals[i]), root.join(format!("occupant-{i}"))).unwrap();

        assert_eq!(json(run(&undo))["state"], "restored");
        assert_eq!(fs::read(root.join(originals[i])).unwrap(), bytes[i]);
        assert!(!root.join(targets[i]).exists());
    }
    assert_eq!(fs::read(outside).unwrap(), b"not selected");
}

#[cfg(target_os = "linux")]
#[test]
fn cli_hold_batch_needs_exact_path_review_and_restores_individually() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let area = tempfile::Builder::new()
        .prefix("pira-hold-batch-cli-")
        .tempdir_in(std::env::current_dir().unwrap())
        .unwrap();
    let root = area.path().join("original-folder");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let names = ["گزارش.tmp", "notes.txt", "keep.txt"];
    for (name, bytes) in names.iter().zip([b"first", b"other", b"untch"]) {
        fs::write(root.join(name), bytes).unwrap();
    }
    let original_inode = fs::metadata(root.join(names[0])).unwrap().ino();
    let command = ["quarantine-batch", path(&root), names[0], names[1]];
    let review = json(run(&command));
    assert_eq!(review["state"], "review_only");
    assert_eq!(review["reclaimed_bytes"], 0);
    assert_eq!(review["atomic"], false);
    assert_eq!(review["rows"].as_array().unwrap().len(), 2);
    let batch = review["approval"].as_str().unwrap();
    assert!(!root.join(".pira-organizer").exists());
    let renamed = area.path().join("renamed-folder");
    fs::rename(&root, &renamed).unwrap();
    assert!(
        !run(&[
            "quarantine-batch",
            path(&renamed),
            names[0],
            names[1],
            "--approve",
            batch
        ])
        .status
        .success()
    );
    assert!(!renamed.join(".pira-organizer").exists());
    fs::rename(&renamed, &root).unwrap();

    let applied = json(run(&[
        "quarantine-batch",
        path(&root),
        names[0],
        names[1],
        "--approve",
        batch,
    ]));
    assert_eq!(applied["state"], "completed");
    assert_eq!(applied["rows"][0]["state"], "quarantined");
    assert_eq!(applied["rows"][1]["state"], "quarantined");
    assert!(!root.join(names[0]).exists());
    assert!(!root.join(names[1]).exists());
    let held = root.join(applied["rows"][0]["held_path"].as_str().unwrap());
    assert_eq!(fs::read(&held).unwrap(), b"first");
    assert_eq!(fs::metadata(&held).unwrap().ino(), original_inode);
    assert_eq!(fs::read(root.join(names[2])).unwrap(), b"untch");

    let inspected = json(run(&["quarantine-batch-receipt", path(&root), batch]));
    assert_eq!(inspected["state"], "observed");
    assert_eq!(inspected["reclaimed_bytes"], 0);
    assert!(inspected["rows"][0]["undo_approval"].is_null());
    assert!(
        !run(&["organize-batch-receipt", path(&root), batch])
            .status
            .success()
    );
    let receipt = inspected["rows"][0]["receipt"].as_str().unwrap();
    assert_eq!(review["rows"][0]["receipt"], receipt);
    let individual = json(run(&["quarantine-receipt", path(&root), receipt]));
    let restore = individual["undo_approval"].as_str().unwrap();
    assert_eq!(
        json(run(&[
            "quarantine-receipt",
            path(&root),
            receipt,
            "--restore",
            restore
        ]))["state"],
        "restored"
    );
    assert_eq!(fs::read(root.join(names[0])).unwrap(), b"first");
    assert_eq!(
        fs::metadata(root.join(names[0])).unwrap().ino(),
        original_inode
    );
    assert!(!held.exists());
    assert_eq!(
        json(run(&["quarantine-batch-receipt", path(&root), batch]))["rows"][1]["state"],
        "quarantined"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn cli_duplicate_discovery_preserves_access_times_and_collapses_aliases() {
    use std::{fs::FileTimes, time::SystemTime};
    let area = tempfile::tempdir().unwrap();
    let root = area.path();
    let first = root.join("first");
    let second = root.join("copy");
    let alias = root.join("another-name");
    let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_234_567);
    for name in [&first, &second] {
        let mut file = fs::File::create(name).unwrap();
        std::io::Write::write_all(&mut file, b"fixture content").unwrap();
        file.set_times(FileTimes::new().set_accessed(old)).unwrap();
    }
    fs::hard_link(&first, &alias).unwrap();
    let outcome = json(run(&["duplicates", path(root)]));
    assert_eq!(outcome["scan_complete"], true);
    assert!(outcome["errors"].as_array().unwrap().is_empty());
    let groups = outcome["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    let names = groups[0]["paths"].as_array().unwrap();
    assert_eq!(names.len(), 2);
    assert!(names.iter().any(|name| name.as_str() == second.to_str()));
    assert!(
        names
            .iter()
            .any(|name| name.as_str() == first.to_str() || name.as_str() == alias.to_str())
    );
    for name in [&first, &second, &alias] {
        assert_eq!(fs::metadata(name).unwrap().accessed().unwrap(), old);
    }
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
}

#[cfg(target_os = "linux")]
#[test]
fn cli_keeper_review_requires_selected_exact_live_bytes_from_candidate_group() {
    let area = tempfile::tempdir().unwrap();
    let root = area.path();
    let keep = "نسخه.tar.gz";
    let copy = "copy.tar.gz";
    let bytes = b"exact binary content \0\xff";
    fs::write(root.join(keep), bytes).unwrap();
    fs::write(root.join(copy), bytes).unwrap();

    let candidates = json(run(&["duplicates", path(root)]));
    let group = &candidates["groups"][0];
    assert_eq!(group["paths"].as_array().unwrap().len(), 2);
    let hash = group["hash"].as_str().unwrap();
    let command = [
        "duplicate-review",
        path(root),
        "--keeper",
        keep,
        "--hash",
        hash,
        copy,
    ];
    let verified = json(run(&command));
    assert_eq!(verified["state"], "review_only");
    assert_eq!(verified["keeper"], keep);
    assert_eq!(verified["byte_equal_to_keeper"][0], copy);
    assert_eq!(verified["candidate_group_hash"], hash);
    assert_eq!(verified["removal_authorized"], false);
    assert_eq!(fs::read(root.join(keep)).unwrap(), bytes);
    assert_eq!(fs::read(root.join(copy)).unwrap(), bytes);
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);

    let mut changed = bytes.to_vec();
    *changed.last_mut().unwrap() = 0;
    fs::write(root.join(copy), changed).unwrap();
    let failed = run(&command);
    assert!(!failed.status.success());
    assert!(failed.stdout.is_empty());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("different bytes"));
}

#[test]
fn cli_health_status_without_sharing_is_a_single_offline_record() {
    let area = tempfile::tempdir().unwrap();
    let runtime = area.path().join("not-created");
    let output = Command::new(env!("CARGO_BIN_EXE_pira"))
        .arg("health-status")
        .env("XDG_RUNTIME_DIR", &runtime)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout).lines().count(), 1);
    let output = json(output);
    assert_eq!(output["schema_version"], 1);
    assert_eq!(output["state"], "unavailable");
    assert!(output["temperature_celsius"].is_null());
    assert!(output["sampled_at_unix"].is_null());
    assert!(!runtime.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn cli_health_status_renders_the_shared_report_without_probing() {
    use std::{
        os::unix::fs::PermissionsExt,
        time::{SystemTime, UNIX_EPOCH},
    };

    let runtime = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let status = runtime.path().join("pira-health-v1");
    let session = status.join("report-test");
    for dir in [&status, &session] {
        fs::create_dir(dir).unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let file = session.join("status.json");
    let data = serde_json::json!({
        "sampled_at": SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs(),
        "temperature_celsius": 43,
        "condition": "warning",
    });
    fs::write(&file, data.to_string()).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    let neutral = json(
        Command::new(env!("CARGO_BIN_EXE_pira"))
            .arg("health-status")
            .env("XDG_RUNTIME_DIR", runtime.path())
            .output()
            .unwrap(),
    );
    assert_eq!(neutral["state"], "live");
    assert_eq!(neutral["temperature_celsius"], 43);
    assert_eq!(neutral["smart_condition"], "warning");
    assert_eq!(neutral["sampled_at_unix"], data["sampled_at"]);

    let output = Command::new(env!("CARGO_BIN_EXE_pira"))
        .args(["health-status", "--format", "waybar"])
        .env("XDG_RUNTIME_DIR", runtime.path())
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout).lines().count(), 1);
    let status = json(output);
    assert_eq!(status["text"], "43 °C");
    assert_eq!(status["class"], "warning");
    assert_eq!(fs::read_to_string(file).unwrap(), data.to_string());
}

#[test]
fn cli_copy_files_reviews_without_writing_and_rejects_stale_approval() {
    let area = tempfile::tempdir().unwrap();
    let root = area.path().canonicalize().unwrap();
    let first = root.join("گزارش.txt");
    let second = root.join("two.txt");
    let target = root.join("copy-to");
    fs::write(&first, b"original first").unwrap();
    fs::write(&second, b"second").unwrap();
    fs::create_dir(&target).unwrap();
    let args = ["copy-files", path(&target), path(&first), path(&second)];
    let review = json(run(&args));
    assert_eq!(review["files"].as_array().unwrap().len(), 2);
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    let token = review["approval"].as_str().unwrap();
    fs::write(&first, b"changed since the first review").unwrap();
    let apply = |token| run(&[args[0], args[1], args[2], args[3], "--approve", token]);
    assert!(!apply(token).status.success());
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    let updated = json(run(&args));
    let applied = json(apply(updated["approval"].as_str().unwrap()));
    assert_eq!(applied["files"][0]["status"], "copied");
    assert_eq!(applied["files"][1]["status"], "copied");
    assert_eq!(
        fs::read(target.join("گزارش.txt")).unwrap(),
        fs::read(&first).unwrap()
    );
    assert_eq!(fs::read(target.join("two.txt")).unwrap(), b"second");
    let again = apply(updated["approval"].as_str().unwrap());
    assert!(!again.status.success());
    assert!(again.stdout.is_empty());
    let current = json(run(&args));
    assert_eq!(current["files"][0]["destination_exists_at_review"], true);
    let collision = apply(current["approval"].as_str().unwrap());
    assert!(!collision.status.success());
    let collision: serde_json::Value = serde_json::from_slice(&collision.stdout).unwrap();
    assert_eq!(collision["files"][0]["status"], "destination_exists");
    assert_eq!(collision["files"][1]["status"], "destination_exists");
    assert_eq!(fs::read(&second).unwrap(), b"second");
}

#[test]
fn cli_reopens_transfer_plan_with_fresh_approval_and_no_overwrite() {
    use std::io::Write;
    use std::process::Stdio;
    fn reopen(data: &[u8], approval: Option<&str>) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pira"));
        cmd.arg("transfer-review");
        if let Some(token) = approval {
            cmd.args(["--approve", token]);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(data).unwrap();
        child.wait_with_output().unwrap()
    }

    let area = tempfile::tempdir().unwrap();
    let root = area.path().canonicalize().unwrap();
    let to = root.join("to");
    fs::create_dir(&to).unwrap();
    // APFS requires UTF-8 filenames. Keep the raw-byte disk fixture on Linux.
    #[cfg(target_os = "linux")]
    let name = {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(b"raw-\xff.txt".to_vec())
    };
    #[cfg(not(target_os = "linux"))]
    let name = std::ffi::OsString::from("گزارش.txt");
    let source = root.join(&name);
    let exported = Command::new(env!("CARGO_BIN_EXE_pira"))
        .arg("transfer-plan")
        .arg(&to)
        .arg(&source)
        .output()
        .unwrap();
    assert!(exported.status.success()); // Export is syntax-only; source does not exist yet.
    let data = exported.stdout;
    assert!(!reopen(&data, None).status.success());
    assert!(!reopen(b"not a plan", None).status.success());
    fs::write(&source, b"original").unwrap();
    let review = json(reopen(&data, None));
    assert_eq!(review["files"][0]["index"], 0);
    let stale = review["approval"].as_str().unwrap();
    assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
    fs::write(&source, b"edited after preview").unwrap();
    assert!(!reopen(&data, Some(stale)).status.success());
    assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
    let reviewed_again = json(reopen(&data, None));
    let fresh = reviewed_again["approval"].as_str().unwrap();
    assert_ne!(fresh, stale);
    assert_eq!(
        json(reopen(&data, Some(fresh)))["files"][0]["status"],
        "copied"
    );
    let occupied = reopen(&data, Some(fresh));
    assert!(!occupied.status.success());
    assert!(occupied.stdout.is_empty());
    let current = json(reopen(&data, None));
    let occupied = reopen(&data, current["approval"].as_str());
    assert!(!occupied.status.success());
    let occupied_report: serde_json::Value = serde_json::from_slice(&occupied.stdout).unwrap();
    assert_eq!(occupied_report["files"][0]["status"], "destination_exists");
    assert_eq!(fs::read(to.join(&name)).unwrap(), b"edited after preview");
    assert_eq!(fs::read(&source).unwrap(), b"edited after preview");
}

#[cfg(target_os = "linux")]
#[test]
fn cli_same_filesystem_move_requires_fresh_review_and_refuses_overwrite() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    // CLI deliberately refuses tmpfs; use the checkout filesystem for this fixture.
    let area = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let base = area.path().canonicalize().unwrap();
    let from = base.join("from");
    let to = base.join("to");
    for dir in [&from, &to] {
        fs::create_dir(dir).unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let source = from.join("گزارش.txt");
    let target = to.join("گزارش.txt");
    fs::write(&source, b"original").unwrap();
    let review = || json(run(&["move-file", path(&source), path(&to)]));
    let apply = |token| run(&["move-file", path(&source), path(&to), "--approve", token]);
    let link = from.join("linked.txt");
    std::os::unix::fs::symlink(&source, &link).unwrap();
    assert!(!run(&["move-file", path(&link), path(&to)]).status.success());
    assert!(!to.join("linked.txt").exists());
    let old = review();
    assert_eq!(old["state"], "review");
    let old_token = old["approval"].as_str().unwrap();
    assert_eq!(fs::read(&source).unwrap(), b"original");
    assert!(!target.exists());

    fs::write(&source, b"edited source").unwrap();
    assert!(!apply(old_token).status.success());
    assert!(!target.exists());
    let fresh = review();
    let token = fresh["approval"].as_str().unwrap();
    fs::write(&target, b"occupied").unwrap();
    assert!(!apply(token).status.success());
    assert_eq!(fs::read(&source).unwrap(), b"edited source");
    assert_eq!(fs::read(&target).unwrap(), b"occupied");

    fs::remove_file(&target).unwrap(); // Only the synthetic collision fixture.
    let original = fs::metadata(&source).unwrap();
    let result = json(apply(token));
    assert_eq!(result["state"], "renamed");
    assert_eq!(result["same_file_identity_confirmed"], true);
    assert!(!source.exists());
    let moved = fs::metadata(&target).unwrap();
    assert_eq!((original.dev(), original.ino()), (moved.dev(), moved.ino()));
    assert_eq!(fs::read(&target).unwrap(), b"edited source");
}

#[cfg(target_os = "linux")]
#[test]
fn cli_plain_move_refuses_recovery_endpoints() {
    use pira_core::transfer::MOVE_RECEIPT_DIR;
    use std::os::unix::fs::DirBuilderExt;

    let fixture = tempfile::Builder::new()
        .prefix("pira-move-journal-")
        .tempdir_in(std::env::current_dir().unwrap())
        .unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let ordinary = root.join("ordinary");
    let journal = root.join(MOVE_RECEIPT_DIR);
    let nested = journal.join("nested");
    fs::DirBuilder::new().mode(0o700).create(&ordinary).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&journal).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&nested).unwrap();
    let evidence = nested.join("receipt.json");
    let user_file = ordinary.join("user.txt");
    fs::write(&evidence, b"receipt evidence").unwrap();
    fs::write(&user_file, b"user payload").unwrap();

    let attempts = [
        (&evidence, &ordinary),
        (&user_file, &journal),
        (&user_file, &nested),
    ];
    for (source, destination) in attempts {
        let result = run(&["move-file", path(source), path(destination)]);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("private recovery directory"));
    }
    assert_eq!(fs::read(&evidence).unwrap(), b"receipt evidence");
    assert_eq!(fs::read(&user_file).unwrap(), b"user payload");
    assert_eq!(fs::read_dir(&ordinary).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&journal).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&nested).unwrap().count(), 1);
}

#[test]
fn cli_verify_files_reports_match_or_difference_without_writing() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let left = root.join("left");
    let right = root.join("right");
    fs::write(&left, b"abc").unwrap();
    fs::write(&right, b"abc").unwrap();
    let args = ["verify-files", path(&left), path(&right)];
    let good = json(run(&args));
    assert_eq!(
        good,
        serde_json::json!({"matches": true, "left_bytes": 3, "right_bytes": 3})
    );

    fs::write(&right, b"xyz").unwrap();
    let different = run(&args);
    assert_eq!(different.status.code(), Some(1));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&different.stdout).unwrap(),
        serde_json::json!({"matches": false, "left_bytes": 3, "right_bytes": 3})
    );
    assert_eq!(fs::read(&left).unwrap(), b"abc");
    assert_eq!(fs::read(&right).unwrap(), b"xyz");
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[cfg(target_os = "linux")]
#[test]
fn cli_recorded_move_requires_fresh_no_overwrite_undo() {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let fixture = tempfile::Builder::new()
        .prefix("pira-receipt-cli-fixture-")
        .tempdir_in(std::env::current_dir().unwrap())
        .unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let from = root.join("first");
    let to = root.join("second");
    for folder in [&from, &to] {
        fs::DirBuilder::new().mode(0o700).create(folder).unwrap();
    }
    let source = from.join("گزارش.txt");
    let target = to.join("گزارش.txt");
    fs::write(&source, b"one file to move and restore").unwrap();
    let stamp = fs::metadata(&source).unwrap();
    let show = || {
        json(run(&[
            "move-file",
            path(&source),
            path(&to),
            "--with-receipt",
        ]))
    };
    let review = show();
    let approval = review["approval"].as_str().unwrap();
    assert_eq!(review["state"], "review");
    assert_eq!(fs::read_dir(&from).unwrap().count(), 1);
    assert!(!target.exists());
    // A token for journal-backed moves is never valid for the plain command.
    assert!(
        !run(&["move-file", path(&source), path(&to), "--approve", approval])
            .status
            .success()
    );
    let moved = json(run(&[
        "move-file",
        path(&source),
        path(&to),
        "--with-receipt",
        "--approve",
        approval,
    ]));
    assert_eq!(moved["state"], "moved");
    let id = moved["receipt"].as_str().unwrap();
    let args = ["move-receipt", path(&from), path(&to), id];
    let inspect = || json(run(&args));
    assert!(!source.exists());
    assert_eq!(fs::metadata(&target).unwrap().ino(), stamp.ino());
    assert_eq!(inspect()["state"], "moved");
    let seen = inspect();
    let undo = seen["undo_approval"].as_str().unwrap();
    let journal = from.join(pira_core::transfer::MOVE_RECEIPT_DIR);
    assert_eq!(fs::read_dir(&journal).unwrap().count(), 2);
    let unrelated = root.join("unrelated");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&unrelated)
        .unwrap();
    assert!(
        !run(&["move-receipt", path(&from), path(&unrelated), id])
            .status
            .success()
    );
    assert_eq!(fs::read_dir(&journal).unwrap().count(), 2);
    assert!(
        !run(&["move-receipt", path(&to), path(&from), id])
            .status
            .success()
    );
    fs::write(&source, b"occupied original").unwrap();
    assert_eq!(inspect()["state"], "undo_blocked_original_occupied");
    let applied = |token| run(&[args[0], args[1], args[2], args[3], "--undo", token]);
    assert!(!applied(undo).status.success());
    assert_eq!(fs::read(&source).unwrap(), b"occupied original");
    assert_eq!(fs::read(&target).unwrap(), b"one file to move and restore");

    // Move only the disposable collision fixture aside; original name is now free.
    fs::rename(&source, from.join("occupant.txt")).unwrap();
    let seen = inspect();
    let fresh = seen["undo_approval"].as_str().unwrap();
    assert_eq!(json(applied(fresh))["state"], "restored");
    assert_eq!(fs::metadata(&source).unwrap().ino(), stamp.ino());
    assert_eq!(fs::read(&source).unwrap(), b"one file to move and restore");
    assert_eq!(
        fs::read(from.join("occupant.txt")).unwrap(),
        b"occupied original"
    );
    assert!(!target.exists());
    assert!(inspect()["undo_approval"].is_null());
}

#[cfg(unix)]
#[test]
fn cli_sftp_file_inspection_is_offline_until_exact_review_and_lists_only_parent() {
    use std::os::unix::fs::PermissionsExt;
    let area = tempfile::tempdir().unwrap();
    let config = area.path().join("rclone.conf");
    let pins = area.path().join("known_hosts");
    let provider = area.path().join("rclone");
    let marker = area.path().join("provider-ran");
    fs::write(
        &config,
        "[host]\ntype = sftp\nhost = example.test\nuser = demo\npass = fake_fixture\n",
    )
    .unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&pins, "fixture only: no real credentials or host keys\n").unwrap();
    fs::set_permissions(&pins, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&provider, r#"#!/bin/sh
set -eu
seen_lsjson=no
seen_notype=no
seen_skip=no
seen_pins=no
seen_depth=no
last=
previous=
for arg do
    case "$arg" in
      lsjson) seen_lsjson=yes ;;
      --no-mimetype) seen_notype=yes ;;
      --sftp-skip-links) seen_skip=yes ;;
    esac
    if test "$previous" = '--sftp-known-hosts-file'; then test -f "$arg"; seen_pins=yes; fi
    if test "$previous" = '--max-depth'; then test "$arg" = '1'; seen_depth=yes; fi
    previous="$arg"
    last="$arg"
done
test "$seen_lsjson:$seen_notype:$seen_skip:$seen_pins:$seen_depth:$last" = 'yes:yes:yes:yes:yes:host:/examples/'
printf done >"$PIRA_TEST_PROVIDER_MARKER"
printf '%s\n' '[{"Path":"sample.bin","Name":"sample.bin","IsDir":false,"Size":37,"ModTime":"2026-01-02T03:04:05Z"},{"Path":"neighbor.bin","Name":"neighbor.bin","IsDir":false,"Size":42}]'
"#).unwrap();
    fs::set_permissions(&provider, fs::Permissions::from_mode(0o700)).unwrap();
    let invoke = |path: &str, approve: Option<&str>, destination: Option<&str>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pira"));
        command
            .args(["remote", "--config"])
            .arg(&config)
            .args(["inspect-file", "host", path, "--known-hosts"])
            .arg(&pins)
            .env("PATH", area.path())
            .env("PIRA_TEST_PROVIDER_MARKER", &marker);
        if let Some(approval) = approve {
            command.args(["--approve", approval]);
        }
        if let Some(destination) = destination {
            command.args(["--destination", destination]);
        }
        command.output().unwrap()
    };
    let review = json(invoke("/examples/sample.bin", None, None));
    assert_eq!(review["list_parent"], "/examples/");
    assert!(!marker.exists());
    let approval = review["approval"].as_str().unwrap();
    assert!(
        !invoke("/examples/neighbor.bin", Some(approval), None)
            .status
            .success()
    );
    assert!(!marker.exists());
    let result = json(invoke("/examples/sample.bin", Some(approval), None));
    assert_eq!(fs::read(&marker).unwrap(), b"done");
    assert_eq!(result["logical_bytes"], 37);
    assert_eq!(result["server_modified"], "2026-01-02T03:04:05Z");
    assert_eq!(result["content_read"], false);
    assert_eq!(result["identity_verified"], false);
    fs::remove_file(&marker).unwrap();
    assert!(review.get("local_destination").is_none());
    assert!(result.get("local_destination").is_none());

    let root = area.path().canonicalize().unwrap();
    let target = root.join("new download.bin");
    let changed = root.join("changed download.bin");
    let target_str = path(&target);
    let preflight = json(invoke("/examples/sample.bin", None, Some(target_str)));
    assert_eq!(preflight["local_destination"]["path"], target_str);
    assert_eq!(
        preflight["local_destination"]["status"],
        "absent_when_checked"
    );
    assert_eq!(
        preflight["local_destination"]["write_access_checked"],
        false
    );
    assert_eq!(preflight["transfer_authorized"], false);
    assert!(!marker.exists());
    assert!(!target.exists());

    let token = preflight["approval"].as_str().unwrap();
    assert_ne!(token, approval);
    assert!(
        !invoke("/examples/sample.bin", Some(token), Some(path(&changed)))
            .status
            .success()
    );
    assert!(
        !invoke("/examples/sample.bin", Some(token), None)
            .status
            .success()
    );
    assert!(
        !invoke("/examples/sample.bin", Some(approval), Some(target_str))
            .status
            .success()
    );
    let occupied = b"must stay unchanged";
    fs::write(&target, occupied).unwrap();
    assert!(
        !invoke("/examples/sample.bin", Some(token), Some(target_str))
            .status
            .success()
    );
    assert_eq!(fs::read(&target).unwrap(), occupied);
    assert!(!marker.exists());
    fs::remove_file(&target).unwrap();

    let inspected = json(invoke(
        "/examples/sample.bin",
        Some(token),
        Some(target_str),
    ));
    assert_eq!(inspected["logical_bytes"], 37);
    assert_eq!(
        inspected["local_destination"],
        preflight["local_destination"]
    );
    assert_eq!(inspected["content_read"], false);
    assert_eq!(inspected["transfer_authorized"], false);
    assert!(marker.exists());
    assert!(!target.exists());
    assert!(!changed.exists());
    fs::remove_file(&marker).unwrap();
    fs::write(&pins, "altered fixture pins").unwrap();
    assert!(
        !invoke("/examples/sample.bin", Some(approval), None)
            .status
            .success()
    );
    assert!(!marker.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn cli_inspects_a_staged_permanent_delete_without_changing_payload_or_journal() {
    use pira_core::permanent_delete as erase;
    use serde_json::Value;
    let fixture = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let original = fixture.path().join("reviewed.txt");
    fs::write(&original, b"fixture only").unwrap();
    let review = erase::review(&original).unwrap();
    let erase::StageOutcome::Staged(staged) = erase::stage(
        &review,
        review.typed_filename(),
        review.confirmation_token(),
    )
    .unwrap() else {
        panic!("expected verified stage")
    };
    let journal = staged.journal();
    let current_journal = fs::read(journal).unwrap();
    let inspect = || json(run(&["inspect-permanent-delete", path(journal)]));
    let report = inspect();
    assert_eq!(report["original_path"], path(&original));
    assert_eq!(report["payload_state"], "recorded_metadata_matches");
    assert_eq!(report["logical_bytes"], 12);
    assert_eq!(report["original_name_occupied"], false);
    assert_eq!(report["can_resume_erasure"], false);
    assert_eq!(report["erase_request_present"], false);
    let payload = Path::new(report["payload_path"].as_str().unwrap());
    assert_eq!(fs::read(payload).unwrap(), b"fixture only");
    assert_eq!(fs::read(journal).unwrap(), current_journal);

    let parked = payload.with_file_name("preserved-fixture-payload");
    fs::rename(payload, &parked).unwrap();
    assert_eq!(inspect()["payload_state"], "missing");
    assert_eq!(fs::read(&parked).unwrap(), b"fixture only");
    std::os::unix::fs::symlink(&parked, payload).unwrap();
    assert_eq!(inspect()["payload_state"], "unverified");
    fs::remove_file(payload).unwrap();
    fs::rename(parked, payload).unwrap();
    fs::write(&original, b"new occupant").unwrap();
    assert_eq!(inspect()["original_name_occupied"], true);
    assert_eq!(fs::read(&original).unwrap(), b"new occupant");

    let mut invalid: Value = serde_json::from_slice(&current_journal).unwrap();
    invalid["original_path"] = "/outside/a-file.json".into();
    fs::write(journal, serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert!(
        !run(&["inspect-permanent-delete", path(journal)])
            .status
            .success()
    );
    fs::write(journal, vec![b' '; 8193]).unwrap();
    assert!(
        !run(&["inspect-permanent-delete", path(journal)])
            .status
            .success()
    );
    assert_eq!(fs::read(payload).unwrap(), b"fixture only");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a trusted installed restic"]
fn cli_pinned_backup_refuses_repository_replaced_at_same_path() {
    use std::os::unix::fs::PermissionsExt;

    let area = tempfile::tempdir().unwrap();
    let source = area.path().join("source");
    let repo = area.path().join("repo");
    let displaced = area.path().join("displaced");
    let password = area.path().join("password");
    let restored = area.path().join("restored");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&repo).unwrap();
    fs::write(source.join("payload"), b"synthetic pinned backup").unwrap();
    fs::write(&password, b"fixture-only passphrase").unwrap();
    fs::set_permissions(&password, fs::Permissions::from_mode(0o600)).unwrap();
    let backup = |repository: &std::path::Path, action: &[&str]| {
        let mut args = vec![
            "backup",
            "--repository",
            path(repository),
            "--password-file",
            path(&password),
        ];
        args.extend_from_slice(action);
        run(&args)
    };

    json(backup(&repo, &["init"]));
    let pin = json(run(&["backup-fingerprint", "--repository", path(&repo)]));
    assert_eq!(pin["snapshot_written"], false);
    let pin = pin["fingerprint"].as_str().unwrap();
    let create = [
        "create",
        path(&source),
        "--expect-repository-fingerprint",
        pin,
    ];
    let result = json(backup(&repo, &create));
    assert_eq!(result["repository_fingerprint_matched"], true);
    let list = json(backup(&repo, &["list"]));
    assert_eq!(list.as_array().unwrap().len(), 1);
    let snapshot = list[0]["id"].as_str().unwrap();
    json(backup(&repo, &["restore", snapshot, path(&restored)]));
    let payload = find_fixture(&restored, "payload").unwrap();
    assert_eq!(fs::read(payload).unwrap(), b"synthetic pinned backup");

    fs::rename(&repo, &displaced).unwrap();
    fs::create_dir(&repo).unwrap();
    json(backup(&repo, &["init"]));
    let rejected = backup(&repo, &create);
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("no backup started"));
    assert!(
        fs::read_dir(repo.join("snapshots"))
            .unwrap()
            .next()
            .is_none()
    );
    assert!(fs::read_dir(repo.join("locks")).unwrap().next().is_none());
    assert_eq!(json(backup(&displaced, &["list"])), list);
}

#[test]
fn cli_checksum_hashes_explicit_file_and_reports_mismatch_without_writes() {
    let area = tempfile::tempdir().unwrap();
    let root = area.path().canonicalize().unwrap();
    let file = root.join("نمونه.bin");
    fs::write(&file, b"abc").unwrap();
    let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let blake = "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85";
    let report = json(run(&["checksum", path(&file)]));
    assert_eq!(report["algorithm"], "sha256");
    assert_eq!(report["digest"], sha);
    assert_eq!(report["bytes"], 3);
    assert!(report["matches"].is_null());
    let report = json(run(&[
        "checksum",
        path(&file),
        "--algorithm",
        "blake3",
        "--expect",
        &blake.to_ascii_uppercase(),
    ]));
    assert_eq!(report["algorithm"], "blake3");
    assert_eq!(report["digest"], blake);
    assert_eq!(report["matches"], true);
    let mismatch = run(&["checksum", path(&file), "--expect", &"0".repeat(64)]);
    assert!(!mismatch.status.success());
    let report: serde_json::Value = serde_json::from_slice(&mismatch.stdout).unwrap();
    assert_eq!(report["matches"], false);
    assert_eq!(report["digest"], sha);
    assert!(
        !run(&["checksum", path(&file), "--expect", "nope"])
            .status
            .success()
    );
    assert!(!run(&["checksum", path(&root)]).status.success());
    assert_eq!(fs::read(&file).unwrap(), b"abc");
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn cli_checksum_refuses_symlink_inputs() {
    let area = tempfile::tempdir().unwrap();
    let root = area.path().canonicalize().unwrap();
    let real = root.join("real");
    let link = root.join("link");
    fs::write(&real, b"original").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let result = run(&["checksum", path(&link)]);
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert_eq!(fs::read(real).unwrap(), b"original");
}

#[cfg(target_os = "linux")]
#[test]
fn cli_transfer_report_inspects_and_rechecks_only_an_explicit_destination() {
    use pira_core::transfer::{CopyJob, TransferReport, write_transfer_report};
    use std::sync::atomic::AtomicBool;

    let area = tempfile::tempdir().unwrap();
    let root = area.path().canonicalize().unwrap();
    let source = root.join("source");
    let directory = root.join("out");
    fs::create_dir(&directory).unwrap();
    fs::write(&source, b"known bytes").unwrap();
    let job = CopyJob::review_native(std::slice::from_ref(&source), &directory).unwrap();
    let attempt = job.execute(&AtomicBool::new(false), |_| {});
    assert!(attempt.is_complete());
    let report_path = root.join("report.json");
    write_transfer_report(
        &report_path,
        &TransferReport::from_attempt(&attempt).unwrap(),
    )
    .unwrap();
    fs::remove_file(&source).unwrap();
    let historical = json(run(&["transfer-report", path(&report_path)]));
    assert_eq!(historical["historical_only"], true);
    assert_eq!(historical["paths_opened"], false);
    assert_eq!(historical["files"][0]["status"], "copied");
    assert!(
        !run(&["transfer-report", path(&report_path), "--verify-index", "0"])
            .status
            .success()
    );
    let output = directory.join("source");
    let check = || {
        run(&[
            "transfer-report",
            path(&report_path),
            "--verify-index",
            "0",
            "--destination",
            path(&output),
        ])
    };
    assert_eq!(json(check())["matches"], true);
    fs::write(&output, b"not original").unwrap();
    let mismatch = check();
    assert!(!mismatch.status.success());
    let body: serde_json::Value = serde_json::from_slice(&mismatch.stdout).unwrap();
    assert_eq!(body["matches"], false);
}

#[test]
fn cli_backup_creation_preview_checks_paths_without_running_restic() {
    let area = tempfile::tempdir().unwrap();
    let source = area.path().join("source folder");
    let repo = area.path().join("repository folder");
    let pass = area.path().join("private password file");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&repo).unwrap();
    fs::write(source.join("file.txt"), b"source fixture").unwrap();
    fs::write(&pass, b"password fixture").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&pass, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let preview = |source: &Path| {
        Command::new(env!("CARGO_BIN_EXE_pira"))
            .args([
                "backup",
                "--repository",
                path(&repo),
                "--password-file",
                path(&pass),
                "preview-create",
                path(source),
            ])
            .env("PATH", "")
            .output()
            .unwrap()
    };
    assert!(
        !preview(&source).status.success(),
        "missing config must fail"
    );
    // A deliberately invalid config proves no format check or provider open.
    fs::write(repo.join("config"), b"not a restic repository").unwrap();
    let report = json(preview(&source));
    assert_eq!(report["mode"], "backup-create-preview");
    assert!(Path::new(report["source"].as_str().unwrap()).eq(&source.canonicalize().unwrap()));
    assert!(Path::new(report["repository"].as_str().unwrap()).eq(&repo.canonicalize().unwrap()));
    for flag in [
        "provider_started",
        "repository_verified",
        "execution_authorized",
    ] {
        assert_eq!(report[flag], false);
    }
    assert_eq!(report["metadata_only"], true);
    assert_eq!(report["one_file_system"], true);
    assert!(!report.to_string().contains("private password file"));
    assert!(
        !preview(area.path()).status.success(),
        "source overlaps repository"
    );
    assert!(!preview(&repo).status.success(), "source is repository");
    assert_eq!(
        fs::read(source.join("file.txt")).unwrap(),
        b"source fixture"
    );
    assert_eq!(
        fs::read(repo.join("config")).unwrap(),
        b"not a restic repository"
    );
    assert_eq!(fs::read(&pass).unwrap(), b"password fixture");
    assert_eq!(fs::read_dir(&repo).unwrap().count(), 1);
    #[cfg(unix)]
    {
        fs::remove_file(repo.join("config")).unwrap();
        std::os::unix::fs::symlink(&pass, repo.join("config")).unwrap();
        assert!(
            !preview(&source).status.success(),
            "linked config must fail"
        );
    }
}

#[test]
fn cli_backup_restore_preview_refuses_occupied_targets_without_starting_restic() {
    let area = tempfile::tempdir().unwrap();
    let root = area.path().canonicalize().unwrap();
    let repo = root.join("repository");
    let pass = root.join("private password file");
    let target = root.join("بازیابی");
    let occupied = root.join("occupied");
    let existing_dir = root.join("existing dir");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&existing_dir).unwrap();
    fs::write(&pass, b"password fixture").unwrap();
    fs::write(&occupied, b"keep me").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&pass, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let run_restore = |action: &str, id: &str, target: &Path| {
        Command::new(env!("CARGO_BIN_EXE_pira"))
            .args([
                "backup",
                "--repository",
                path(&repo),
                "--password-file",
                path(&pass),
                action,
                id,
            ])
            .arg(target)
            .env("PATH", "")
            .output()
            .unwrap()
    };
    let preview = |id: &str, target: &Path| run_restore("preview-restore", id, target);
    let id = "b".repeat(64);
    assert!(!preview(&id, &target).status.success(), "missing config");
    assert!(!run_restore("restore", &id, &target).status.success());
    assert!(!target.exists(), "missing config must not create a folder");
    let invalid_config = b"intentionally not a repository";
    fs::write(repo.join("config"), invalid_config).unwrap();
    let report = json(preview(&id, &target));
    assert_eq!(report["mode"], "backup-restore-preview");
    assert_eq!(report["snapshot"], id);
    assert_eq!(report["destination"], path(&target));
    assert_eq!(report["repository"], path(&repo));
    assert_eq!(report["metadata_only"], true);
    for flag in [
        "destination_created",
        "provider_started",
        "snapshot_verified",
        "execution_authorized",
    ] {
        assert_eq!(report[flag], false);
    }
    assert_eq!(
        report["pinned_restore_supported"],
        cfg!(target_os = "linux")
    );
    #[cfg(not(target_os = "linux"))]
    {
        let result = run_restore("restore", &id, &target);
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&result.stderr)
                .contains("Safe pinned restore currently requires Linux")
        );
        assert!(!target.exists());
    }
    assert!(!report.to_string().contains("private password file"));
    for (id, target) in [
        ("latest", &target),
        (&id, &occupied),
        (&id, &existing_dir),
        (&id, &repo.join("nested")),
        (&id, &root.join("missing").join("child")),
    ] {
        let result = preview(id, target);
        assert!(!result.status.success(), "{target:?}");
        assert!(result.stdout.is_empty());
    }
    #[cfg(unix)]
    {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt, os::unix::fs::symlink};
        let dangling = root.join("dangling");
        let nonexistent = root.join("link target");
        symlink(&nonexistent, &dangling).unwrap();
        assert!(dangling.is_symlink());
        assert!(!preview(&id, &dangling).status.success());
        assert!(!nonexistent.exists());

        let raw_name = root.join(OsStr::from_bytes(b"restore-\xff"));
        assert!(!preview(&id, &raw_name).status.success());
        let result = run_restore("restore", &id, &raw_name);
        assert!(!result.status.success());
        assert!(
            !raw_name.exists(),
            "an undisplayable target must stay absent"
        );
    }
    assert!(!target.exists());
    assert_eq!(fs::read(&occupied).unwrap(), b"keep me");
    assert_eq!(fs::read(&pass).unwrap(), b"password fixture");
    assert_eq!(fs::read(repo.join("config")).unwrap(), invalid_config);
    assert_eq!(fs::read_dir(&repo).unwrap().count(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn checksum_manifest_cli_reviews_exact_stdin_and_never_writes_members() {
    use std::{io::Write, process::Stdio};
    let area = tempfile::tempdir().unwrap();
    let root = area.path();
    fs::write(root.join("گزارش.txt"), b"abc").unwrap();
    fs::write(root.join("empty.txt"), b"").unwrap();
    let created = run(&[
        "checksum-manifest",
        "create",
        path(root),
        "گزارش.txt",
        "empty.txt",
    ]);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let data = created.stdout;
    let invoke = |args: &[&str], input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_pira"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    };
    let review = json(invoke(&["checksum-manifest", "review", path(root)], &data));
    assert_eq!(review["member_content_read"], false);
    assert_eq!(review["maximum_read_bytes"], 3);
    let token = review["approval"].as_str().unwrap();
    let args = [
        "checksum-manifest",
        "verify",
        path(root),
        "--approve",
        token,
    ];
    assert_eq!(json(invoke(&args, &data))["matches"], true);
    fs::write(root.join("گزارش.txt"), b"xyz").unwrap(); // same file, same size, changed contents
    let failed = invoke(&args, &data);
    assert!(!failed.status.success());
    let report: serde_json::Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(report["matches"], false);
    assert_eq!(report["files"][0]["status"], "digest_mismatch");
    assert_eq!(report["files"][1]["status"], "match");
    assert_eq!(fs::read(root.join("گزارش.txt")).unwrap(), b"xyz");
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[cfg(target_os = "linux")]
#[test]
fn cli_archive_inspect_is_metadata_only_and_refuses_unsupported_archives() {
    // Real ZIP32 stored abc with exact CRC; no archive comment, 1 member.
    let mut bytes = vec![];
    let name = b"abc.txt";
    let put16 = |out: &mut Vec<u8>, value: u16| out.extend(value.to_le_bytes());
    let put32 = |out: &mut Vec<u8>, value: u32| out.extend(value.to_le_bytes());
    bytes.extend(b"PK\x03\x04");
    for value in [20, 0, 0, 0, 0] {
        put16(&mut bytes, value);
    }
    for value in [0x352441c2, 3, 3] {
        put32(&mut bytes, value);
    }
    put16(&mut bytes, name.len() as u16);
    put16(&mut bytes, 0);
    bytes.extend(name);
    bytes.extend(b"abc");
    let start = bytes.len() as u32;
    bytes.extend(b"PK\x01\x02");
    for value in [0x0314, 20, 0, 0, 0, 0] {
        put16(&mut bytes, value);
    }
    for value in [0x352441c2, 3, 3] {
        put32(&mut bytes, value);
    }
    for value in [name.len() as u16, 0, 0, 0, 0] {
        put16(&mut bytes, value);
    }
    put32(&mut bytes, 0o100644 << 16);
    put32(&mut bytes, 0);
    bytes.extend(name);
    let size = bytes.len() as u32 - start;
    bytes.extend(b"PK\x05\x06");
    for value in [0, 0, 1, 1] {
        put16(&mut bytes, value);
    }
    put32(&mut bytes, size);
    put32(&mut bytes, start);
    put16(&mut bytes, 0);
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("sample.zip");
    fs::write(&archive, &bytes).unwrap();
    let result = json(run(&["archive-inspect", path(&archive)]));
    assert_eq!(result["mode"], "zip32_central_directory_only");
    assert_eq!(result["members"][0]["name"], "abc.txt");
    assert_eq!(result["declared_uncompressed_bytes"], 3);
    assert_eq!(result["extraction_authorized"], false);
    assert_eq!(result["integrity_verified"], false);
    assert_eq!(fs::read(&archive).unwrap(), bytes);
    let review = json(run(&["archive-verify", path(&archive), "--member", "0"]));
    assert_eq!(review["mode"], "zip32_single_member_review");
    assert_eq!(review["payload_read"], false);
    assert_eq!(review["member_verified"], serde_json::Value::Null);
    assert_eq!(review["declared_crc32"], "352441c2");
    let approval = review["approval"].as_str().unwrap();
    let verified = json(run(&[
        "archive-verify",
        path(&archive),
        "--member",
        "0",
        "--approve",
        approval,
    ]));
    assert_eq!(verified["member_verified"], true);
    assert_eq!(verified["actual_uncompressed_bytes"], 3);
    assert_eq!(verified["actual_crc32"], "352441c2");
    assert_eq!(verified["archive_integrity_verified"], false);
    assert_eq!(verified["extraction_authorized"], false);
    let bad = run(&[
        "archive-verify",
        path(&archive),
        "--member",
        "0",
        "--approve",
        "wrong",
    ]);
    assert!(!bad.status.success() && bad.stdout.is_empty());
    let corrupt = dir.path().join("corrupt.zip");
    let mut corrupted = bytes.clone();
    corrupted[30 + name.len()] ^= 1;
    fs::write(&corrupt, &corrupted).unwrap();
    let stale = run(&[
        "archive-verify",
        path(&corrupt),
        "--member",
        "0",
        "--approve",
        approval,
    ]);
    assert!(!stale.status.success() && stale.stdout.is_empty());
    let review = json(run(&["archive-verify", path(&corrupt), "--member", "0"]));
    let mismatch = run(&[
        "archive-verify",
        path(&corrupt),
        "--member",
        "0",
        "--approve",
        review["approval"].as_str().unwrap(),
    ]);
    assert!(!mismatch.status.success());
    let report: serde_json::Value = serde_json::from_slice(&mismatch.stdout).unwrap();
    assert_eq!(report["member_verified"], false);
    assert_eq!(report["payload_read"], true);
    assert_eq!(fs::read(&corrupt).unwrap(), corrupted);
    let unsupported = dir.path().join("unsupported.zip");
    let mut malformed = bytes;
    malformed.push(1);
    fs::write(&unsupported, malformed).unwrap();
    let result = run(&["archive-inspect", path(&unsupported)]);
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
}

#[test]
fn catalog_rule_stdin_is_explicit_and_provenance_survives_reload() {
    use std::{io::Write, process::Stdio};
    let area = tempfile::tempdir().unwrap();
    let root = area.path().join("files");
    let store = area.path().join("private");
    fs::create_dir(&root).unwrap();
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder.create(&store).unwrap();
    fs::write(root.join("گزارش.csv"), b"abc").unwrap();
    let base = ["catalog", "--store", path(&store), "refresh", path(&root)];
    assert!(json(run(&base)).get("category_rules").is_none());
    let invoke = |input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_pira"))
            .args(base)
            .arg("--category-rules-stdin")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    };
    assert!(!invoke(b"{}").status.success());
    let doc = br#"{"version":1,"rules":[{"suffix":"csv","category":"source"}]}"#;
    let refreshed = json(invoke(doc));
    assert_eq!(
        refreshed["category_rules"]["rules"][0]["category"],
        "source"
    );
    let query = [
        "catalog",
        "--store",
        path(&store),
        "search",
        path(&root),
        "",
        "--category",
        "source",
    ];
    let found = json(run(&query));
    assert_eq!(found["matches"][0]["relative_path"], "گزارش.csv");
    assert_eq!(
        found["summary"]["category_rules"]["fingerprint"],
        refreshed["category_rules"]["fingerprint"]
    );
    assert_eq!(fs::read(root.join("گزارش.csv")).unwrap(), b"abc");
    assert!(json(run(&base)).get("category_rules").is_none());
    assert_eq!(json(run(&query))["matches"].as_array().unwrap().len(), 0);
}
