//! Capability discovery only. Never installs or runs a manager automatically.
use serde::Serialize;
use std::{
    collections::HashSet,
    ffi::OsStr,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
#[derive(Debug, Serialize)]
pub struct Provider {
    pub name: &'static str,
    pub executable: PathBuf,
}
const MAX_PATH_DIRECTORIES: usize = 128;

#[derive(Debug, Serialize)]
pub struct Review {
    pub candidates: Vec<Provider>,
    pub directories: usize,
    pub limited: bool,
    pub cancelled: bool,
}

pub fn discover() -> Vec<Provider> {
    review(&AtomicBool::new(false)).candidates
}

pub fn review(cancel: &AtomicBool) -> Review {
    review_path(std::env::var_os("PATH").as_deref(), cancel)
}

fn review_path(path: Option<&OsStr>, cancel: &AtomicBool) -> Review {
    let mut result = Review {
        candidates: Vec::new(),
        directories: 0,
        limited: false,
        cancelled: false,
    };
    let Some(path) = path else {
        return result;
    };
    let names = [
        "pacman", "apt-get", "dnf", "zypper", "brew", "flatpak", "snap", "nix", "winget", "scoop",
        "choco", "cargo", "npm", "pnpm", "uv", "docker", "podman", "restic", "kopia", "rclone",
        "ssh", "sftp", "smartctl",
    ];
    let mut seen = HashSet::new();
    let dirs: Vec<_> = std::env::split_paths(path)
        .filter(|p| p.is_absolute() && seen.insert(p.clone()))
        .take(MAX_PATH_DIRECTORIES + 1)
        .collect();
    result.limited = dirs.len() > MAX_PATH_DIRECTORIES;
    result.directories = dirs.len().min(MAX_PATH_DIRECTORIES);
    let dirs = &dirs[..result.directories];
    for name in names {
        for dir in dirs {
            let p = dir.join(name);
            let paths = if cfg!(windows) {
                vec![
                    p.with_extension("exe"),
                    p.with_extension("cmd"),
                    p.with_extension("bat"),
                ]
            } else {
                vec![p]
            };
            let mut found = false;
            for executable in paths {
                if cancel.load(Ordering::Relaxed) {
                    result.cancelled = true;
                    return result;
                }
                if executable.is_file() {
                    result.candidates.push(Provider { name, executable });
                    found = true;
                    break;
                }
            }
            if found {
                break;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_bounded_review_does_not_execute_candidates() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let candidate = bin.join(if cfg!(windows) {
            "restic.exe"
        } else {
            "restic"
        });
        let sentinel = root.path().join("must-not-exist");
        let fixture = format!("#!/bin/sh\ntouch '{}'", sentinel.display());
        std::fs::write(&candidate, fixture.as_bytes()).unwrap();
        let path =
            std::env::join_paths([PathBuf::from("relative"), bin.clone(), bin.clone()]).unwrap();
        let review = review_path(Some(&path), &AtomicBool::new(false));
        assert_eq!(review.directories, 1);
        assert_eq!(review.candidates.len(), 1);
        assert_eq!(review.candidates[0].name, "restic");
        assert_eq!(review.candidates[0].executable, candidate);
        assert!(!sentinel.exists());
        assert_eq!(std::fs::read(candidate).unwrap(), fixture.as_bytes());
        let cancelled = review_path(Some(&path), &AtomicBool::new(true));
        assert!(cancelled.cancelled && cancelled.candidates.is_empty());
        let path = std::env::join_paths(
            (0..=MAX_PATH_DIRECTORIES).map(|n| root.path().join(n.to_string())),
        )
        .unwrap();
        let limited = review_path(Some(&path), &AtomicBool::new(false));
        assert!(limited.limited && limited.directories == MAX_PATH_DIRECTORIES);
    }
}
