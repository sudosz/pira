//! A bounded view of one explicitly chosen restic snapshot. No path entry
//! or child action is accepted unless it was returned as a direct folder.
use pira_core::backup::{BrowseEntry, BrowseKind, SnapshotListing};
use std::{io, sync::Arc};

pub const ROWS: usize = 8;
const HISTORY: usize = 32;

#[derive(Clone, Debug)]
pub enum Action {
    Initial,
    Child(String),
    Back,
    Up,
    Refresh,
    Retry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    Visit,
    Back,
    Refresh,
}

#[derive(Clone, Debug)]
struct Request {
    folder: String,
    motion: Motion,
}

pub struct Browser {
    pub snapshot: String,
    listing: Option<SnapshotListing>,
    previous: Vec<String>,
    pending: Option<(Arc<()>, Request)>,
    failure: Option<(Request, &'static str)>,
    page: usize,
}

impl Browser {
    pub fn new(snapshot: String) -> Self {
        Self {
            snapshot,
            listing: None,
            previous: Vec::new(),
            pending: None,
            failure: None,
            page: 0,
        }
    }

    pub fn listing(&self) -> Option<&SnapshotListing> {
        self.listing.as_ref()
    }

    pub fn pending_folder(&self) -> Option<&str> {
        self.pending
            .as_ref()
            .map(|(_, request)| request.folder.as_str())
    }

    pub fn failure(&self) -> Option<(&str, &'static str)> {
        self.failure
            .as_ref()
            .map(|(request, message)| (request.folder.as_str(), *message))
    }

    pub fn can_back(&self) -> bool {
        !self.previous.is_empty()
    }

    pub fn page(&self) -> usize {
        self.page
    }

    pub fn pages(&self) -> usize {
        self.listing
            .as_ref()
            .map_or(1, |listing| listing.entries.len().div_ceil(ROWS).max(1))
    }

    pub fn visible(&self) -> impl Iterator<Item = (usize, &BrowseEntry)> {
        self.listing
            .iter()
            .flat_map(|listing| listing.entries.iter())
            .enumerate()
            .skip(self.page * ROWS)
            .take(ROWS)
    }

    pub fn move_page(&mut self, step: isize) {
        self.page = self.page.saturating_add_signed(step).min(self.pages() - 1);
    }

    pub fn begin(&mut self, action: Action) -> Option<(Arc<()>, String)> {
        if self.pending.is_some() {
            return None;
        }
        let current = self.listing.as_ref();
        let request = match action {
            Action::Initial if current.is_none() && self.failure.is_none() => Request {
                folder: "/".into(),
                motion: Motion::Visit,
            },
            Action::Child(path)
                if current.is_some_and(|listing| {
                    listing
                        .entries
                        .iter()
                        .any(|row| row.kind == BrowseKind::Folder && row.path == path)
                }) =>
            {
                Request {
                    folder: path,
                    motion: Motion::Visit,
                }
            }
            Action::Back => Request {
                folder: self.previous.last()?.clone(),
                motion: Motion::Back,
            },
            Action::Up => {
                let folder = &current?.folder;
                if folder == "/" {
                    return None;
                }
                let parent = folder.rsplit_once('/')?.0;
                Request {
                    folder: if parent.is_empty() {
                        "/".into()
                    } else {
                        parent.into()
                    },
                    motion: Motion::Visit,
                }
            }
            Action::Refresh => Request {
                folder: current?.folder.clone(),
                motion: Motion::Refresh,
            },
            Action::Retry => self.failure.as_ref()?.0.clone(),
            _ => return None,
        };
        self.failure = None;
        let token = Arc::new(());
        let folder = request.folder.clone();
        self.pending = Some((token.clone(), request));
        Some((token, folder))
    }

