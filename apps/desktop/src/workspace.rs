use gpui::{
    App, Bounds, Context, PathPromptOptions, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use gpui::{AppContext, TaskExt};
use pira_core::{
    duplicate, plan, providers,
    scan::{self, Scan, ScanOptions},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Files,
    Cleanup,
    Duplicates,
    Tools,
}
impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Files => "Files",
            Self::Cleanup => "Cleanup",
            Self::Duplicates => "Duplicates",
            Self::Tools => "Tools",
        }
    }
    pub fn description(self) -> &'static str {
        match self {
            Self::Overview => "Understand what occupies your storage.",
            Self::Files => "Browse your indexed files, largest first.",
            Self::Cleanup => "Review potential caches and build artifacts.",
            Self::Duplicates => "Compare full-content fingerprints.",
            Self::Tools => "Discover optional tools without running them.",
        }
    }
}
pub struct Workspace {
    pub page: Page,
    pub dark: bool,
    pub root: Option<PathBuf>,
    pub scan: Option<Arc<Scan>>,
    pub cleanup: Option<plan::CleanupPlan>,
    pub duplicates: Option<duplicate::Duplicates>,
    pub tools: Vec<providers::Provider>,
    pub cancel: Option<Arc<AtomicBool>>,
    pub message: String,
}
impl Workspace {
    fn new() -> Self {
        Self {
            page: Page::Overview,
            dark: true,
            root: None,
            scan: None,
            cleanup: None,
            duplicates: None,
            tools: providers::discover(),
            cancel: None,
            message: "Choose a location to begin. No background scanning.".into(),
        }
    }
    pub fn scan_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.cancel.is_some() {
            return;
        }
        self.root = Some(root.clone());
        self.scan = None;
        self.cleanup = None;
        self.duplicates = None;
        self.message = "Scanning selected location…".into();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        let job = cx.background_spawn(async move {
            scan::scan(&root, &ScanOptions::default(), &cancel).map(|s| {
                let p = plan::propose(&s);
                (Arc::new(s), p)
            })
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.cancel = None;
                match result {
                    Ok((s, p)) => {
                        this.message = if s.cancelled || s.truncated || s.error_count > 0 {
                            format!(
                                "Partial scan · {} errors · {} files",
                                s.error_count,
                                s.files.len()
                            )
                        } else {
                            format!(
                                "Scan complete · {} files · {} folders",
                                s.files.len(),
                                s.directories
                            )
                        };
                        this.scan = Some(s);
                        this.cleanup = Some(p);
                    }
                    Err(e) => this.message = format!("Scan failed: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub fn choose(&mut self, cx: &mut Context<Self>) {
        if self.cancel.is_some() {
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select a storage location".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.scan_root(path, cx);
                    }
                }
                Ok(Ok(None)) => {}
                _ => {
                    this.message =
                        "Folder picker unavailable. Launch Pira with a folder path.".into();
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub fn find_duplicates(&mut self, cx: &mut Context<Self>) {
        if self.cancel.is_some() {
            return;
        }
        let Some(s) = self.scan.clone() else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        self.message = "Comparing file content…".into();
        let job = cx.background_spawn(async move { duplicate::find_duplicates(&s, &cancel) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.cancel = None;
                this.message = format!(
                    "{} matching groups · {} errors{}",
                    result.groups.len(),
                    result.errors.len(),
                    if result.cancelled {
                        " · cancelled"
                    } else {
                        ""
                    }
                );
                this.duplicates = Some(result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = &self.cancel {
            c.store(true, Ordering::Relaxed);
            self.message = "Cancelling…".into();
            cx.notify();
        }
    }
}
pub fn run() {
    let root = std::env::args_os().nth(1).map(PathBuf::from);
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1160.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(850.), px(550.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Pira".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                app_id: Some("io.github.sudosz.pira".into()),
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|cx| {
                    let mut app = Workspace::new();
                    if let Some(path) = root {
                        app.scan_root(path, cx);
                    }
                    app
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
