//! Optional, offline first-run guidance. The sample has no path or file handles.
use super::{Palette, action, caption, heading, label, panel};
use crate::workspace::Workspace;
use gpui::{
    Context, FocusHandle, FontWeight, Role, ScrollHandle, Window, div, point, prelude::*, px,
    relative, rgb, transparent_black,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum View {
    Guide,
    Sample,
}

impl View {
    fn alternate(self) -> Self {
        match self {
            Self::Guide => Self::Sample,
            Self::Sample => Self::Guide,
        }
    }
}

pub(crate) struct QuickStart {
    view: View,
    return_focus: Option<FocusHandle>,
    scroll: ScrollHandle,
}

const SAMPLE: [(&str, u32); 3] = [("Media", 600), ("Documents", 300), ("Other", 100)];
const GUIDE: [(&str, &str); 5] = [
    (
        "Explore a folder",
        "Choose a folder yourself. The scan reads file names and metadata; skipped items are not included. File contents are only read for features that need them, such as checksums.",
    ),
    (
        "Review cleanup",
        "Review a suggestion before acting. Logical size is not guaranteed free space: hard links, sparse files and snapshots can change what’s reclaimable.",
    ),
    (
        "Connect a host",
        "Review the saved host key before connecting. If it changes, verify it with the server owner. Opening this guide does not contact any host.",
    ),
    (
        "Make a backup",
        "A completed backup is not proof that you can restore it. Verify it and test restoring to a separate, empty destination.",
    ),
    (
        "Check packages and devices",
        "Package inventory is not a list of files safe to remove. Hardware or package permissions are separate from folder access.",
    ),
];

fn skip_marker() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("pira").join("skip-intro"))
}

fn skipped_at(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|meta| meta.is_file())
}

fn skip_at(path: &Path) -> io::Result<()> {
    if skipped_at(path) {
        return Ok(());
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing preferences folder"))?;
    fs::create_dir_all(parent)?;
    tempfile::NamedTempFile::new_in(parent)?
        .persist_noclobber(path)
        .map(|_| ())
        .or_else(|err| {
            if skipped_at(path) {
                Ok(())
            } else {
                Err(err.error)
            }
        })
}

pub(crate) fn intro_skipped() -> bool {
    skip_marker().is_some_and(|path| skipped_at(&path))
}

fn skip(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    this.intro_skipped = true;
    if !skip_marker().is_some_and(|path| skip_at(&path).is_ok()) {
        this.message = "Intro hidden for this session. Preferences could not be saved.".into();
    }
    window.focus(&this.focus, cx);
    cx.notify();
}

pub(super) fn open(
    this: &mut Workspace,
    view: View,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if this.quick_start.is_some()
        || this.scan_coverage_dialog.is_some()
        || this.compare_scope_dialog.is_some()
        || this.navigation_palette.is_some()
        || this.file_inspection.is_some()
        || this.add_server_open()
        || this.picker_open
        || this.categories_open
        || this.largest_file_menu.is_some()
        || this.file_location_menu_open
    {
        return;
    }
    #[cfg(target_os = "linux")]
    if this.overview_trash.open() || this.overview_delete.open() {
        return;
    }
    this.begin_modal_motion();
    this.quick_start = Some(QuickStart {
        view,
        return_focus: window.focused(cx),
        scroll: ScrollHandle::new(),
    });
    window.focus(&this.quick_start_close_focus, cx);
    cx.notify();
}

pub(super) fn close(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if let Some(state) = this.quick_start.take() {
        window.focus(state.return_focus.as_ref().unwrap_or(&this.focus), cx);
        cx.notify();
    }
}

pub(super) fn cycle_focus(
    this: &Workspace,
    backwards: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let controls = [
        &this.quick_start_switch_focus,
        &this.quick_start_close_focus,
        &this.quick_start_scan_focus,
    ];
    let current = controls
        .iter()
        .position(|focus| focus.is_focused(window))
        .unwrap_or(1);
    let next = if backwards {
        (current + controls.len() - 1) % controls.len()
    } else {
        (current + 1) % controls.len()
    };
    window.focus(controls[next], cx);
}

pub(super) fn scroll(this: &Workspace, down: bool, cx: &mut Context<Workspace>) {
    let Some(state) = &this.quick_start else {
        return;
    };
    let handle = &state.scroll;
    let step = (handle.bounds().size.height - px(32.)).max(px(32.));
    let offset = handle.offset().y + if down { -step } else { step };
    handle.set_offset(point(px(0.), offset.clamp(-handle.max_offset().y, px(0.))));
    cx.notify();
}

fn switch(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if let Some(state) = &mut this.quick_start {
        state.view = state.view.alternate();
        state.scroll.set_offset(gpui::Point::default());
        window.focus(&this.quick_start_switch_focus, cx);
        cx.notify();
    }
}

fn control(
    id: &'static str,
    title: &'static str,
    focus: Option<&FocusHandle>,
    p: Palette,
    handler: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    div()
        .id(id)
        .when_some(focus, |button, focus| button.track_focus(focus))
        .role(Role::Button)
        .aria_label(title)
        .tab_index(0)
        .border_1()
        .border_color(rgb(p.border))
        .focus_visible(move |el| el.border_color(rgb(p.focus)))
        .rounded(px(7.))
        .px_3()
        .py_2()
        .cursor_pointer()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(p.text))
        .bg(rgb(p.active))
        .hover(|el| el.opacity(0.8))
        .on_click(cx.listener(move |this, _, window, cx| handler(this, window, cx)))
        .child(title)
}

