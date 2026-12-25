//! A separate native window. Shell launches supply a selection, never approval.
use super::{FullPathTip, NextControl, Palette, PreviousControl, caption, heading, label, panel};
use crate::{appearance, typography};
use gpui::{
    App, AppContext, Bounds, ClickEvent, Context, Div, FocusHandle, FontWeight, PathPromptOptions,
    Role, TaskExt, TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb,
    size, svg, transparent_black,
};
use pira_core::{
    human_bytes,
    transfer::{
        CopyJob, CopyJobReport, CopyPhase, CopyProgress, CopyStatus, TransferReport, VerifyReport,
        read_transfer_plan_file, verify_files, write_transfer_plan_file, write_transfer_report,
    },
    transfer_plan::TransferIntent,
};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[path = "transfer_pause.rs"]
mod pause;

#[cfg(target_os = "linux")]
#[path = "transfer_cut_ui.rs"]
mod cut_ui;

const MAX_FILES: usize = 256;

fn verify_error_message(kind: std::io::ErrorKind) -> &'static str {
    match kind {
        std::io::ErrorKind::NotFound => "A selected file is no longer available. Choose it again.",
        std::io::ErrorKind::PermissionDenied => {
            "Pira can't read one of these files. Choose a file you can open and try again."
        }
        _ => "Pira couldn't read one of these files. Check that both open, then try again.",
    }
}

fn transfer_path_label(path: &Path) -> String {
    if path.to_str().is_some() {
        return typography::path_label(path);
    }
    // Display the exact native bytes rather than identical replacement glyphs
    // for distinct paths. Do not feed this label back into filesystem APIs.
    let mut label = String::from("Path bytes: ");
    for byte in path.as_os_str().as_encoded_bytes() {
        use std::fmt::Write as _;
        write!(&mut label, "{byte:02x}").expect("write to string");
    }
    label
}

fn shell_selection(args: impl Iterator<Item = OsString>) -> Result<Vec<PathBuf>, &'static str> {
    let paths: Vec<_> = args.take(MAX_FILES + 1).map(PathBuf::from).collect();
    if paths.len() > MAX_FILES {
        return Err("Select no more than 256 files or folders.");
    }
    if paths.iter().any(|path| !path.is_absolute()) {
        return Err("Supply absolute file or folder paths.");
    }
    Ok(paths)
}

pub(crate) fn run(args: impl Iterator<Item = OsString>) {
    let files = match shell_selection(args) {
        Ok(files) => files,
        Err(error) => {
            eprintln!("{error} Usage: pira-desktop --transfer [SOURCE ...]");
            std::process::exit(2);
        }
    };
    gpui_platform::application()
        .with_assets(crate::brand::BrandAssets)
        .run(move |cx: &mut App| {
            super::bind(cx);
            let fonts = typography::load(cx);
            open(files, fonts, cx);
            cx.activate(true);
        });
}

pub(crate) fn open(files: Vec<PathBuf>, fonts: bool, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(660.), px(580.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(440.), px(420.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Pira Transfer".into()),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            app_id: Some("io.github.sudosz.pira".into()),
            ..Default::default()
        },
        move |window, cx| {
            cx.new(|cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                let weak = cx.entity().downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    weak.update(cx, |this: &mut TransferWindow, cx| {
                        if this.cut_busy() {
                            return false;
                        }
                        if this.job.is_some() || this.verify_job.is_some() {
                            this.cancel(cx);
                            // Leave the window alive until the in-flight temporary file
                            // is cleaned up and the actual committed files are reported.
                            return false;
                        }
                        true
                    })
                    .unwrap_or(true)
                });
                TransferWindow {
                    files,
                    verify_mode: false,
                    #[cfg(target_os = "linux")]
                    cut: cut_ui::CutPane::default(),
                    verify_paths: [None, None],
                    verify_job: None,
                    verify_report: None,
                    directory: None,
                    reviewed: None,
                    report: None,
                    progress: None,
                    job: None,
                    picking: false,
                    reviewing: false,
                    details: false,
                    notice: None,
                    appearance: appearance::load(),
                    fonts,
                    focus,
                }
            })
        },
    )
    .detach_and_log_err(cx);
}

struct Running {
    cancel: AtomicBool,
    pause: pause::CopyPause,
    files: usize,
    progress: Mutex<Option<CopyProgress>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Files,
    Folders,
    Destination,
}

fn append_selection(
    current: &[PathBuf],
    picked: Vec<PathBuf>,
) -> Result<Vec<PathBuf>, &'static str> {
    let mut merged = current.to_vec();
    for path in picked {
        if !merged.contains(&path) {
            if merged.len() >= MAX_FILES {
                return Err("Select at most 256 source items.");
            }
            merged.push(path);
        }
    }
    Ok(merged)
}

