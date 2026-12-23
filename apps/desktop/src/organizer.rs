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

#[cfg(target_os = "linux")]
use crate::organizer_impact::ImpactPreview;
#[cfg(target_os = "linux")]
use pira_core::classify::ExtensionRules;
#[cfg(target_os = "linux")]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[cfg(target_os = "linux")]
pub struct RuleChange {
    pub before: ExtensionRules,
    pub after: ExtensionRules,
    pub suffix: String,
    pub old: Option<Category>,
    pub new: Option<Category>,
}

#[cfg(target_os = "linux")]
#[derive(Default)]
pub struct RuleStudio {
    pub loaded: Option<Result<ExtensionRules, &'static str>>,
    pub change: Option<RuleChange>,
    pub classified: Option<Vec<RuleRow>>,
    pub notice: Option<&'static str>,
    pub busy: bool,
    pub impact: Option<ImpactPreview>,
    pub impact_busy: bool,
    impact_cancel: Option<Arc<AtomicBool>>,
}

#[cfg(target_os = "linux")]
fn classify_selected(names: &[String], rules: &ExtensionRules) -> Vec<RuleRow> {
    names
        .iter()
        .map(|name| RuleRow {
            name: name.clone(),
            hint: rules.hint(Path::new(name)),
        })
        .collect()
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
    #[cfg(target_os = "linux")]
    pub rule_studio: RuleStudio,
    rule_value: String,
    pub pending: bool,
    pub result: Option<Result<Preview, String>>,
    #[cfg(target_os = "linux")]
    pub batch_review: Option<Result<crate::organizer_group::GroupReview, String>>,
    #[cfg(target_os = "linux")]
    pub batch_notice: Option<crate::organizer_group::GroupNotice>,
    prefix_value: String,
    first_value: String,
    pub(crate) generation: u64,
    #[cfg(target_os = "linux")]
    pub actions: crate::organizer_actions::Flow,
}