pub(super) fn help_button(
    group: &super::tooltip_group::TooltipGroup,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let button = div()
        .id("workspace-help")
        .role(Role::Button)
        .aria_label("Open offline help (F1)")
        .tab_index(0)
        .h(px(26.))
        .flex()
        .items_center()
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |el| el.border_color(rgb(p.focus)))
        .hover(move |el| el.text_color(rgb(p.text)))
        .text_color(rgb(p.muted))
        .text_size(px(12.))
        .rounded(px(5.))
        .px_2()
        .cursor_pointer()
        .on_click(cx.listener(|this, _, window, cx| open(this, View::Guide, window, cx)))
        .aria_description("Open the offline guide without scanning files.")
        .child("Help");
    group.tip(button, "Open help (F1)", p)
}

pub(super) fn welcome(p: Palette, cx: &Context<Workspace>) -> impl IntoElement {
    panel(p)
        .p_5()
        .gap_3()
        .child(caption("GET STARTED", p))
        .child(heading("See what’s taking up space", p))
        .child(label(
            "Scan a folder to see what uses your storage. Pira reads file names and sizes without changing files. Try an example first if you prefer.",
            p.muted,
        ))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(action("intro-scan", "Scan folder", p, true, |this, _, _, cx| this.choose(cx), cx))
                .child(control(
                    "intro-sample",
                    "Try sample",
                    None,
                    p,
                    |this, window, cx| open(this, View::Sample, window, cx),
                    cx,
                ))
                .child(control("intro-skip", "Skip intro", None, p, skip, cx)),
        )
}

fn guide(p: Palette) -> impl IntoElement {
    let modifier = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl+"
    };
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(label(
            format!("{modifier}K  Go to a section    ·    {modifier}F  Find indexed files    ·    PgUp/PgDn  Scroll    ·    Esc  Close"),
            p.muted,
        ))
        .children(GUIDE.into_iter().map(|(title, description)| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pt_2()
                .border_t_1()
                .border_color(rgb(p.border))
                .child(label(title, p.text).font_weight(FontWeight::SEMIBOLD))
                .child(label(description, p.muted).whitespace_normal())
        }))
}