fn remove_source(current: &mut Vec<PathBuf>, chosen: &Path) -> bool {
    if let Some(index) = current.iter().position(|path| path == chosen) {
        current.remove(index);
        true
    } else {
        false
    }
}

struct TransferWindow {
    files: Vec<PathBuf>,
    verify_mode: bool,
    #[cfg(target_os = "linux")]
    cut: cut_ui::CutPane,
    verify_paths: [Option<PathBuf>; 2],
    verify_job: Option<Arc<AtomicBool>>,
    verify_report: Option<VerifyReport>,
    directory: Option<PathBuf>,
    reviewed: Option<CopyJob>,
    report: Option<CopyJobReport>,
    progress: Option<CopyProgress>,
    job: Option<Arc<Running>>,
    picking: bool,
    reviewing: bool,
    details: bool,
    notice: Option<String>,
    appearance: appearance::Appearance,
    fonts: bool,
    focus: FocusHandle,
}

impl Drop for TransferWindow {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.pause.cancel(&job.cancel);
        }
        if let Some(job) = &self.verify_job {
            job.store(true, Ordering::Relaxed);
        }
    }
}

impl TransferWindow {
    fn cut_busy(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.cut.busy
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    fn cut_selected(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.cut.selected
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    fn busy(&self) -> bool {
        self.picking
            || self.reviewing
            || self.job.is_some()
            || self.verify_job.is_some()
            || self.cut_busy()
    }

    fn set_mode(&mut self, verify: bool, cx: &mut Context<Self>) {
        if !self.busy() && (self.verify_mode != verify || self.cut_selected()) {
            self.verify_mode = verify;
            #[cfg(target_os = "linux")]
            {
                self.cut.selected = false;
            }
            self.notice = None;
            cx.notify();
        }
    }

    fn pick_verify_file(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy() || !self.verify_mode || index >= self.verify_paths.len() {
            return;
        }
        self.picking = true;
        self.notice = None;
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if index == 0 {
                    "Choose the first file"
                } else {
                    "Choose the second file"
                }
                .into(),
            ),
        });
        cx.spawn(async move |weak, cx| {
            let result = prompt.await;
            let _ = weak.update(cx, |this, cx| {
                this.picking = false;
                match result {
                    Ok(Ok(Some(paths))) if paths.len() == 1 => {
                        this.verify_paths[index] = paths.into_iter().next();
                        this.verify_report = None;
                    }
                    Ok(Ok(Some(_))) => this.notice = Some("Choose one existing file.".into()),
                    Ok(Ok(None)) => {}
                    _ => this.notice = Some(
                        "The file picker didn’t open. Retry the selection in your desktop session."
                            .into(),
                    ),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn run_verify(&mut self, cx: &mut Context<Self>) {
        if self.busy() || !self.verify_mode {
            return;
        }
        let [Some(left), Some(right)] = self.verify_paths.clone() else {
            return;
        };
        self.notice = None;
        self.verify_report = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.verify_job = Some(cancel.clone());
        let work = cx.background_spawn(async move { verify_files(&left, &right, &cancel) });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                this.verify_job = None;
                match result {
                    Ok(report) => this.verify_report = Some(report),
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                        this.notice = Some("Comparison cancelled. No result recorded.".into());
                    }
                    Err(error) => {
                        this.notice = Some(verify_error_message(error.kind()).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn verify_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let mut pair = panel(p);
        for (index, title, action) in [
            (0, "FIRST FILE", "Choose first file"),
            (1, "SECOND FILE", "Choose second file"),
        ] {
            let value = self.verify_paths[index]
                .as_deref()
                .map_or_else(|| "No file selected".into(), transfer_path_label);
            pair = pair.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(selected_row(title, value, p).flex_1().min_w_0())
                    .when(!self.busy(), |row| {
                        row.child(
                            button(
                                ("transfer-verify-pick", index),
                                action,
                                p,
                                false,
                                move |this, _, _, cx| this.pick_verify_file(index, cx),
                                cx,
                            )
                            .w(px(144.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center(),
                        )
                    }),
            );
        }
        let mut view = div().flex().flex_col().gap_3().child(pair);
        if let Some(cancel) = self.verify_job.as_ref() {
            view = view.child(
                panel(p)
                    .child(label("Comparing file contents…", p.text))
                    .child(super::operation_progress::unknown(
                        "transfer-verify-progress",
                        "Comparing file contents",
                        p,
                        self.appearance.motion
                            && !cx.reduce_motion()
                            && !cancel.load(Ordering::Relaxed),
                    )),
            );
        }
        if let Some(report) = &self.verify_report {
            view = view.child(
                panel(p)
                    .child(heading(
                        if report.matches {
                            "Files match"
                        } else {
                            "Files differ"
                        },
                        p,
                    ))
                    .child(label(
                        format!(
                            "First: {} · Second: {}",
                            human_bytes(report.left_bytes),
                            human_bytes(report.right_bytes)
                        ),
                        p.muted,
                    )),
            );
        }
        if let Some(error) = &self.notice {
            view = view.child(panel(p).child(label(error.clone(), p.text)));
        }
        view
    }

    fn reset_review(&mut self) {
        self.reviewed = None;
        self.report = None;
        self.progress = None;
        self.details = false;
    }

    fn pick(&mut self, mode: Pick, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.picking = true;
        self.notice = None;
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: mode == Pick::Files,
            directories: mode != Pick::Files,
            multiple: mode != Pick::Destination,
            prompt: Some(
                match mode {
                    Pick::Files => "Add files to copy",
                    Pick::Folders => "Add folders to copy",
                    Pick::Destination => "Choose destination folder",
                }
                .into(),
            ),
        });
        cx.spawn(async move |weak, cx| {
            let result = prompt.await;
            let _ = weak.update(cx, |this, cx| {
                this.picking = false;
                match result {
                    Ok(Ok(Some(paths))) if mode == Pick::Destination && paths.len() == 1 => {
                        this.directory = paths.into_iter().next();
                        this.reset_review();
                    }
                    Ok(Ok(Some(paths))) if mode != Pick::Destination && !paths.is_empty() => {
                        match append_selection(&this.files, paths) {
                            Ok(merged) => {
                                this.files = merged;
                                this.reset_review();
                            }
                            Err(message) => this.notice = Some(message.into()),
                        }
                    }
                    Ok(Ok(Some(_))) => this.notice = Some("Choose one destination folder.".into()),
                    Ok(Ok(None)) => {}
                    _ => this.notice = Some(
                        "The file picker didn’t open. Retry the selection in your desktop session."
                            .into(),
                    ),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_plan(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.verify_mode {
            return;
        }
        self.picking = true;
        self.notice = None;
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open a plan to replace this selection".into()),
        });
        cx.spawn(async move |weak, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(mut paths))) if paths.len() == 1 => {
                    let path = paths.remove(0);
                    Some(
                        cx.background_spawn(async move { read_transfer_plan_file(&path) })
                            .await,
                    )
                }
                Ok(Ok(None)) => None,
                _ => Some(Err(std::io::Error::other("Choose one saved plan file."))),
            };
            let _ = weak.update(cx, |this, cx| {
                this.picking = false;
                match result {
                    Some(Ok(intent)) => {
                        this.files = intent.sources().to_vec();
                        this.directory = Some(intent.destination().to_owned());
                        this.reset_review();
                        this.details = true;
                        this.notice =
                            Some("Plan loaded. Review the selection before copying.".into());
                    }
                    Some(Err(error)) => {
                        this.notice = Some(format!(
                            "Couldn’t open the plan. Choose a readable Pira plan file.\nDetails: {}",
                            typography::path_label(Path::new(&error.to_string()))
                        ));
                    }
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // Place completion feedback in the sticky footer. After export, the
    // summary can extend beyond the initial compact viewport.
    fn report_feedback(&self) -> Option<&str> {
        if self.report.is_some() && !self.verify_mode && !self.cut_selected() && !self.busy() {
            self.notice.as_deref()
        } else {
            None
        }
    }

    fn save_report(&mut self, cx: &mut Context<Self>) {
        if self.busy() || !cfg!(target_os = "linux") {
            return;
        }
        let (Some(attempt), Some(directory)) = (&self.report, self.directory.clone()) else {
            return;
        };
        let Ok(report) = TransferReport::from_attempt(attempt) else {
            self.notice = Some("This result cannot fit in a private report.".into());
            cx.notify();
            return;
        };
        self.picking = true;
        self.notice = None;
        let prompt = cx.prompt_for_new_path(&directory, Some("pira-transfer-report.json"));
        cx.spawn(async move |owner, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(path))) => Some(
                    cx.background_spawn(async move { write_transfer_report(&path, &report) })
                        .await,
                ),
                Ok(Ok(None)) => None,
                _ => Some(Err(std::io::Error::other(
                    "The system save picker is unavailable.",
                ))),
            };
            let _ = owner.update(cx, |this, cx| {
                this.picking = false;
                this.notice = match result {
                    Some(Ok(())) => Some("Private transfer report saved.".into()),
                    Some(Err(error)) => Some(format!(
                        "Couldn’t save the report. Choose a writable folder and a new filename.\nDetails: {}",
                        typography::path_label(Path::new(&error.to_string()))
                    )),
                    None => None,
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_plan(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.verify_mode || self.files.is_empty() {
            return;
        }
        let Some(directory) = self.directory.clone() else {
            return;
        };
        let intent = match TransferIntent::new(directory.clone(), self.files.clone()) {
            Ok(intent) => intent,
            Err(_) => {
                self.notice = Some("The selection cannot be saved as a plan.".into());
                cx.notify();
                return;
            }
        };
        self.picking = true;
        self.notice = None;
        let prompt = cx.prompt_for_new_path(&directory, Some("pira-transfer.json"));
        cx.spawn(async move |weak, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(path))) => Some(
                    cx.background_spawn(async move { write_transfer_plan_file(&path, &intent) })
                        .await,
                ),
                Ok(Ok(None)) => None,
                _ => Some(Err(std::io::Error::other(
                    "The system save picker is unavailable.",
                ))),
            };
            let _ = weak.update(cx, |this, cx| {
                this.picking = false;
                this.notice = match result {
                    Some(Ok(())) => Some("Plan saved. No files were copied.".into()),
                    Some(Err(error)) => Some(format!(
                        "Couldn’t save the plan. Choose a writable folder and a new filename.\nDetails: {}",
                        typography::path_label(Path::new(&error.to_string()))
                    )),
                    None => None,
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn review(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.files.is_empty() {
            return;
        }
        let Some(directory) = self.directory.clone() else {
            return;
        };
        let files = self.files.clone();
        self.reviewed = None;
        self.report = None;
        self.progress = None;
        self.notice = None;
        self.reviewing = true;
        let work = cx.background_spawn(async move { CopyJob::review_mixed(&files, &directory) });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                this.reviewing = false;
                match result {
                    Ok(job) => {
                        this.reviewed = Some(job);
                        this.details = true;
                    }
                    Err(error) => {
                        this.details = true;
                        this.notice = Some(format!(
                            "No files were copied. Check the selected files and destination, then review again.\nDetails: {}",
                            typography::path_label(Path::new(&error.to_string()))
                        ))
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(reviewed) = self.reviewed.take() else {
            return;
        };
        let signal = Arc::new(Running {
            cancel: AtomicBool::new(false),
            pause: pause::CopyPause::default(),
            files: reviewed.file_count(),
            progress: Mutex::new(None),
        });
        self.job = Some(signal.clone());
        self.progress = None;
        self.notice = None;
        let runner = signal.clone();
        let work = cx.background_spawn(async move {
            reviewed.execute(&runner.cancel, |progress| {
                if let Ok(mut latest) = runner.progress.lock() {
                    *latest = Some(progress);
                }
                runner.pause.checkpoint(progress, &runner.cancel);
            })
        });
        cx.spawn(async move |weak, cx| {
            let report = work.await;
            let _ = weak.update(cx, |this, cx| {
                this.job = None;
                this.progress = None;
                this.report = Some(report);
                this.details = true;
                cx.notify();
            });
        })
        .detach();
        // Progress is sampled, not rerendered per I/O chunk. All file operations
        // stay in the background executor on every platform.
        cx.spawn(async move |weak, cx| {
            let mut last_pause = pause::PauseState::Running;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let next = signal
                    .progress
                    .lock()
                    .ok()
                    .and_then(|mut latest| latest.take());
                let pause = signal.pause.state();
                let pause_changed = pause != last_pause;
                last_pause = pause;
                if !weak
                    .update(cx, |this, cx| {
                        if this
                            .job
                            .as_ref()
                            .is_none_or(|active| !Arc::ptr_eq(active, &signal))
                        {
                            return false;
                        }
                        if let Some(next) = next {
                            this.progress = Some(next);
                        }
                        if next.is_some() || pause_changed {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &self.job
            && job.files > 1
        {
            job.pause.toggle(&job.cancel);
            cx.notify();
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &self.job {
            job.pause.cancel(&job.cancel);
        }
        if let Some(job) = &self.verify_job {
            job.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }
}

fn button(
    id: impl Into<gpui::ElementId>,
    text: &'static str,
    p: Palette,
    primary: bool,
    handler: impl Fn(&mut TransferWindow, &ClickEvent, &mut Window, &mut Context<TransferWindow>)
    + 'static,
    cx: &Context<TransferWindow>,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(text)
        .tab_index(0)
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |style| style.border_color(rgb(p.focus)))
        .cursor_pointer()
        .rounded(px(7.))
        .px_3()
        .py_2()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(if primary { p.button } else { p.active }))
        .text_color(rgb(if primary { p.button_text } else { p.text }))
        .hover(|style| style.opacity(0.88))
        .active(|style| style.opacity(0.72))
        .on_click(cx.listener(handler))
        .child(text)
}

fn exact_label(
    id: impl Into<gpui::ElementId>,
    value: String,
    color: u32,
    p: Palette,
) -> impl IntoElement {
    label(value.clone(), color)
        .text_ellipsis_middle()
        .id(id)
        .aria_label(value.clone())
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: value.clone(),
                palette: p,
            })
            .into()
        })
}

fn selected_row(name: &'static str, value: String, p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(caption(name, p))
        .child(exact_label(name, value, p.text, p))
}

fn file_row(
    index: usize,
    path: &Path,
    state: &'static str,
    detail: Option<String>,
    p: Palette,
) -> Div {
    div()
        .flex()
        .items_start()
        .gap_3()
        .py_2()
        .border_t_1()
        .border_color(rgb(p.border))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(exact_label(
                    ("transfer-source", index),
                    transfer_path_label(path),
                    p.text,
                    p,
                ))
                .when_some(detail, |row, detail| {
                    row.child(exact_label(("transfer-detail", index), detail, p.muted, p))
                }),
        )
        .child(label(state, p.muted).flex_none())
}

fn status_text(status: &CopyStatus) -> &'static str {
    match status {
        CopyStatus::Copied => "Verified",
        CopyStatus::DestinationExists => "Already exists",
        CopyStatus::SourceChanged => "Source changed",
        CopyStatus::Failed => "Failed",
        CopyStatus::Cancelled => "Cancelled",
    }
}

fn progress_text(progress: Option<&CopyProgress>) -> String {
    let Some(progress) = progress else {
        return "Starting…".into();
    };
    let phase = match progress.phase {
        CopyPhase::Copying => "Copying",
        CopyPhase::Verifying => "Verifying",
        CopyPhase::Finished => "Processed",
    };
    format!(
        "{phase} · File {} of {}",
        progress.index + 1,
        progress.total
    )
}

impl Render for TransferWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::new(self.appearance.theme_mode.is_dark(window.appearance()));
        let running = self.job.as_ref();
        let cancelling = running.is_some_and(|job| job.cancel.load(Ordering::Relaxed));
        let pause = running.map_or(pause::PauseState::Running, |job| job.pause.state());
        let can_pause = running.is_some_and(|job| {
            !cancelling
                && job.files > 1
                && (pause != pause::PauseState::Running
                    || self
                        .progress
                        .is_none_or(|progress| progress.index + 1 < job.files))
        });

        #[cfg(target_os = "linux")]
        let cut_content = self.cut_selected().then(|| self.cut_panel(p, cx));
        #[cfg(not(target_os = "linux"))]
        let cut_content: Option<Div> = None;
        let content = if let Some(content) = cut_content {
            content
        } else if self.verify_mode {
            self.verify_panel(p, cx)
        } else {
            let source = match self.files.as_slice() {
                [] => "Add files or folders to copy".into(),
                [item] => transfer_path_label(item),
                items => format!("{} items selected", items.len()),
            };
            let destination = self
                .directory
                .as_deref()
                .map_or_else(|| "No destination selected".into(), transfer_path_label);
            let selection = panel(p)
                .child(selected_row("SOURCE", source, p))
                .when(!self.busy(), |selection| {
                    selection.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(button(
                                "transfer-add-files",
                                "Add files",
                                p,
                                false,
                                |this, _, _, cx| this.pick(Pick::Files, cx),
                                cx,
                            ))
                            .child(button(
                                "transfer-add-folders",
                                "Add folders",
                                p,
                                false,
                                |this, _, _, cx| this.pick(Pick::Folders, cx),
                                cx,
                            ))
                            .when(!self.files.is_empty(), |row| {
                                row.child(button(
                                    "transfer-clear-sources",
                                    "Clear",
                                    p,
                                    false,
                                    |this, _, _, cx| {
                                        this.files.clear();
                                        this.notice = None;
                                        this.reset_review();
                                        cx.notify();
                                    },
                                    cx,
                                ))
                            }),
                    )
                })
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .items_center()
                        .pt_3()
                        .border_t_1()
                        .border_color(rgb(p.border))
                        .child(
                            selected_row("DESTINATION", destination, p)
                                .flex_1()
                                .min_w_0(),
                        )
                        .when(!self.busy(), |row| {
                            row.child(button(
                                "transfer-pick-destination",
                                "Choose destination",
                                p,
                                false,
                                |this, _, _, cx| this.pick(Pick::Destination, cx),
                                cx,
                            ))
                        }),
                );
            let mut content = div().flex().flex_col().gap_3().child(selection);
            if !self.busy() {
                content = content.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(button(
                            "transfer-open-plan",
                            "Open plan",
                            p,
                            false,
                            |this, _, _, cx| this.open_plan(cx),
                            cx,
                        ))
                        .when(!self.files.is_empty() && self.directory.is_some(), |row| {
                            row.child(button(
                                "transfer-save-plan",
                                "Save plan",
                                p,
                                false,
                                |this, _, _, cx| this.save_plan(cx),
                                cx,
                            ))
                        })
                        .child(label("Plans contain file locations only.", p.muted).min_w_0()),
                );
            }
            if self.reviewing {
                content = content.child(
                    panel(p)
                        .child(label("Checking selected paths…", p.text))
                        .child(super::operation_progress::unknown(
                            "transfer-review-progress",
                            "Checking selected paths",
                            p,
                            self.appearance.motion && !cx.reduce_motion(),
                        )),
                );
            }
            if running.is_some() {
                let status = progress_text(self.progress.as_ref());
                let track = self
                    .progress
                    .as_ref()
                    .filter(|progress| progress.total_bytes != 0)
                    .map_or_else(
                        || {
                            super::operation_progress::unknown(
                                "transfer-copy-progress",
                                "Processing transfer",
                                p,
                                self.appearance.motion
                                    && !cx.reduce_motion()
                                    && !cancelling
                                    && pause == pause::PauseState::Running,
                            )
                        },
                        |progress| {
                            super::operation_progress::known(
                                "transfer-copy-progress",
                                "Current file bytes processed",
                                progress.bytes,
                                progress.total_bytes,
                                p,
                            )
                        },
                    );
                content = content.child(
                    panel(p)
                        .child(label(
                            if cancelling {
                                "Cancelling…".into()
                            } else {
                                match pause {
                                    pause::PauseState::Running => status,
                                    pause::PauseState::Requested => {
                                        "Pause requested · finishing current file".into()
                                    }
                                    pause::PauseState::Paused => "Paused between files".into(),
                                }
                            },
                            p.text,
                        ))
                        .child(track),
                );
            }
            if let Some(report) = &self.report {
                let verified = report
                    .files
                    .iter()
                    .filter(|file| file.status == CopyStatus::Copied)
                    .count();
                let folders_created = report
                    .folders
                    .iter()
                    .filter(|row| row.status == CopyStatus::Copied)
                    .count();
                content = content.child(panel(p)
                .child(heading(if report.is_complete() { "Transfer complete" } else { "Transfer incomplete" }, p))
                .when(!report.folders.is_empty(), |panel| panel.child(label(
                    format!("{folders_created} of {} folders created", report.folders.len()), p.muted)))
                .child(label(format!("{} of {} verified · {} copied", verified, report.files.len(), human_bytes(report.copied_bytes)), p.muted))
                .when(cfg!(target_os = "linux") && !self.busy(), |summary| summary.child(
                    div().flex().child(button("save-transfer-report", "Save private report…", p, false,
                        |this, _, _, cx| this.save_report(cx), cx))
                ))
                .when(!report.is_complete(), |summary| summary.child(label(
                    "Originals are unchanged. Files already verified remain at the destination.", p.muted,
                ))));
            }
            if self.report_feedback().is_none()
                && let Some(error) = &self.notice
            {
                content = content.child(panel(p).child(label(error.clone(), p.text)));
            }
            if !self.files.is_empty() && running.is_none() {
                let mut paths = if !self.details {
                    Vec::new()
                } else if let Some(report) = &self.report {
                    report
                        .files
                        .iter()
                        .enumerate()
                        .map(|(index, result)| {
                            file_row(
                                index,
                                &result.file.source,
                                status_text(&result.status),
                                result
                                    .error
                                    .as_ref()
                                    .map(|error| typography::path_label(Path::new(error))),
                                p,
                            )
                        })
                        .collect::<Vec<_>>()
                } else if let Some(review) = &self.reviewed {
                    review
                        .review_report()
                        .files
                        .iter()
                        .enumerate()
                        .map(|(index, file)| {
                            file_row(
                                index,
                                &file.source,
                                if file.destination_exists_at_review {
                                    "Will skip"
                                } else {
                                    "Reviewed"
                                },
                                Some(format!(
                                    "{} · {}",
                                    transfer_path_label(&file.destination),
                                    human_bytes(file.bytes)
                                )),
                                p,
                            )
                        })
                        .collect()
                } else {
                    self.files
                        .iter()
                        .enumerate()
                        .map(|(index, path)| {
                            let path_to_remove = path.clone();
                            file_row(index, path, "Selected", None, p).when(!self.busy(), |row| {
                                row.child(button(
                                    ("transfer-remove-source", index),
                                    "Remove",
                                    p,
                                    false,
                                    move |this, _, _, cx| {
                                        if !this.busy()
                                            && remove_source(&mut this.files, &path_to_remove)
                                        {
                                            this.notice = None;
                                            this.reset_review();
                                            this.details = !this.files.is_empty();
                                            cx.notify();
                                        }
                                    },
                                    cx,
                                ))
                            })
                        })
                        .collect()
                };
                if self.details {
                    let offset = paths.len();
                    if let Some(report) = &self.report {
                        paths.extend(report.folders.iter().enumerate().map(|(index, row)| {
                            file_row(
                                offset + index,
                                &row.folder.source,
                                if row.status == CopyStatus::Copied {
                                    "Folder created"
                                } else {
                                    status_text(&row.status)
                                },
                                row.error
                                    .as_ref()
                                    .map(|error| typography::path_label(Path::new(error))),
                                p,
                            )
                        }));
                    } else if let Some(review) = &self.reviewed {
                        paths.extend(review.review_report().folders.iter().enumerate().map(
                            |(index, folder)| {
                                file_row(
                                    offset + index,
                                    &folder.source,
                                    if review.folder_will_be_skipped(folder) {
                                        "Will skip"
                                    } else {
                                        "Folder"
                                    },
                                    Some(transfer_path_label(&folder.destination)),
                                    p,
                                )
                            },
                        ));
                    }
                }
                content = content.child(
                    panel(p)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(heading(
                                    if self.report.is_some() {
                                        "Results"
                                    } else {
                                        "Selection"
                                    },
                                    p,
                                ))
                                .child(button(
                                    "transfer-details",
                                    if self.details {
                                        "Hide details"
                                    } else {
                                        "Details"
                                    },
                                    p,
                                    false,
                                    |this, _, _, cx| {
                                        this.details = !this.details;
                                        cx.notify();
                                    },
                                    cx,
                                )),
                        )
                        .children(paths),
                );
            }
            content
        };
        let verify_cancelling = self
            .verify_job
            .as_ref()
            .is_some_and(|job| job.load(Ordering::Relaxed));
        let report_feedback = self.report_feedback();
        let footer = if let Some(message) = report_feedback {
            message
        } else if self.cut_selected() {
            "Local move only. Never overwrites an existing file."
        } else if self.verify_mode {
            if verify_cancelling {
                "Stopping comparison…"
            } else if self.verify_job.is_some() {
                "Comparing file contents…"
            } else {
                "Compare two existing files without copying."
            }
        } else if running.is_some() {
            if cancelling {
                "Waiting for the current operation to stop."
            } else {
                "Copying new files only. No originals are removed."
            }
        } else if self.reviewing {
            "Checking the selection without writing."
        } else if self.reviewed.is_some() {
            "Existing files stay untouched. Existing folders are not merged."
        } else {
            "Originals stay untouched."
        };
        div()
            .id("pira-transfer")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(p.bg))
            .text_color(rgb(p.text))
            .font(typography::ui(self.fonts))
            .track_focus(&self.focus)
            .key_context("Pira")
            .tab_group()
            .tab_stop(false)
            .on_action(cx.listener(|_, _: &NextControl, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &PreviousControl, window, cx| window.focus_prev(cx)))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_5()
                    .py_4()
                    .child(
                        div()
                            .size(px(34.))
                            .rounded(px(8.))
                            .bg(rgb(p.button))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .path(crate::brand::MARK)
                                    .size(px(22.))
                                    .text_color(rgb(p.button_text)),
                            ),
                    )
                    .child(
                        div().flex().flex_col().child(caption("PIRA", p)).child(
                            div()
                                .text_size(px(23.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Transfer"),
                        ),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .gap_2()
                    .px_5()
                    .pb_3()
                    .when(!self.busy(), |row| {
                        row.child(button(
                            "transfer-mode-copy",
                            "Copy",
                            p,
                            !self.verify_mode && !self.cut_selected(),
                            |this, _, _, cx| this.set_mode(false, cx),
                            cx,
                        ))
                        .child(button(
                            "transfer-mode-verify",
                            "Verify only",
                            p,
                            self.verify_mode,
                            |this, _, _, cx| this.set_mode(true, cx),
                            cx,
                        ))
                        .when(cfg!(target_os = "linux"), |row| {
                            #[cfg(target_os = "linux")]
                            let row = row.child(button(
                                "transfer-mode-cut",
                                "Cut",
                                p,
                                self.cut_selected(),
                                |this, _, _, cx| this.select_cut(cx),
                                cx,
                            ));
                            row
                        })
                    }),
            )
            .child(
                div()
                    .id("transfer-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_5()
                    .pb_4()
                    .child(content),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_5()
                    .py_3()
                    .border_t_1()
                    .border_color(rgb(p.border))
                    .child(
                        label(
                            footer.to_owned(),
                            if report_feedback.is_some() {
                                p.text
                            } else {
                                p.muted
                            },
                        )
                        .id("transfer-footer-status")
                        .role(Role::Status)
                        .aria_label(footer.to_owned())
                        .flex_1()
                        .min_w_0(),
                    )
                    .when(self.cut_selected(), |row| {
                        #[cfg(target_os = "linux")]
                        let row = self.cut_footer(row, p, cx);
                        row
                    })
                    .when(can_pause, |row| {
                        row.child(button(
                            "transfer-pause",
                            match pause {
                                pause::PauseState::Running => "Pause after file",
                                pause::PauseState::Requested => "Keep copying",
                                pause::PauseState::Paused => "Resume",
                            },
                            p,
                            false,
                            |this, _, _, cx| this.toggle_pause(cx),
                            cx,
                        ))
                    })
                    .when(
                        (running.is_some() && !cancelling)
                            || (self.verify_job.is_some() && !verify_cancelling),
                        |row| {
                            row.child(button(
                                "transfer-cancel",
                                "Cancel",
                                p,
                                false,
                                |this, _, _, cx| this.cancel(cx),
                                cx,
                            ))
                        },
                    )
                    .when(
                        !self.verify_mode
                            && !self.cut_selected()
                            && !self.busy()
                            && !self.files.is_empty()
                            && self.directory.is_some()
                            && self.reviewed.is_none(),
                        |row| {
                            row.child(button(
                                "transfer-review",
                                "Review copy",
                                p,
                                true,
                                |this, _, _, cx| this.review(cx),
                                cx,
                            ))
                        },
                    )
                    .when(
                        !self.verify_mode
                            && !self.cut_selected()
                            && !self.busy()
                            && self.reviewed.is_some(),
                        |row| {
                            row.child(button(
                                "transfer-start",
                                "Copy & verify",
                                p,
                                true,
                                |this, _, _, cx| this.start(cx),
                                cx,
                            ))
                        },
                    )
                    .when(
                        self.verify_mode
                            && !self.busy()
                            && self.verify_paths.iter().all(Option::is_some),
                        |row| {
                            row.child(button(
                                "transfer-verify-start",
                                "Verify files",
                                p,
                                true,
                                |this, _, _, cx| this.run_verify(cx),
                                cx,
                            ))
                        },
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_picks_append_and_deduplicate_in_order() {
        let file = PathBuf::from("file");
        let folder = PathBuf::from("folder");
        let current = vec![file.clone()];
        assert_eq!(
            append_selection(&current, vec![folder.clone(), file.clone()]).unwrap(),
            vec![file, folder],
        );
        let full = (0..MAX_FILES)
            .map(|n| PathBuf::from(n.to_string()))
            .collect::<Vec<_>>();
        assert!(append_selection(&full, vec![PathBuf::from("extra")]).is_err());
        assert_eq!(
            append_selection(&full, vec![PathBuf::from("0")]).unwrap(),
            full
        );
    }

    #[test]
    fn removing_one_source_keeps_other_entries_and_their_order() {
        let mut sources = ["one", "folder", "folder/child", "two"]
            .map(PathBuf::from)
            .to_vec();
        assert!(remove_source(&mut sources, Path::new("folder")));
        assert_eq!(sources, ["one", "folder/child", "two"].map(PathBuf::from));
        assert!(!remove_source(&mut sources, Path::new("folder")));
    }

    #[cfg(unix)]
    #[test]
    fn shell_selection_does_not_reinterpret_invalid_utf8() {
        use std::os::unix::ffi::OsStringExt;
        let original = OsString::from_vec(b"/inbox/file-\xff".to_vec());
        let picked = shell_selection([original.clone()].into_iter()).unwrap();
        assert_eq!(picked[0].as_os_str(), original);
    }

    #[test]
    fn shell_selection_preserves_file_arguments_and_never_accepts_options_as_relative_paths() {
        let file = if cfg!(windows) {
            r"C:\inbox\گزارش ۱.txt"
        } else {
            "/inbox/گزارش ۱.txt"
        };
        let second = if cfg!(windows) {
            r"C:\inbox\--help"
        } else {
            "/inbox/--help"
        };
        assert_eq!(
            shell_selection([file.into(), second.into()].into_iter()).unwrap(),
            vec![PathBuf::from(file), PathBuf::from(second)],
        );
        assert!(shell_selection(["--help".into()].into_iter()).is_err());
        assert!(shell_selection(std::iter::repeat_n(file.into(), MAX_FILES + 1)).is_err());
        assert!(shell_selection(std::iter::empty()).unwrap().is_empty());
    }
}
