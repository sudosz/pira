//! Explicit desktop access to saved snapshots in an existing local restic repository.
use crate::{
    search_input::SearchInput,
    workspace::{Page, Workspace},
};
use gpui::{AppContext, Context, Entity, PathPromptOptions};
use pira_core::backup::{self, Operation};
use serde_json::Value;
use std::{
    io,
    path::{Path, PathBuf},
};

pub const PAGE_SIZE: usize = 8;

#[derive(Debug)]
pub struct Snapshot {
    pub id: String,
    pub time: String,
}

fn snapshots(value: Value) -> io::Result<Vec<Snapshot>> {
    fn invalid() -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, "Unexpected snapshot listing")
    }
    if value.is_null() {
        return Ok(Vec::new());
    }
    value
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|row| {
            let id = row["id"]
                .as_str()
                .filter(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(invalid)?;
            let time = row["time"]
                .as_str()
                .filter(|time| {
                    (20..=40).contains(&time.len())
                        && time
                            .bytes()
                            .all(|b| b.is_ascii_digit() || b"-T:+.Z".contains(&b))
                })
                .ok_or_else(invalid)?;
            // Keep restic's ordering and the original timezone offset.
            Ok(Snapshot {
                id: id.to_owned(),
                time: time.to_owned(),
            })
        })
        .collect()
}

fn destination(raw: &str) -> Option<PathBuf> {
    let path = Path::new(raw);
    // Never interpret relative paths, a drive root, or trailing separators as a new folder.
    let name = path.file_name()?.to_str()?;
    (path.is_absolute()
        && raw.ends_with(name)
        && !name.ends_with([' ', '.'])
        && !name.contains(':')
        && !raw.chars().any(char::is_control))
    .then(|| path.to_owned())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Location {
    Repository,
    Password,
}

struct Review {
    repository: PathBuf,
    password: PathBuf,
    snapshot: String,
    target: PathBuf,
}

pub struct SavedBackup {
    pub repository: Option<PathBuf>,
    pub password: Option<PathBuf>,
    pub target: Entity<SearchInput>,
    pub results: Option<Vec<Snapshot>>,
    pub selected: Option<String>,
    pub page: usize,
    pub busy: Option<&'static str>,
    pub notice: Option<&'static str>,
    pub verified: Option<PathBuf>,
    review: Option<Review>,
}

impl SavedBackup {
    pub fn new(dark: bool, cx: &mut Context<Workspace>) -> Self {
        let target =
            cx.new(|cx| SearchInput::with_placeholder(dark, "Full path to a new folder", cx));
        cx.observe(&target, |_, _, cx| cx.notify()).detach();
        Self {
            repository: None,
            password: None,
            target,
            results: None,
            selected: None,
            page: 0,
            busy: None,
            notice: None,
            verified: None,
            review: None,
        }
    }
    pub fn review_target(&self) -> Option<&Path> {
        self.review.as_ref().map(|review| review.target.as_path())
    }
    pub fn dismiss_review(&mut self) {
        self.review = None;
    }
    pub fn possible_target(&self, cx: &Context<Workspace>) -> bool {
        destination(self.target.read(cx).query()).is_some()
    }
}

fn hint(error: &io::Error, restore: bool) -> &'static str {
    match (restore, error.kind()) {
        (false, io::ErrorKind::InvalidData) => "Restic returned an unexpected snapshot listing.",
        (false, io::ErrorKind::NotFound) => {
            "A selected path or the restic executable was not found."
        }
        (false, _) => {
            "Could not list snapshots. Check the repository, password file and restic installation."
        }
        (true, io::ErrorKind::AlreadyExists) => {
            "The destination already exists. Choose a new folder; the existing folder was not overwritten."
        }
        (true, _) => {
            "Restore was not verified. It may have left files in the reviewed destination. Inspect that folder and choose a different new folder before retrying."
        }
    }
}