fn sample(p: Palette) -> impl IntoElement {
    let total: u32 = SAMPLE.iter().map(|(_, size)| size).sum();
    let shades = [p.text, p.muted, p.dim];
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(label("Example only. No files were read or changed.", p.muted))
        .child(label(format!("{total} MiB  ·  File sizes"), p.text)
            .text_size(px(25.))
            .font_weight(FontWeight::SEMIBOLD))
        .child(
            div().flex().h(px(12.)).w_full().rounded(px(4.)).overflow_hidden().children(
                SAMPLE.into_iter().zip(shades).map(|((_, size), ink)| {
                    div().h_full().w(relative(size as f32 / total as f32)).bg(rgb(ink))
                }),
            ),
        )
        .child(
            div().flex().flex_col().gap_2().children(
                SAMPLE.into_iter().zip(shades).map(|((title, size), ink)| {
                    div().flex().items_center().gap_2()
                        .child(div().size(px(8.)).rounded_full().bg(rgb(ink)))
                        .child(div().flex_1().child(label(title, p.text)))
                        .child(label(format!("{size} MiB"), p.muted))
                }),
            ),
        )
        .child(label("File sizes (logical size) describe the contents. Actual disk space and the space deletion could free may differ. Scan a folder to see your own report.", p.dim))
}

pub(super) fn dialog(
    this: &Workspace,
    state: &QuickStart,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let is_sample = state.view == View::Sample;
    let title = if is_sample {
        "Sample storage report"
    } else {
        "Using Pira"
    };
    let overlay = div()
        .id("quick-start-layer")
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgb(0).alpha(if this.dark { 0.63 } else { 0.40 }))
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .child(
            panel(p)
                .id("quick-start-dialog")
                .role(Role::Dialog)
                .aria_label(title)
                .w_full()
                .max_w(px(570.))
                .max_h_full()
                .gap_3()
                .shadow_lg()
                .child(caption(
                    if is_sample {
                        "EXAMPLE DATA"
                    } else {
                        "OFFLINE HELP"
                    },
                    p,
                ))
                .child(heading(title, p))
                .child(
                    div()
                        .id("quick-start-scroll")
                        .track_scroll(&state.scroll)
                        .min_h_0()
                        .overflow_y_scroll()
                        .when(is_sample, |body| body.child(sample(p)))
                        .when(!is_sample, |body| body.child(guide(p))),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .flex_wrap()
                        .gap_2()
                        .justify_end()
                        .child(control(
                            "quick-start-switch",
                            if is_sample {
                                "Open guide"
                            } else {
                                "Try sample"
                            },
                            Some(&this.quick_start_switch_focus),
                            p,
                            switch,
                            cx,
                        ))
                        .child(control(
                            "quick-start-close",
                            "Close",
                            Some(&this.quick_start_close_focus),
                            p,
                            close,
                            cx,
                        ))
                        .child(control(
                            "quick-start-scan",
                            "Scan folder",
                            Some(&this.quick_start_scan_focus),
                            p,
                            |this, window, cx| {
                                close(this, window, cx);
                                this.choose(cx);
                            },
                            cx,
                        )),
                ),
        );
    super::motion::modal(overlay, "quick-start-enter", this, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_skip_stays_saved_without_replacing_data() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config/skip-intro");
        assert!(!skipped_at(&path));
        skip_at(&path).unwrap();
        assert!(skipped_at(&path));
        assert_eq!(path.metadata().unwrap().len(), 0);
        fs::write(&path, b"retain").unwrap();
        skip_at(&path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"retain");
        let directory = temp.path().join("occupied");
        fs::create_dir(&directory).unwrap();
        assert!(!skipped_at(&directory));
        assert!(skip_at(&directory).is_err());
        assert!(directory.is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn skip_never_follows_a_link() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("target");
        let mark = temp.path().join("skip-intro");
        fs::write(&target, b"untouched").unwrap();
        std::os::unix::fs::symlink(&target, &mark).unwrap();
        assert!(!skipped_at(&mark));
        assert!(skip_at(&mark).is_err());
        assert!(mark.symlink_metadata().unwrap().is_symlink());
        assert_eq!(fs::read(&target).unwrap(), b"untouched");
    }
}