impl Organizer {
    pub fn new(dark: bool, cx: &mut Context<Workspace>) -> Self {
        let prefix = cx.new(|cx| {
            SearchInput::with_path_placeholder(dark, "e.g. Trip or گزارش", cx)
                .with_accessible_name("Filename prefix")
        });
        let first = cx.new(|cx| {
            let mut input = SearchInput::with_path_placeholder(dark, "First number", cx)
                .with_accessible_name("First number");
            input.set_exact_line("1", cx);
            input
        });
        let rule_suffix = cx.new(|cx| {
            SearchInput::with_path_placeholder(dark, "e.g. csv or .csv", cx)
                .with_accessible_name("Rule extension")
        });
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
            #[cfg(target_os = "linux")]
            rule_studio: RuleStudio::default(),
            rule_value: String::new(),
            pending: false,
            result: None,
            #[cfg(target_os = "linux")]
            batch_review: None,
            #[cfg(target_os = "linux")]
            batch_notice: None,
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

    pub fn impact_busy(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.rule_studio.impact_busy
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    pub fn rules_busy(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.rule_studio.busy
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    pub fn actions_committing_group(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.actions.committing
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    pub fn clear_preview(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.result = None;
        self.rule_preview = None;
        #[cfg(target_os = "linux")]
        {
            self.actions.review = None;
            self.batch_review = None;
            self.rule_studio.change = None;
            self.rule_studio.classified = None;
            self.rule_studio.impact = None;
            if let Some(cancel) = &self.rule_studio.impact_cancel {
                cancel.store(true, Ordering::Relaxed);
            }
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
            crate::organizer_group::GroupReview::prepare(
                &folder, files, prefix, start, order, &expected,
            )
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::InvalidData {
                    "The reviewed names no longer match the preview. Preview the names again."
                        .into()
                } else {
                    group_review_error(&error).into()
                }
            })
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

    #[cfg(target_os = "linux")]
    pub fn confirm_organizer_group(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Organizer
            || self.picker_open
            || self.organizer.pending
            || self.organizer.actions.open
            || !self.organizer.actions.editable()
            || !self.native_organizer_can_commit()
            || !self.organizer.can_review_group()
        {
            return;
        }
        let Some(Ok(review)) = self.organizer.batch_review.take() else {
            return;
        };
        if !self.organizer.selection.as_ref().is_some_and(|selection| {
            review.matches_current(
                &selection.folder,
                &selection.files,
                self.organizer.prefix.read(cx).query(),
                self.organizer.first.read(cx).query(),
                self.organizer.order,
            )
        }) {
            self.organizer.clear_preview();
            self.organizer.batch_review = Some(Err(
                "Selection or rename options changed. Preview and check again.".into(),
            ));
            cx.notify();
            return;
        }
        self.organizer.pending = true;
        // Reuse the existing commit/navigation fence.
        self.organizer.actions.committing = true;
        self.organizer.batch_notice = None;
        let work = cx.background_spawn(async move { review.apply() });
        cx.spawn(async move |weak, cx| {
            let notice = work.await;
            let _ = weak.update(cx, |this, cx| {
                // Conservatively invalidate every possibly stale path result,
                // including uncertain/partial outcomes. Do not start any scans.
                this.invalidate_organizer_paths(true, true, true);
                this.organizer.clear_preview();
                this.organizer.selection = None;
                this.organizer.pending = false;
                this.organizer.actions.committing = false;
                this.organizer.batch_notice = Some(notice);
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

    #[cfg(target_os = "linux")]
    fn can_manage_rules(&self) -> bool {
        self.page == Page::Organizer
            && self.organizer.mode == Mode::Categories
            && !self.picker_open
            && !self.organizer.pending
            && !self.organizer.actions.open
            && self.organizer.actions.editable()
    }

    #[cfg(target_os = "linux")]
    pub fn load_organizer_rules(&mut self, cx: &mut Context<Self>) {
        if !self.can_manage_rules() {
            return;
        }
        let Some(config) = dirs::config_dir() else {
            self.organizer.rule_studio.notice =
                Some("The user configuration folder is unavailable.");
            cx.notify();
            return;
        };
        self.organizer.clear_preview();
        self.organizer.rule_studio.loaded = None;
        self.organizer.rule_studio.notice = None;
        self.organizer.rule_studio.busy = true;
        self.organizer.pending = true;
        let task =
            cx.background_spawn(async move { pira_core::category_rules_store::load(&config) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                this.organizer.pending = false;
                let studio = &mut this.organizer.rule_studio;
                studio.busy = false;
                studio.loaded = Some(result.map_err(|_| "Saved rules could not be loaded. No saved rules will be applied or overwritten. Inspect the private config and reload."));
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    pub fn review_organizer_rule_save(&mut self, cx: &mut Context<Self>) {
        if !self.can_manage_rules() {
            return;
        }
        let studio = &mut self.organizer.rule_studio;
        let Some(Ok(before)) = studio.loaded.as_ref() else {
            return;
        };
        studio.change = None;
        let rule = match ExtensionRule::new(
            self.organizer.rule_suffix.read(cx).query(),
            self.organizer.rule_category,
        ) {
            Ok(rule) => rule,
            Err(message) => {
                studio.notice = Some(message);
                cx.notify();
                return;
            }
        };
        let suffix = rule.suffix().to_owned();
        let old = before.find(&suffix).map(ExtensionRule::category);
        let new = Some(rule.category());
        let after = match before.with_rule(rule) {
            Ok(after) => after,
            Err(message) => {
                studio.notice = Some(message);
                cx.notify();
                return;
            }
        };
        studio.notice = None;
        studio.change = Some(RuleChange {
            before: before.clone(),
            after,
            suffix,
            old,
            new,
        });
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    pub fn review_organizer_rule_remove(
        &mut self,
        suffix: &str,
        expected: Category,
        cx: &mut Context<Self>,
    ) {
        if !self.can_manage_rules() {
            return;
        }
        let studio = &mut self.organizer.rule_studio;
        let Some(Ok(before)) = studio.loaded.as_ref() else {
            return;
        };
        if before.find(suffix).map(ExtensionRule::category) != Some(expected) {
            return;
        }
        let Some(after) = before.without(suffix) else {
            return;
        };
        studio.notice = None;
        studio.change = Some(RuleChange {
            before: before.clone(),
            after,
            suffix: suffix.into(),
            old: Some(expected),
            new: None,
        });
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    pub fn confirm_organizer_rule_change(&mut self, cx: &mut Context<Self>) {
        if !self.can_manage_rules() {
            return;
        }
        let studio = &mut self.organizer.rule_studio;
        let Some(change) = studio.change.take() else {
            return;
        };
        if studio.loaded.as_ref().and_then(|rules| rules.as_ref().ok()) != Some(&change.before) {
            studio.notice = Some("Saved rules changed. Reload and review again.");
            cx.notify();
            return;
        }
        // Field edits normally clear review via observers. Also compare with
        // the exact current fields when saving/replacing a rule.
        if let Some(category) = change.new
            && !ExtensionRule::new(
                self.organizer.rule_suffix.read(cx).query(),
                self.organizer.rule_category,
            )
            .is_ok_and(|rule| rule.suffix() == change.suffix && rule.category() == category)
        {
            studio.notice = Some("Rule inputs changed. Review again.");
            cx.notify();
            return;
        }
        let Some(config) = dirs::config_dir() else {
            studio.notice = Some("The user configuration folder is unavailable.");
            cx.notify();
            return;
        };
        studio.classified = None;
        studio.impact = None;
        studio.notice = None;
        studio.busy = true;
        self.organizer.pending = true;
        let task = cx.background_spawn(async move {
            let result =
                pira_core::category_rules_store::save(&config, &change.before, &change.after);
            (result, change.after)
        });
        cx.spawn(async move |weak, cx| {
            let (result, after) = task.await;
            let _ = weak.update(cx, |this, cx| {
                this.organizer.pending = false;
                this.organizer.clear_preview();
                let studio = &mut this.organizer.rule_studio;
                studio.busy = false;
                match result {
                    Ok(()) => {
                        studio.loaded = Some(Ok(after));
                        studio.notice = Some("Saved local rule set. Classify selected files explicitly to use it.");
                    }
                    Err(_) => {
                        studio.loaded = None;
                        studio.notice = Some("Save was not confirmed. Reload saved rules before trying again. No file operation was requested.");
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    pub fn classify_organizer_selection(&mut self, cx: &mut Context<Self>) {
        if !self.can_manage_rules() {
            return;
        }
        let model = &mut self.organizer;
        let (Some(selection), Some(Ok(rules))) = (&model.selection, &model.rule_studio.loaded)
        else {
            return;
        };
        let rows = classify_selected(&selection.files, rules);
        model.rule_studio.change = None;
        model.rule_preview = None;
        model.rule_studio.classified = Some(rows);
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    pub fn compare_organizer_rule_impact(&mut self, cx: &mut Context<Self>) {
        if !self.can_manage_rules() || self.cancel.is_some() {
            return;
        }
        let Some(scan) = self.scan.clone() else {
            return;
        };
        let Some(Ok(rules)) = &self.organizer.rule_studio.loaded else {
            return;
        };
        let rules = rules.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let generation = self.organizer.generation;
        let studio = &mut self.organizer.rule_studio;
        studio.impact = None;
        studio.notice = None;
        studio.change = None;
        studio.impact_busy = true;
        studio.impact_cancel = Some(cancel);
        self.organizer.pending = true;
        let work = cx.background_spawn(async move {
            let result = pira_core::category_impact::compare(&scan, &rules, &worker_cancel);
            (scan, rules, result)
        });
        cx.spawn(async move |weak, cx| {
            let (scan, rules, result) = work.await;
            let _ = weak.update(cx, |this, cx| {
                this.organizer.pending = false;
                let studio = &mut this.organizer.rule_studio;
                studio.impact_busy = false;
                let stopped = studio.impact_cancel.take().is_some_and(|cancel| cancel.load(Ordering::Relaxed));
                let current = this.page == Page::Organizer && this.organizer.generation == generation
                    && this.scan.as_ref().is_some_and(|current| Arc::ptr_eq(current, &scan))
                    && studio.loaded.as_ref().and_then(|loaded| loaded.as_ref().ok()) == Some(&rules);
                if current {
                    match result {
                        _ if stopped => studio.notice = Some("Comparison stopped. Existing scan unchanged."),
                        Ok(report) => studio.impact = Some(ImpactPreview::new(&scan, rules, report)),
                        Err(_) => studio.notice = Some("Could not compare these indexed results. Only consistent built-in scans of at most one million files are supported. Existing scan unchanged."),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    pub fn stop_organizer_rule_impact(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Organizer {
            return;
        }
        if let Some(cancel) = &self.organizer.rule_studio.impact_cancel {
            cancel.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    #[cfg(target_os = "linux")]
    pub fn copy_organizer_impact_path(
        &mut self,
        index: usize,
        expected: &Path,
        cx: &mut Context<Self>,
    ) {
        if !self.can_manage_rules() {
            return;
        }
        let studio = &mut self.organizer.rule_studio;
        let loaded = studio
            .loaded
            .as_ref()
            .and_then(|loaded| loaded.as_ref().ok());
        let Some(preview) = studio
            .impact
            .as_ref()
            .filter(|preview| preview.is_current(self.scan.as_ref(), loaded))
        else {
            return;
        };
        if let Some(path) = preview
            .report
            .examples
            .get(index)
            .filter(|row| row.path == expected)
            .and_then(|row| row.path.to_str())
        {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.to_owned()));
            studio.notice =
                Some("Copied the indexed example path. It was not opened or rechecked.");
            cx.notify();
        }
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
