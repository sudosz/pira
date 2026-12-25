//! Explicit one-copy Home Trash review; no group-wide automatic removal.
use crate::home_trash::{self, Outcome};
use std::sync::atomic::AtomicBool;
#[cfg(target_os = "linux")]
use std::sync::atomic::Ordering;
use std::{
    io,
    path::{Component, Path, PathBuf},
};

/// Known recovery, backup, snapshot and reference names are conservatively
/// excluded. Unknown paths are not proof that the copy is redundant.
pub fn protected_trash_candidate(path: &Path) -> bool {
    crate::plan::is_protected_cleanup_path(path, false)
        || path.components().any(|component| match component {
            Component::Normal(name) => name.to_str().is_none_or(|name| {
                name.split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|part| {
                        [
                            "backup",
                            "backups",
                            "snapshot",
                            "snapshots",
                            "reference",
                            "references",
                            "restic",
                            "borg",
                            "bak",
                        ]
                        .iter()
                        .any(|known| part.eq_ignore_ascii_case(known))
                    })
            }),
            _ => false,
        })
}

#[derive(Debug)]
pub struct DuplicateTrashReview {
    root: PathBuf,
    keeper: PathBuf,
    #[cfg(target_os = "linux")]
    candidate: PathBuf,
    #[cfg(target_os = "linux")]
    expected_hash: String,
    #[cfg(target_os = "linux")]
    identity: String,
    trash_review: home_trash::Review,
}

impl DuplicateTrashReview {
    pub fn path(&self) -> &Path {
        self.trash_review.path()
    }
    pub fn keeper_path(&self) -> PathBuf {
        self.root.join(&self.keeper)
    }
    pub fn logical_bytes(&self) -> u64 {
        self.trash_review.logical_bytes()
    }
    pub fn confirmation_token(&self) -> &str {
        self.trash_review.confirmation_token()
    }
}

pub fn review_trash(
    root: &Path,
    keeper: &Path,
    candidate: &Path,
    expected_hash: &str,
    cancel: &AtomicBool,
) -> io::Result<DuplicateTrashReview> {
    #[cfg(target_os = "linux")]
    return review_in(
        root,
        keeper,
        candidate,
        expected_hash,
        &home_trash::linux::home_trash()?,
        cancel,
    );
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (root, keeper, candidate, expected_hash, cancel);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Duplicate Trash requires Linux",
        ))
    }
}

pub fn apply_trash(review: &DuplicateTrashReview, confirmation: &str) -> io::Result<Outcome> {
    #[cfg(target_os = "linux")]
    return apply_in(review, confirmation, &home_trash::linux::home_trash()?);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (review, confirmation);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Duplicate Trash requires Linux",
        ))
    }
}

#[cfg(target_os = "linux")]
fn changed(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(target_os = "linux")]
fn pair(
    root: &Path,
    keeper: &Path,
    candidate: &Path,
    hash: &str,
    cancel: &AtomicBool,
) -> io::Result<(super::KeeperReview, String)> {
    super::keeper_linux::review_with_identity(
        root,
        keeper,
        &[candidate.to_owned()],
        hash,
        cancel,
        || {},
    )
}

#[cfg(target_os = "linux")]
fn review_in(
    root: &Path,
    keeper: &Path,
    candidate: &Path,
    expected_hash: &str,
    trash: &Path,
    cancel: &AtomicBool,
) -> io::Result<DuplicateTrashReview> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "duplicate Trash review cancelled",
        ));
    }
    let root = std::path::absolute(root)?;
    // Do not even open an out-of-scope or protected candidate for Trash.
    if candidate.as_os_str().is_empty()
        || !candidate
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        || protected_trash_candidate(&root.join(candidate))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Known backup, reference or protected paths cannot be moved from Duplicates",
        ));
    }
    let path = root.join(candidate);
    let before = home_trash::linux::review_in(&path, trash)?;
    let (report, identity) = pair(&root, keeper, candidate, expected_hash, cancel)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "duplicate Trash review cancelled",
        ));
    }
    let after = home_trash::linux::review_in(&path, trash)?;
    if before.confirmation_token() != after.confirmation_token()
        || report.bytes_per_file != after.logical_bytes()
    {
        return Err(changed(
            "The candidate changed while checking it; review again",
        ));
    }
    Ok(DuplicateTrashReview {
        root,
        keeper: keeper.to_owned(),
        candidate: candidate.to_owned(),
        expected_hash: expected_hash.into(),
        identity,
        trash_review: after,
    })
}

