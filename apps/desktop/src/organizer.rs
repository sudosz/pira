//! Native organizer preview. Linux mutation stays behind a separate review.
use crate::{
    search_input::SearchInput,
    workspace::{Page, Workspace},
};
use gpui::{AppContext, Context, Entity, PathPromptOptions};
use pira_core::{
    classify::{Category, CategoryHint, ExtensionRule},
    organize::{self, Order, Preview},
};
use std::path::{Path, PathBuf};

pub struct Selection {
    pub folder: PathBuf,
    pub files: Vec<String>,
}

impl Selection {
    pub fn from_paths(paths: Vec<PathBuf>) -> Result<Self, &'static str> {
        if paths.is_empty() || paths.len() > 256 {
            return Err("Choose 1 to 256 files from one folder.");
        }
        let folder = paths[0]
            .parent()
            .ok_or("Choose files from a single folder.")?;
        let mut files = Vec::with_capacity(paths.len());
        for path in &paths {
            if path.parent() != Some(folder) {
                return Err("Choose files from a single folder.");
            }
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("Choose files with UTF-8 names.")?;
            files.push(name.to_owned());
        }
        Ok(Self {
            folder: folder.to_owned(),
            files,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Names,
    Categories,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RuleRow {
    pub name: String,
    pub hint: CategoryHint,
}

fn preview_rule(names: &[String], raw: &str, category: Category) -> Result<Vec<RuleRow>, String> {
    let rule = ExtensionRule::new(raw, category).map_err(str::to_owned)?;
    Ok(names
        .iter()
        .map(|name| RuleRow {
            name: name.clone(),
            hint: rule.hint(Path::new(name)),
        })
        .collect())
}

pub struct Organizer {
    pub selection: Option<Selection>,
    pub prefix: Entity<SearchInput>,
    pub first: Entity<SearchInput>,
    pub order: Order,
    pub mode: Mode,
    pub rule_suffix: Entity<SearchInput>,
    pub rule_category: Category,
    pub rule_preview: Option<Result<Vec<RuleRow>, String>>,
    rule_value: String,
    pub pending: bool,
    pub result: Option<Result<Preview, String>>,
    #[cfg(target_os = "linux")]
    pub batch_review: Option<Result<(), String>>,
    prefix_value: String,
    first_value: String,
    pub(crate) generation: u64,
    #[cfg(target_os = "linux")]
    pub actions: crate::organizer_actions::Flow,
}

impl Organizer {
    pub fn new(dark: bool, cx: &mut Context<Workspace>) -> Self {
        let prefix =
            cx.new(|cx| SearchInput::with_path_placeholder(dark, "e.g. Trip or گزارش", cx));
        let first = cx.new(|cx| {
            let mut input = SearchInput::with_path_placeholder(dark, "First number", cx);
            input.set_exact_line("1", cx);
            input
        });
        let rule_suffix =
            cx.new(|cx| SearchInput::with_path_placeholder(dark, "e.g. csv or .csv", cx));
        cx.observe(&rule_suffix, |this, entity, cx| {
            let value = entity.read(cx).query();
            if this.organizer.rule_value != value {
                value.clone_into(&mut this.organizer.rule_value);
                this.organizer.clear_preview();
                cx.notify();
            }
        })
        .detach();
        cx.observe(&prefix, |this, entity, cx| {
            let value = entity.read(cx).query();
            if this.organizer.prefix_value != value {
                value.clone_into(&mut this.organizer.prefix_value);
                this.organizer.clear_preview();
                cx.notify();
            }
        })
        .detach();
        cx.observe(&first, |this, entity, cx| {
            let value = entity.read(cx).query();
            if this.organizer.first_value != value {
                value.clone_into(&mut this.organizer.first_value);
                this.organizer.clear_preview();
                cx.notify();
            }
        })
        .detach();
        Self {
            selection: None,
            prefix,
            first,
            order: Order::Name,
            mode: Mode::Names,
            rule_suffix,
            rule_category: Category::Source,
            rule_preview: None,
            rule_value: String::new(),
            pending: false,
            result: None,
            #[cfg(target_os = "linux")]
            batch_review: None,
            prefix_value: String::new(),
            first_value: "1".into(),
            generation: 0,
            #[cfg(target_os = "linux")]
            actions: crate::organizer_actions::Flow::new(
                dark,
                crate::organizer_actions::Purpose::Rename,
                cx,
            ),
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if self.mode != mode {
            self.mode = mode;
            self.clear_preview();
        }
    }

    pub fn set_rule_category(&mut self, category: Category) {
        if self.rule_category != category {
            self.rule_category = category;
            self.clear_preview();
        }
    }

    pub fn set_order(&mut self, order: Order) {
        if self.order != order {
            self.order = order;
            self.clear_preview();
        }
    }

    #[cfg(target_os = "linux")]
    pub fn can_review_group(&self) -> bool {
        self.result.as_ref().is_some_and(|result| {
            result.as_ref().is_ok_and(|preview| {
                (2..=4).contains(&preview.rows.len())
                    && preview
                        .rows
                        .iter()
                        .all(|row| row.status == organize::Status::Proposed)
            })
        })
    }

    pub fn clear_preview(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.result = None;
        self.rule_preview = None;
        #[cfg(target_os = "linux")]
        {
            self.actions.review = None;
            self.batch_review = None;
        }
    }
}

impl Workspace {
    pub fn choose_organizer_files(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Organizer || self.picker_open || self.organizer.pending {
            return;
        }
        #[cfg(target_os = "linux")]
        if self.organizer.actions.open || !self.organizer.actions.editable() {
            return;
        }
        self.picker_open = true;
        let generation = self.organizer.generation;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Choose regular files from one folder".into()),
        });
        cx.spawn(async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update(cx, |this, cx| {
                this.picker_open = false;
                if this.page == Page::Organizer && this.organizer.generation == generation {
                    match result {
                        Ok(Ok(Some(paths))) => {
                            this.organizer.clear_preview();
                            match Selection::from_paths(paths) {
                                Ok(selection) => this.organizer.selection = Some(selection),
                                Err(error) => {
                                    this.organizer.selection = None;
                                    this.organizer.result = Some(Err(error.into()));
                                }
                            }
                        }
                        Ok(Ok(None)) => {}
                        _ => {
                            this.organizer.result = Some(Err(
                                "The picker is not available. Launch with --organize FOLDER FILE... or use the CLI.".into(),
                            ));
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    pub fn review_organizer_group(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.organizer;
        if self.page != Page::Organizer
            || self.picker_open
            || model.pending
            || model.actions.open
            || !model.actions.editable()
            || !model.can_review_group()
        {
            return;
        }
        let (Some(selection), Some(Ok(preview))) = (&model.selection, &model.result) else {
            return;
        };
        let Ok(start) = model.first.read(cx).query().parse::<u32>() else {
            return;
        };
        let expected = preview
            .rows
            .iter()
            .map(|row| (row.source.clone(), row.proposed_name.clone()))
            .collect::<Vec<_>>();
        let folder = selection.folder.clone();
        let files = selection.files.clone();
        let prefix = model.prefix.read(cx).query().to_owned();
        let order = model.order;
        let generation = model.generation;
        model.batch_review = None;
        model.pending = true;
        let work = cx.background_spawn(async move {
            let reply = organize::rename_batch(
                &folder,
                &files,
                &organize::Options {
                    prefix: &prefix,
                    start,
                    digits: 3,
                    order,
                },
                None,
            );
            let report = match reply {
                Ok((report, true)) => report,
                Ok(_) => {
                    return Err(
                        "Group check did not finish. Preview the names and check again.".into(),
                    );
                }
                Err(error) => return Err(group_review_error(&error).into()),
            };
            if group_review_matches(&report, &expected) {
                Ok(())
            } else {
                Err(
                    "The reviewed names no longer match the preview. Preview the names again."
                        .into(),
                )
            }
        });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                this.organizer.pending = false;
                if this.page == Page::Organizer && this.organizer.generation == generation {
                    this.organizer.batch_review = Some(result);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn preview_organizer_rule(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.organizer;
        if self.page != Page::Organizer
            || self.picker_open
            || model.pending
            || model.mode != Mode::Categories
        {
            return;
        }
        #[cfg(target_os = "linux")]
        if model.actions.open || !model.actions.editable() {
            return;
        }
        let Some(selection) = &model.selection else {
            return;
        };
        let outcome = preview_rule(
            &selection.files,
            model.rule_suffix.read(cx).query(),
            model.rule_category,
        );
        model.clear_preview();
        model.rule_preview = Some(outcome);
        cx.notify();
    }

    pub fn preview_organizer_names(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.organizer;
        if self.page != Page::Organizer
            || self.picker_open
            || model.pending
            || model.mode != Mode::Names
        {
            return;
        }
        #[cfg(target_os = "linux")]
        if model.actions.open || !model.actions.editable() {
            return;
        }
        let Some(selection) = &model.selection else {
            return;
        };
        let raw = model.first.read(cx).query();
        let start = raw
            .parse::<u32>()
            .ok()
            .filter(|_| raw.bytes().all(|c| c.is_ascii_digit()));
        let Some(start) = start else {
            model.result = Some(Err("Enter a first number from 0 to 999999999.".into()));
            cx.notify();
            return;
        };
        let prefix = model.prefix.read(cx).query().to_owned();
        let folder = selection.folder.clone();
        let files = selection.files.clone();
        let order = model.order;
        model.clear_preview();
        model.pending = true;
        let generation = model.generation;
        let work = cx.background_spawn(async move {
            organize::preview(
                Path::new(&folder),
                &files,
                &organize::Options {
                    prefix: &prefix,
                    start,
                    digits: 3,
                    order,
                },
            )
            .map_err(|error| error.to_string())
        });
        cx.spawn(async move |weak, cx| {
            let outcome = work.await;
            let _ = weak.update(cx, |this, cx| {
                this.organizer.pending = false;
                if this.page == Page::Organizer && this.organizer.generation == generation {
                    this.organizer.result = Some(outcome);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(target_os = "linux")]
fn group_review_error(error: &std::io::Error) -> &'static str {
    use organize::RenameReviewBlock as Block;
    use std::io::ErrorKind;

    match error
        .get_ref()
        .and_then(|source| source.downcast_ref::<Block>())
    {
        Some(Block::PrivateFolder) => {
            "Group checks need a folder accessible only to you. Choose a private folder; Pira won't change its permissions."
        }
        Some(Block::UnsupportedFilesystem) => {
            "Group checks aren't supported on this filesystem. Use a private folder on ext4, XFS, Btrfs or OverlayFS. You can still preview names here."
        }
        Some(Block::BusyFolder) => {
            "Another Pira operation may be using this folder. Wait for it to finish, then check again."
        }
        Some(Block::IneligibleFile) => {
            "Choose regular files you own, at most 16 MiB each, with no extra links or shared writers."
        }
        Some(Block::FileChanged) => {
            "A file changed while it was checked. Preview the names again before checking."
        }
        Some(Block::TargetsUnavailable) => {
            "One or more proposed names are no longer available. Preview the names again."
        }
        None => match error.kind() {
            ErrorKind::PermissionDenied => {
                "Pira couldn't read the selected folder or files. Choose files you can access and preview the names again."
            }
            ErrorKind::NotFound => {
                "A selected file or folder is missing. Choose the files again and preview the names."
            }
            _ => {
                "Couldn't check these files. Choose an accessible private local folder and preview the names again."
            }
        },
    }
}

#[cfg(target_os = "linux")]
fn group_review_matches(report: &serde_json::Value, expected: &[(String, String)]) -> bool {
    (2..=4).contains(&expected.len())
        && report["state"] == "review_only"
        && report["rows"].as_array().is_some_and(|rows| {
            rows.len() == expected.len()
                && rows.iter().zip(expected).all(|(row, (old, new))| {
                    row["state"] == "review_only"
                        && row["original"].as_str() == Some(old.as_str())
                        && row["proposed"].as_str() == Some(new.as_str())
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_preview_preserves_exact_names_and_selection_order() {
        let names = [
            "گزارش.CSV",
            "report.csv.tmp",
            ".csv",
            "report.csv",
            "README",
        ]
        .map(str::to_owned);
        let rows = preview_rule(&names, "csv", Category::Source).unwrap();
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            names.iter().map(String::as_str).collect::<Vec<_>>()
        );
        assert_eq!(
            rows.iter().map(|row| row.hint.matched).collect::<Vec<_>>(),
            [true, false, false, true, false]
        );
        assert!(preview_rule(&names, "*.csv", Category::Source).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn group_review_errors_use_known_restrictions_not_raw_paths() {
        use organize::RenameReviewBlock as Block;
        use std::io::{Error, ErrorKind};
        let fs_error = Error::new(ErrorKind::InvalidInput, Block::UnsupportedFilesystem);
        assert!(group_review_error(&fs_error).contains("You can still preview names"));
        assert!(
            group_review_error(&Error::new(ErrorKind::InvalidInput, Block::PrivateFolder))
                .contains("won't change its permissions")
        );
        assert!(
            group_review_error(&Error::new(ErrorKind::InvalidInput, Block::IneligibleFile))
                .contains("16 MiB")
        );
        let private = Error::new(ErrorKind::PermissionDenied, "/private/sensitive/path");
        assert!(group_review_error(&private).contains("couldn't read"));
        assert!(!group_review_error(&private).contains("/private"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn group_review_matches_live_names_without_moving_or_journaling() {
        use std::{fs, os::unix::fs::PermissionsExt};

        let fixture = tempfile::Builder::new()
            .prefix("pira-group-review-fixture-")
            .tempdir_in(std::env::current_dir().unwrap())
            .unwrap();
        fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let files = ["گزارش.txt".to_owned(), "B.jpg".to_owned()];
        for file in &files {
            fs::write(fixture.path().join(file), file.as_bytes()).unwrap();
        }
        let options = organize::Options {
            prefix: "مرتب",
            start: 1,
            digits: 3,
            order: Order::Selection,
        };
        let preview = organize::preview(fixture.path(), &files, &options).unwrap();
        let mut expected = preview
            .rows
            .into_iter()
            .map(|row| (row.source, row.proposed_name))
            .collect::<Vec<_>>();
        let (mut report, accepted) =
            organize::rename_batch(fixture.path(), &files, &options, None).unwrap();
        assert!(accepted && group_review_matches(&report, &expected));
        expected.swap(0, 1);
        assert!(!group_review_matches(&report, &expected));
        expected.swap(0, 1);
        report["state"] = serde_json::json!("stopped");
        assert!(!group_review_matches(&report, &expected));
        assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), files.len());
        for file in &files {
            assert_eq!(
                fs::read(fixture.path().join(file)).unwrap(),
                file.as_bytes()
            );
        }
    }

    #[test]
    fn organizer_selection_is_explicit_and_requires_one_folder() {
        assert!(Selection::from_paths(Vec::new()).is_err());
        assert!(Selection::from_paths(vec!["a/a.txt".into(), "b/b.txt".into()]).is_err());
        let paths = vec!["folder/گزارش.JPG".into(), "folder/Alpha.txt".into()];
        let selected = Selection::from_paths(paths).unwrap();
        assert_eq!(selected.folder, Path::new("folder"));
        assert_eq!(selected.files, ["گزارش.JPG", "Alpha.txt"]);
    }
}