    pub fn finish(&mut self, token: &Arc<()>, result: io::Result<SnapshotListing>) {
        if !self
            .pending
            .as_ref()
            .is_some_and(|(active, _)| Arc::ptr_eq(active, token))
        {
            return;
        }
        let Some((_, request)) = self.pending.take() else {
            return;
        };
        match result {
            Ok(listing)
                if listing.snapshot == self.snapshot
                    && listing.folder == request.folder
                    && !listing.recursive
                    && !listing.file_contents_read
                    && !listing.recovery_verified =>
            {
                if request.motion == Motion::Back {
                    self.previous.pop();
                } else if request.motion == Motion::Visit
                    && let Some(old) = &self.listing
                    && old.folder != listing.folder
                {
                    if self.previous.len() == HISTORY {
                        self.previous.remove(0);
                    }
                    self.previous.push(old.folder.clone());
                }
                self.listing = Some(listing);
                self.page = 0;
            }
            Ok(_) => {
                self.failure = Some((
                    request,
                    "Returned metadata did not match the requested snapshot and folder.",
                ))
            }
            Err(error) => {
                let message = match error.kind() {
                    io::ErrorKind::TimedOut => "Reading this folder timed out.",
                    io::ErrorKind::InvalidData => {
                        "Restic returned unsupported, oversized or ambiguous metadata."
                    }
                    io::ErrorKind::NotFound => {
                        "The folder, repository or restic executable was not found."
                    }
                    _ => {
                        "Could not read this folder. Check the repository, password file and restic installation."
                    }
                };
                self.failure = Some((request, message));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn listing(folder: &str, rows: &[(String, BrowseKind)]) -> SnapshotListing {
        SnapshotListing {
            snapshot: "a".repeat(64),
            folder: folder.into(),
            entries: rows
                .iter()
                .map(|(name, kind)| BrowseEntry {
                    name: name.clone(),
                    path: format!("{}/{}", folder.trim_end_matches('/'), name),
                    kind: *kind,
                    logical_bytes: None,
                })
                .collect(),
            recursive: false,
            file_contents_read: false,
            recovery_verified: false,
        }
    }
    #[test]
    fn navigate_only_observed_folders_and_preserve_listing_on_failure() {
        let mut state = Browser::new("a".repeat(64));
        assert!(state.begin(Action::Refresh).is_none());
        let (token, folder) = state.begin(Action::Initial).unwrap();
        assert_eq!(folder, "/");
        assert!(state.begin(Action::Initial).is_none());
        state.finish(
            &token,
            Ok(listing(
                "/",
                &[
                    ("docs".into(), BrowseKind::Folder),
                    ("link".into(), BrowseKind::SymbolicLink),
                ],
            )),
        );
        assert!(state.begin(Action::Child("/link".into())).is_none());
        assert!(state.begin(Action::Child("/unknown".into())).is_none());
        let (token, folder) = state.begin(Action::Child("/docs".into())).unwrap();
        assert_eq!(folder, "/docs");
        state.finish(&token, Err(io::Error::from(io::ErrorKind::NotFound)));
        assert_eq!(state.listing().unwrap().folder, "/");
        assert!(!state.can_back());
        let (retry, folder) = state.begin(Action::Retry).unwrap();
        assert_eq!(folder, "/docs");
        state.finish(&token, Ok(listing("/docs", &[])));
        assert_eq!(state.pending_folder(), Some("/docs"));
        state.finish(&retry, Ok(listing("/docs", &[])));
        assert!(state.listing().unwrap().entries.is_empty());
        assert!(state.can_back());
        let (token, folder) = state.begin(Action::Up).unwrap();
        assert_eq!(folder, "/");
        state.finish(&token, Ok(listing("/", &[])));
        let (token, folder) = state.begin(Action::Back).unwrap();
        assert_eq!(folder, "/docs");
        state.finish(&token, Ok(listing("/docs", &[])));
        let (token, folder) = state.begin(Action::Refresh).unwrap();
        assert_eq!(folder, "/docs");
        let mut incorrect = listing("/docs", &[]);
        incorrect.file_contents_read = true;
        state.finish(&token, Ok(incorrect));
        assert!(state.failure().is_some());
        assert_eq!(state.listing().unwrap().folder, "/docs");
    }

    #[test]
    fn paging_is_local_and_new_listing_resets_page() {
        let mut browser = Browser::new("a".repeat(64));
        let (token, _) = browser.begin(Action::Initial).unwrap();
        let rows = (0..17)
            .map(|n| (n.to_string(), BrowseKind::File))
            .collect::<Vec<_>>();
        browser.finish(&token, Ok(listing("/", &rows)));
        assert_eq!(browser.pages(), 3);
        browser.move_page(99);
        assert_eq!(browser.visible().count(), 1);
        assert_eq!(browser.visible().next().unwrap().0, 16);
        assert!(browser.pending_folder().is_none());
        let (token, _) = browser.begin(Action::Refresh).unwrap();
        browser.finish(&token, Ok(listing("/", &[])));
        assert_eq!(browser.page(), 0);
        assert_eq!(browser.pages(), 1);
    }
}