impl Workspace {
    pub fn choose_backup_location(&mut self, location: Location, cx: &mut Context<Self>) {
        if self.picker_open || self.saved_backup.busy.is_some() {
            return;
        }
        self.picker_open = true;
        self.saved_backup.dismiss_review();
        let repository = location == Location::Repository;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: !repository,
            directories: repository,
            multiple: false,
            prompt: Some(
                if repository {
                    "Choose an existing restic repository"
                } else {
                    "Choose a private restic password file"
                }
                .into(),
            ),
        });
        cx.spawn(async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update(cx, |this, cx| {
                this.picker_open = false;
                let model = &mut this.saved_backup;
                match result {
                    Ok(Ok(Some(paths))) => if let Some(path) = paths.into_iter().next() {
                        if repository { model.repository = Some(path); } else { model.password = Some(path); }
                        model.results = None;
                        model.selected = None;
                        model.notice = None;
                        model.verified = None;
                        model.page = 0;
                    },
                    Ok(Ok(None)) => {},
                    _ => model.notice = Some("Picker unavailable. Launch with --backup REPOSITORY PASSWORD_FILE, or try again."),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn list_backup_snapshots(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.picker_open || model.busy.is_some() || model.review.is_some() {
            return;
        }
        let (Some(repository), Some(password)) = (model.repository.clone(), model.password.clone())
        else {
            return;
        };
        model.busy = Some("Reading snapshot metadata…");
        model.results = None;
        model.selected = None;
        model.notice = None;
        model.verified = None;
        model.page = 0;
        let work = cx.background_spawn(async move {
            backup::run(&repository, &password, Operation::List).and_then(snapshots)
        });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_backup;
                model.busy = None;
                match result {
                    Ok(list) => model.results = Some(list),
                    Err(error) => model.notice = Some(hint(&error, false)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn review_backup_restore(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups
            || self.picker_open
            || model.busy.is_some()
            || model.review.is_some()
        {
            return;
        }
        let (Some(repository), Some(password), Some(snapshot), Some(target)) = (
            model.repository.clone(),
            model.password.clone(),
            model.selected.clone(),
            destination(model.target.read(cx).query()),
        ) else {
            return;
        };
        model.verified = None;
        model.notice = None;
        model.review = Some(Review {
            repository,
            password,
            snapshot,
            target,
        });
        cx.notify();
    }

    pub fn run_backup_restore(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.saved_backup;
        if self.page != Page::Backups || self.picker_open || model.busy.is_some() {
            return;
        }
        let Some(Review {
            repository,
            password,
            snapshot,
            target,
        }) = model.review.take()
        else {
            return;
        };
        model.busy = Some("Restoring and verifying stored data…");
        let work = cx.background_spawn(async move {
            let result = backup::run(
                &repository,
                &password,
                Operation::Restore {
                    snapshot: &snapshot,
                    destination: &target,
                },
            );
            result.and_then(|value| {
                if value["verified"] == true {
                    Ok(target)
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Restore not verified",
                    ))
                }
            })
        });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let model = &mut this.saved_backup;
                model.busy = None;
                match result {
                    Ok(target) => model.verified = Some(target),
                    Err(error) => model.notice = Some(hint(&error, true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn listings_require_full_ids_and_preserve_provider_timestamps() {
        let first = "a".repeat(64);
        let second = "b".repeat(64);
        let rows = snapshots(json!([
            {"id":first,"time":"2026-02-01T11:00:00+04:00"},
            {"id":second,"time":"2026-02-01T08:00:00Z"}
        ]))
        .unwrap();
        assert_eq!(rows[1].id, second);
        assert_eq!(rows[0].time, "2026-02-01T11:00:00+04:00");
        assert!(snapshots(json!([{"id":"latest","time":"2026-02-01T08:00:00Z"}])).is_err());
        assert!(snapshots(json!({"messages":[]})).is_err());
        assert!(snapshots(json!([])).unwrap().is_empty());
    }

    #[test]
    fn target_rejects_relative_paths_and_final_dot_components() {
        assert!(destination("relative/folder").is_none());
        assert!(destination("..").is_none());
        assert!(destination("").is_none());
        let current = std::env::current_dir().unwrap();
        assert!(destination(current.join("بازیابی").to_str().unwrap()).is_some());
        assert!(destination(current.join("folder/..").to_str().unwrap()).is_none());
        assert!(destination(current.join("folder:stream").to_str().unwrap()).is_none());
    }
}
