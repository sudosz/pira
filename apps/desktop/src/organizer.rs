//! Native organizer preview. Linux mutation stays behind a separate review.
use crate::{
    search_input::SearchInput,
    workspace::{Page, Workspace},
};
use gpui::{AppContext, Context, Entity, PathPromptOptions};
use pira_core::organize::{self, Order, Preview};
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

pub struct Organizer {
    pub selection: Option<Selection>,
    pub prefix: Entity<SearchInput>,
    pub first: Entity<SearchInput>,
    pub order: Order,
    pub pending: bool,
    pub result: Option<Result<Preview, String>>,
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
            pending: false,
            result: None,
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

    pub fn set_order(&mut self, order: Order) {
        if self.order != order {
            self.order = order;
            self.clear_preview();
        }
    }

    pub fn clear_preview(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.result = None;
        #[cfg(target_os = "linux")]
        {
            self.actions.review = None;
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

    pub fn preview_organizer_names(&mut self, cx: &mut Context<Self>) {
        let model = &mut self.organizer;
        if self.page != Page::Organizer || self.picker_open || model.pending {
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

#[cfg(test)]
mod tests {
    use super::*;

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
