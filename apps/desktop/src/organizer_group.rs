//! Bounded Linux group rename: core fingerprints are the only approval authority.
use crate::organizer_actions::valid_id;
use pira_core::organize::{self, Options, Order};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    io,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowState {
    ReviewOnly,
    NotAttempted,
    PendingRename,
    Renamed,
    RenamedRecovered,
    UndoPending,
    #[serde(rename = "undo_blocked_original_occupied")]
    UndoBlocked,
    Restored,
    RestoredRecovered,
    Conflict,
    Unknown,
}

impl RowState {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReviewOnly => "Proposed",
            Self::NotAttempted => "Not attempted",
            Self::PendingRename => "Intent recorded; original in place",
            Self::Renamed => "Renamed",
            Self::RenamedRecovered => "Renamed; completion marker missing",
            Self::UndoPending => "Undo intent recorded",
            Self::UndoBlocked => "Undo blocked: original name occupied",
            Self::Restored => "Restored",
            Self::RestoredRecovered => "Restored; completion marker missing",
            Self::Conflict => "Conflict; inspect both names",
            Self::Unknown => "Unknown; inspect before retrying",
        }
    }

    pub fn inspectable(self) -> bool {
        !matches!(self, Self::ReviewOnly | Self::NotAttempted)
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct GroupRow {
    pub state: RowState,
    pub receipt: String,
    pub original: String,
    pub proposed: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GroupReport {
    pub state: String,
    pub batch_receipt: String,
    pub folder: PathBuf,
    pub rows: Vec<GroupRow>,
    atomic: bool,
    overwrite: bool,
    permanent_deletion: bool,
    approval: Option<String>,
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Unexpected group rename receipt",
    )
}

fn basename(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(value)) if value == std::ffi::OsStr::new(name))
        && components.next().is_none()
        && !name.contains('\0')
}

impl GroupReport {
    fn decode(raw: serde_json::Value, folder: &Path) -> io::Result<Self> {
        let report: Self = serde_json::from_value(raw)?;
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        if report.atomic
            || report.overwrite
            || report.permanent_deletion
            || report.folder != std::path::absolute(folder)?
            || !valid_id(&report.batch_receipt)
            || !(2..=4).contains(&report.rows.len())
            || report.rows.iter().any(|row| {
                !basename(&row.original)
                    || !basename(&row.proposed)
                    || !names.insert(&row.original)
                    || !names.insert(&row.proposed)
                    || !valid_id(&row.receipt)
                    || row.receipt == report.batch_receipt
                    || !ids.insert(&row.receipt)
            })
        {
            return Err(invalid());
        }
        Ok(report)
    }

    pub fn inspect(folder: &Path, id: &str) -> io::Result<Self> {
        let report = Self::decode(organize::batch_receipt(folder, id)?, folder)?;
        if report.state != "observed"
            || report.batch_receipt != id
            || report.approval.is_some()
            || report
                .rows
                .iter()
                .any(|row| row.state == RowState::ReviewOnly)
        {
            return Err(invalid());
        }
        Ok(report)
    }
}

pub struct GroupReview {
    pub report: GroupReport,
    files: Vec<String>,
    prefix: String,
    start: u32,
    order: Order,
}

impl GroupReview {
    pub fn prepare(
        folder: &Path,
        files: Vec<String>,
        prefix: String,
        start: u32,
        order: Order,
        expected: &[(String, String)],
    ) -> io::Result<Self> {
        let (raw, review_only) = organize::rename_batch(
            folder,
            &files,
            &Options {
                prefix: &prefix,
                start,
                digits: 3,
                order,
            },
            None,
        )?;
        let report = GroupReport::decode(raw, folder)?;
        if !review_only
            || report.state != "review_only"
            || report.approval.as_deref() != Some(report.batch_receipt.as_str())
            || report.rows.len() != expected.len()
            || report.rows.iter().zip(expected).any(|(row, (old, new))| {
                row.state != RowState::ReviewOnly || &row.original != old || &row.proposed != new
            })
        {
            return Err(invalid());
        }
        Ok(Self {
            report,
            files,
            prefix,
            start,
            order,
        })
    }

    pub fn matches_current(
        &self,
        folder: &Path,
        files: &[String],
        prefix: &str,
        start: &str,
        order: Order,
    ) -> bool {
        std::path::absolute(folder).is_ok_and(|path| path == self.report.folder)
            && self.files == files
            && self.prefix == prefix
            && start.parse::<u32>().ok() == Some(self.start)
            && self.order == order
    }

    pub fn apply(self) -> GroupNotice {
        let GroupReview {
            report: reviewed,
            files,
            prefix,
            start,
            order,
        } = self;
        let attempted = organize::rename_batch(
            &reviewed.folder,
            &files,
            &Options {
                prefix: &prefix,
                start,
                digits: 3,
                order,
            },
            Some(&reviewed.batch_receipt),
        );
        let outcome = attempted.ok().and_then(|(raw, complete)| {
            let report = GroupReport::decode(raw, &reviewed.folder).ok()?;
            if report.approval.is_some()
                || report.batch_receipt != reviewed.batch_receipt
                || report.rows.len() != reviewed.rows.len()
                || report
                    .rows
                    .iter()
                    .zip(&reviewed.rows)
                    .any(|(row, expected)| {
                        row.original != expected.original
                            || row.proposed != expected.proposed
                            || row.receipt != expected.receipt
                            || row.state == RowState::ReviewOnly
                    })
                || ((report.state == "completed"
                    && complete
                    && report.rows.iter().all(|row| row.state == RowState::Renamed))
                    == (report.state == "stopped" && !complete))
            {
                return None;
            }
            Some(report)
        });
        GroupNotice { reviewed, outcome }
    }
}

