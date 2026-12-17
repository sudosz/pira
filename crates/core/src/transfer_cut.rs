//! In-process Cut workflow over the explicit receipt-backed Linux move.
//! Review and inspection do not perform any file operation.
use super::{move_file_recorded, move_receipt};
use serde::Deserialize;
use std::{
    io,
    path::{Path, PathBuf},
};

/// A reviewed single-file move. No approval token is exposed to the UI.
#[derive(Debug)]
pub struct CutReview {
    source: PathBuf,
    destination: PathBuf,
    bytes: u64,
    receipt: CutReceipt,
}

#[derive(Debug, Clone)]
pub struct CutReceipt {
    from: PathBuf,
    to: PathBuf,
    id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutState {
    PendingMove,
    Moved,
    MoveUnconfirmed,
    UndoBlockedOriginalOccupied,
    UndoPending,
    Restored,
    RestoreUnconfirmed,
    Conflict,
}

#[derive(Debug)]
pub struct CutObservation {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub state: CutState,
    undo: Option<String>,
    receipt: CutReceipt,
}

#[derive(Deserialize)]
struct WireReview {
    source: PathBuf,
    destination: PathBuf,
    bytes: u64,
    receipt: String,
}

#[derive(Deserialize)]
struct WireObservation {
    source: PathBuf,
    destination: PathBuf,
    state: CutState,
    undo_approval: Option<String>,
}

impl CutReview {
    pub fn prepare(source: &Path, destination_directory: &Path) -> io::Result<Self> {
        let wire: WireReview =
            serde_json::from_value(move_file_recorded(source, destination_directory, None)?)
                .map_err(io::Error::other)?;
        fn parent(path: &Path) -> io::Result<PathBuf> {
            path.parent()
                .map(Path::to_path_buf)
                .ok_or_else(|| io::Error::other("review path has no parent directory"))
        }
        let receipt = CutReceipt {
            from: parent(&wire.source)?,
            to: parent(&wire.destination)?,
            id: wire.receipt,
        };
        Ok(Self {
            source: wire.source,
            destination: wire.destination,
            bytes: wire.bytes,
            receipt,
        })
    }

    pub fn source(&self) -> &Path {
        &self.source
    }

    pub fn destination(&self) -> &Path {
        &self.destination
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Retain this before applying, so an uncertain result can be inspected.
    pub fn receipt(&self) -> &CutReceipt {
        &self.receipt
    }

    /// Call only after the person confirms the exact reviewed paths.
    pub fn apply(self) -> io::Result<CutObservation> {
        let value = move_file_recorded(&self.source, &self.receipt.to, Some(&self.receipt.id))?;
        self.receipt.observation(value)
    }
}

impl CutReceipt {
    /// Reopen a known receipt across process restarts. Inspect verifies the
    /// supplied identity and folders against the durable intent before use.
    pub fn reopen(from: PathBuf, to: PathBuf, id: String) -> Self {
        Self { from, to, id }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    fn observation(&self, value: serde_json::Value) -> io::Result<CutObservation> {
        let wire: WireObservation = serde_json::from_value(value).map_err(io::Error::other)?;
        Ok(CutObservation {
            source: wire.source,
            destination: wire.destination,
            state: wire.state,
            undo: wire.undo_approval,
            receipt: self.clone(),
        })
    }

    pub fn inspect(&self) -> io::Result<CutObservation> {
        self.observation(move_receipt(&self.from, &self.to, &self.id, None)?)
    }
}

impl CutObservation {
    pub fn can_undo(&self) -> bool {
        self.undo.is_some()
    }

    /// Call only after a separate confirmation of the exact reverse paths.
    pub fn apply_undo(self) -> io::Result<Self> {
        let token = self
            .undo
            .as_deref()
            .ok_or_else(|| io::Error::other("this receipt does not permit undo"))?;
        let receipt = self.receipt;
        receipt.observation(move_receipt(
            &receipt.from,
            &receipt.to,
            &receipt.id,
            Some(token),
        )?)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::DirBuilderExt};

    #[test]
    fn typed_review_and_reopened_undo_preserve_exact_paths_and_bytes() {
        let area = tempfile::Builder::new()
            .prefix("cut-fixture-")
            .tempdir_in(std::env::current_dir().unwrap())
            .unwrap();
        let from = area.path().join("from");
        let to = area.path().join("to");
        for folder in [&from, &to] {
            fs::DirBuilder::new().mode(0o700).create(folder).unwrap();
        }
        let original = from.join("گزارش.txt");
        let moved = to.join("گزارش.txt");
        fs::write(&original, b"exact").unwrap();
        let review = CutReview::prepare(&original, &to).unwrap();
        assert_eq!(review.source(), original);
        assert_eq!(review.destination(), moved);
        assert_eq!(review.bytes(), 5);
        assert_eq!(fs::read_dir(&from).unwrap().count(), 1);
        assert!(!moved.exists());
        let id = review.receipt().id().to_string();
        assert_eq!(review.apply().unwrap().state, CutState::Moved);
        let receipt = CutReceipt::reopen(from, to, id);
        fs::write(&original, b"occupied").unwrap();
        let blocked = receipt.inspect().unwrap();
        assert_eq!(blocked.state, CutState::UndoBlockedOriginalOccupied);
        assert!(!blocked.can_undo());
        assert!(blocked.apply_undo().is_err());
        assert_eq!(fs::read(&original).unwrap(), b"occupied");
        fs::remove_file(&original).unwrap();
        let undo = receipt.inspect().unwrap();
        assert_eq!(undo.source, original);
        assert_eq!(undo.destination, moved);
        assert!(undo.can_undo());
        assert_eq!(undo.apply_undo().unwrap().state, CutState::Restored);
        assert_eq!(fs::read(&original).unwrap(), b"exact");
        assert!(!moved.exists());
    }
}