#[cfg(target_os = "linux")]
fn apply_in(
    review: &DuplicateTrashReview,
    confirmation: &str,
    trash: &Path,
) -> io::Result<Outcome> {
    home_trash::linux::apply_guarded_in(
        &review.trash_review,
        confirmation,
        trash,
        || {
            let (_, identity) = pair(
                &review.root,
                &review.keeper,
                &review.candidate,
                &review.expected_hash,
                &AtomicBool::new(false),
            )?;
            if identity != review.identity {
                return Err(changed("A checked copy or keeper changed; review again"));
            }
            Ok(())
        },
        || {},
    )
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    struct Fixture {
        _area: tempfile::TempDir,
        root: PathBuf,
        trash: PathBuf,
        hash: String,
    }
    impl Fixture {
        fn new() -> Self {
            let area = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
            let root = area.path().join("source");
            let trash = area.path().join("Trash");
            for dir in [&root, &trash, &trash.join("files"), &trash.join("info")] {
                fs::create_dir(dir).unwrap();
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
            }
            for name in ["keeper", "candidate", "other"] {
                fs::write(root.join(name), b"duplicate contents").unwrap();
            }
            Self {
                _area: area,
                root,
                trash,
                hash: blake3::hash(b"duplicate contents").to_hex().to_string(),
            }
        }
        fn review(&self) -> DuplicateTrashReview {
            review_in(
                &self.root,
                Path::new("keeper"),
                Path::new("candidate"),
                &self.hash,
                &self.trash,
                &AtomicBool::new(false),
            )
            .unwrap()
        }
        fn untouched(&self) {
            assert_eq!(
                fs::read(self.root.join("candidate")).unwrap(),
                b"duplicate contents"
            );
            assert_eq!(fs::read_dir(self.trash.join("files")).unwrap().count(), 0);
            assert_eq!(fs::read_dir(self.trash.join("info")).unwrap().count(), 0);
        }
    }

    #[test]
    fn explicit_trash_moves_one_copy_and_preserves_keeper_and_other_copy() {
        let f = Fixture::new();
        let review = f.review();
        f.untouched();
        assert!(apply_in(&review, "wrong confirmation", &f.trash).is_err());
        f.untouched();
        let Outcome::Trashed { item } =
            apply_in(&review, review.confirmation_token(), &f.trash).unwrap()
        else {
            panic!("expected verified Trash move")
        };
        assert!(!f.root.join("candidate").exists());
        assert_eq!(fs::read(item).unwrap(), b"duplicate contents");
        for name in ["keeper", "other"] {
            assert_eq!(fs::read(f.root.join(name)).unwrap(), b"duplicate contents");
        }
    }

    #[test]
    fn stale_keeper_same_bytes_new_identity_and_stale_content_refuse_move() {
        let f = Fixture::new();
        let review = f.review();
        fs::rename(f.root.join("keeper"), f.root.join("old")).unwrap();
        fs::write(f.root.join("keeper"), b"duplicate contents").unwrap();
        assert!(apply_in(&review, review.confirmation_token(), &f.trash).is_err());
        f.untouched();
        let review = f.review();
        fs::write(f.root.join("keeper"), b"changed contents!").unwrap();
        assert!(apply_in(&review, review.confirmation_token(), &f.trash).is_err());
        f.untouched();
    }

    #[test]
    fn changed_candidate_links_and_cancelled_review_do_not_move_a_file() {
        let f = Fixture::new();
        let review = f.review();
        fs::rename(f.root.join("candidate"), f.root.join("saved")).unwrap();
        fs::write(f.root.join("candidate"), b"duplicate contents").unwrap();
        assert!(apply_in(&review, review.confirmation_token(), &f.trash).is_err());
        f.untouched();
        fs::hard_link(f.root.join("candidate"), f.root.join("alias")).unwrap();
        assert!(
            review_in(
                &f.root,
                Path::new("keeper"),
                Path::new("candidate"),
                &f.hash,
                &f.trash,
                &AtomicBool::new(false)
            )
            .is_err()
        );
        fs::remove_file(f.root.join("alias")).unwrap();
        assert!(
            review_in(
                &f.root,
                Path::new("keeper"),
                Path::new("candidate"),
                &f.hash,
                &f.trash,
                &AtomicBool::new(true)
            )
            .is_err()
        );
        f.untouched();
    }

    #[test]
    fn no_keeper_self_traversal_or_backup_path_can_be_trashed() {
        let f = Fixture::new();
        for candidate in [
            "keeper",
            "../candidate",
            "App-backup/copy",
            "snapshots/copy",
            ".git/object",
            "Reference/copy",
        ] {
            assert!(
                review_in(
                    &f.root,
                    Path::new("keeper"),
                    Path::new(candidate),
                    &f.hash,
                    &f.trash,
                    &AtomicBool::new(false)
                )
                .is_err(),
                "{candidate}"
            );
        }
        assert!(
            review_in(
                &f.root,
                Path::new("keeper"),
                Path::new("candidate"),
                &"0".repeat(64),
                &f.trash,
                &AtomicBool::new(false)
            )
            .is_err()
        );
        f.untouched();
    }
}