pub struct GroupNotice {
    pub reviewed: GroupReport,
    pub outcome: Option<GroupReport>,
}

impl GroupNotice {
    pub fn title(&self) -> &'static str {
        match self.outcome.as_ref().map(|report| report.state.as_str()) {
            Some("completed") => "Group rename completed",
            Some("stopped") => "Group rename stopped — inspect each file",
            _ => "Group rename outcome unconfirmed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{MetadataExt, PermissionsExt},
    };

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::Builder::new()
            .prefix("pira-group-apply-")
            .tempdir_in(std::env::current_dir().unwrap())
            .unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.path().join("گزارش.CSV"), b"alpha").unwrap();
        fs::write(dir.path().join("photo.png"), b"beta").unwrap();
        dir
    }

    fn review(folder: &Path) -> GroupReview {
        let files = ["گزارش.CSV".to_owned(), "photo.png".to_owned()].to_vec();
        let expected = [
            ("گزارش.CSV".into(), "review-001.CSV".into()),
            ("photo.png".into(), "review-002.png".into()),
        ];
        GroupReview::prepare(
            folder,
            files,
            "review".into(),
            1,
            Order::Selection,
            &expected,
        )
        .unwrap()
    }

    #[test]
    fn exact_group_review_apply_and_individual_undo() {
        let dir = fixture();
        let p = dir.path();
        let review = review(p);
        let old = fs::metadata(p.join("گزارش.CSV")).unwrap().ino();
        assert_eq!(fs::read_dir(p).unwrap().count(), 2);
        let batch = review.report.batch_receipt.clone();
        let notice = review.apply();
        assert_eq!(notice.title(), "Group rename completed");
        assert_eq!(fs::metadata(p.join("review-001.CSV")).unwrap().ino(), old);
        assert_eq!(fs::read(p.join("review-001.CSV")).unwrap(), b"alpha");
        assert_eq!(fs::read(p.join("review-002.png")).unwrap(), b"beta");
        let report = GroupReport::inspect(p, &batch).unwrap();
        assert!(report.rows.iter().all(|r| r.state == RowState::Renamed));
        let child = &report.rows[0].receipt;
        let raw = organize::rename_receipt(p, child, None).unwrap();
        let token = raw["undo_approval"].as_str().unwrap();
        let undone = organize::rename_receipt(p, child, Some(token)).unwrap();
        assert_eq!(undone["state"], "restored");
        assert_eq!(fs::read(p.join("گزارش.CSV")).unwrap(), b"alpha");
        assert_eq!(fs::metadata(p.join("گزارش.CSV")).unwrap().ino(), old);
        assert_eq!(
            GroupReport::inspect(p, &batch).unwrap().rows[0].state,
            RowState::Restored
        );
    }

    #[test]
    fn changed_view_options_and_mismatched_order_cannot_use_review() {
        let dir = fixture();
        let p = dir.path();
        let review = review(p);
        let files = ["گزارش.CSV".to_owned(), "photo.png".to_owned()];
        assert!(review.matches_current(p, &files, "review", "1", Order::Selection));
        assert!(!review.matches_current(p, &files, "other", "1", Order::Selection));
        assert!(!review.matches_current(p, &files, "review", "2", Order::Selection));
        assert!(!review.matches_current(p, &files, "review", "1", Order::Name));
        let reversed = [files[1].clone(), files[0].clone()];
        assert!(!review.matches_current(p, &reversed, "review", "1", Order::Selection));
        let expected = [
            ("photo.png".into(), "review-002.png".into()),
            ("گزارش.CSV".into(), "review-001.CSV".into()),
        ];
        assert!(
            GroupReview::prepare(
                p,
                files.to_vec(),
                "review".into(),
                1,
                Order::Selection,
                &expected
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(p).unwrap().count(), 2);
    }

    #[test]
    fn changed_content_or_occupied_destination_fail_closed() {
        for collision in [true, false] {
            let dir = fixture();
            let p = dir.path();
            let review = review(p);
            if collision {
                fs::write(p.join("review-002.png"), b"occupant").unwrap();
            } else {
                fs::write(p.join("photo.png"), b"changed").unwrap();
            }
            let batch = review.report.batch_receipt.clone();
            let notice = review.apply();
            assert!(notice.outcome.is_none());
            assert_eq!(notice.title(), "Group rename outcome unconfirmed");
            assert!(GroupReport::inspect(p, &batch).is_err());
            assert_eq!(fs::read(p.join("گزارش.CSV")).unwrap(), b"alpha");
            assert!(!p.join("review-001.CSV").exists());
            assert!(!p.join(".pira-organizer").exists());
            if collision {
                assert_eq!(fs::read(p.join("review-002.png")).unwrap(), b"occupant");
            }
        }
    }
}
