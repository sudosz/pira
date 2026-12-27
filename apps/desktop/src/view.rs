#[cfg(target_os = "linux")]
pub(crate) mod app_inventory;
#[cfg(windows)]
#[path = "view/windows_app_inventory.rs"]
pub(crate) mod app_inventory;
#[cfg(target_os = "macos")]
#[path = "view/macos_app_inventory.rs"]
pub(crate) mod app_inventory;
mod appearance_controls;
mod backup_retention;
mod cleanup_panel;
pub(crate) mod compare_scope;
#[cfg(target_os = "linux")]
mod duplicate_panel;
mod file_location_menu;
pub(crate) mod file_properties;
pub(crate) mod files_interactions;
mod health_capacity;
#[cfg(target_os = "linux")]
pub(crate) mod live_browse;
#[cfg(target_os = "macos")]
pub(crate) mod macos_health;
mod motion;
pub(crate) mod navigation_palette;
mod operation_progress;
#[cfg(target_os = "linux")]
pub(crate) mod overview_delete;
pub(crate) mod overview_files;
#[cfg(target_os = "linux")]
pub(crate) mod overview_trash;
#[cfg(target_os = "linux")]
pub(crate) mod package_inventory;
pub(crate) mod quick_start;
mod remote_panel;
mod scan_activity;
mod sidebar_icon;
mod size_distribution;
#[cfg(target_os = "linux")]
mod smart_panel;
mod snapshot_browser;
mod start_routes;
mod storage_purpose;
pub(crate) mod tooltip_group;
pub(crate) mod transfer_window;
#[cfg(windows)]
pub(crate) mod windows_health;

use crate::{
    file_filter::CATEGORIES,
    folders::FolderStep,
    table_order::{self, CompareColumn, Direction, FileColumn, TableOrder},
    typography,
    workspace::{Page, Workspace, catalog_clipboard_path},
};
use gpui::{
    AnimationExt, App, ClipboardItem, Context, Div, Focusable, FontWeight, KeyBinding, Role,
    Window, div, prelude::*, px, relative, rgb, svg, transparent_black, uniform_list,
};
use pira_core::{
    classify::Category,
    human_bytes,
    scan::{Entry, Scan},
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
};

gpui::actions!(
    pira,
    [
        NextControl,
        PreviousControl,
        CloseFileDetails,
        FocusFileSearch,
        ActivateTableSort,
        ActivateCompareFilter,
        GoToParentFolder,
        GoBackInFiles,
        GoForwardInFiles,
        GoToParentChart,
        CloseCategoryChooser,
        ToggleNavigationPalette,
        PreviousNavigationResult,
        NextNavigationResult,
        OpenNavigationResult,
        CloseNavigationPalette,
        OpenWorkspaceHelp,
        CloseWorkspaceHelp,
        WorkspaceHelpPageUp,
        WorkspaceHelpPageDown
    ]
);

pub fn bind(cx: &mut App) {
    let find = if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    };
    let parent = if cfg!(target_os = "macos") {
        "cmd-up"
    } else {
        "alt-up"
    };
    let (back, forward) = if cfg!(target_os = "macos") {
        ("cmd-[", "cmd-]")
    } else {
        ("alt-left", "alt-right")
    };
    let browsing = Some("(PiraFiles || PiraLiveFiles) && !CategoryChooser && !FileDetails");
    let go_to = if cfg!(target_os = "macos") {
        "cmd-k"
    } else {
        "ctrl-k"
    };
    cx.bind_keys([
        KeyBinding::new(go_to, ToggleNavigationPalette, Some("Pira && !QuickStart")),
        KeyBinding::new("f1", OpenWorkspaceHelp, Some("Pira")),
        KeyBinding::new("escape", CloseWorkspaceHelp, Some("QuickStart")),
        KeyBinding::new("pageup", WorkspaceHelpPageUp, Some("QuickStart")),
        KeyBinding::new("pagedown", WorkspaceHelpPageDown, Some("QuickStart")),
        KeyBinding::new("up", PreviousNavigationResult, Some("NavigationPalette")),
        KeyBinding::new("down", NextNavigationResult, Some("NavigationPalette")),
        KeyBinding::new("enter", OpenNavigationResult, Some("NavigationPalette")),
        KeyBinding::new("escape", CloseNavigationPalette, Some("NavigationPalette")),
        KeyBinding::new(
            find,
            FocusFileSearch,
            Some("PiraFiles && !CategoryChooser && !FileDetails"),
        ),
        KeyBinding::new(find, FocusFileSearch, Some("PiraLiveFiles && !FileDetails")),
        KeyBinding::new(back, GoBackInFiles, browsing),
        KeyBinding::new(forward, GoForwardInFiles, browsing),
        KeyBinding::new(parent, GoToParentFolder, browsing),
        KeyBinding::new(parent, GoToParentChart, Some("PiraOverview")),
        KeyBinding::new("escape", CloseCategoryChooser, Some("CategoryChooser")),
        KeyBinding::new("enter", ActivateTableSort, Some("PiraSortHeader")),
        KeyBinding::new("space", ActivateTableSort, Some("PiraSortHeader")),
        KeyBinding::new("enter", ActivateCompareFilter, Some("PiraCompareFilter")),
        KeyBinding::new("space", ActivateCompareFilter, Some("PiraCompareFilter")),
        KeyBinding::new("tab", NextControl, Some("Pira")),
        KeyBinding::new("shift-tab", PreviousControl, Some("Pira")),
        KeyBinding::new("escape", CloseFileDetails, Some("Pira && FileDetails")),
    ]);
}

#[derive(Clone, Copy)]
struct Palette {
    bg: u32,
    side: u32,
    panel: u32,
    border: u32,
    text: u32,
    muted: u32,
    dim: u32,
    active: u32,
    button: u32,
    button_text: u32,
    focus: u32,
}
impl Palette {
    fn new(dark: bool) -> Self {
        if dark {
            Self {
                bg: 0x111110,
                side: 0x171716,
                panel: 0x1b1b19,
                border: 0x343431,
                text: 0xf2f2f2,
                muted: 0xb0b0b0,
                dim: 0x969696,
                active: 0x2a2a2a,
                button: 0xe8e8e8,
                button_text: 0x151515,
                focus: 0xa8a8a0,
            }
        } else {
            Self {
                bg: 0xf1f0ec,
                side: 0xe9e8e3,
                panel: 0xfaf9f6,
                border: 0xd7d6cf,
                text: 0x191919,
                muted: 0x565656,
                dim: 0x646464,
                active: 0xe3e3df,
                button: 0x222222,
                button_text: 0xf7f6f2,
                focus: 0x575754,
            }
        }
    }
}
fn label(text: impl Into<gpui::SharedString>, color: u32) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(rgb(color))
        .child(text.into())
}

fn caption(text: &'static str, p: Palette) -> Div {
    div()
        .text_size(px(11.))
        .line_height(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(p.muted))
        .child(text)
}

// Titles may translate a few pixels; a dialog may fade with zero offset.
// Controls, table rows and scroll hitboxes stay fixed. User and OS reduced
// motion both bypass the animator.
fn reveal(
    element: Div,
    id: (&'static str, u64),
    enabled: bool,
    duration_ms: u64,
    offset_px: f32,
) -> gpui::AnyElement {
    if !enabled {
        return element.into_any_element();
    }
    element
        .with_animation(
            id,
            motion::transition_for(duration_ms),
            move |element, progress| {
                element
                    .relative()
                    .top(px(offset_px * (1.0 - progress)))
                    .opacity(motion::entry_opacity(progress))
            },
        )
        .into_any_element()
}
fn panel(p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.border))
        .rounded(px(11.))
}
/// A bounded, nested list receives the wheel first; stop the bubble here
/// so the surrounding page cannot scroll on the same event. Short lists
/// do not trap scrolling when there is nothing inside them to scroll.
fn nested_list_viewport(overflowing: bool) -> Div {
    div().flex().when(overflowing, |region| {
        region.on_scroll(|_, _, cx| cx.stop_propagation())
    })
}

fn heading(text: impl Into<gpui::SharedString>, p: Palette) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(17.))
        .line_height(px(23.))
        .text_color(rgb(p.text))
        .child(text.into())
}
fn action(
    id: impl Into<gpui::ElementId>,
    text: &'static str,
    p: Palette,
    primary: bool,
    handler: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    named_action(id, text, text, p, primary, handler, cx)
}
fn named_action(
    id: impl Into<gpui::ElementId>,
    text: &'static str,
    accessible_name: impl Into<gpui::SharedString>,
    p: Palette,
    primary: bool,
    handler: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &Context<Workspace>,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(accessible_name.into())
        .tab_index(0)
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |style| style.border_color(rgb(p.focus)))
        .cursor_pointer()
        .rounded(px(7.))
        .px_4()
        .py_2()
        .text_size(px(13.))
        .font_weight(if primary {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .bg(rgb(if primary { p.button } else { p.active }))
        .text_color(rgb(if primary { p.button_text } else { p.text }))
        .hover(|s| s.opacity(0.88))
        .active(|s| s.opacity(0.72))
        .on_click(cx.listener(handler))
        .child(text)
}
fn metric(name: &str, value: String, detail: String, p: Palette) -> Div {
    panel(p)
        .flex_1()
        .min_w_0()
        .child(label(name.to_owned(), p.muted))
        .child(
            div()
                .text_size(px(32.))
                .line_height(px(38.))
                .font(typography::mono())
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(typography::tabular())
                .child(value),
        )
        .child(label(detail, p.dim))
}
fn empty(message: &str, p: Palette) -> Div {
    panel(p)
        .min_h(px(130.))
        .justify_center()
        .items_center()
        .child(label(message.to_owned(), p.muted))
}
struct FullPathTip {
    value: String,
    palette: Palette,
}

impl Render for FullPathTip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        // GPUI measures tooltips at their smallest intrinsic size. A maximum
        // width alone doesn't give long unbroken paths a wrapping constraint.
        let width = (window.viewport_size().width - px(24.)).min(px(360.));
        div()
            .when(self.value.chars().take(33).count() > 32, |tip| tip.w(width))
            .px_2()
            .py_1()
            .border_1()
            .border_color(rgb(palette.border))
            .rounded(px(7.))
            .bg(rgb(palette.side))
            .child(
                label(self.value.clone(), palette.text)
                    .when(self.value.contains('\u{2066}'), |text| {
                        text.font(typography::mono())
                    })
                    .whitespace_normal(),
            )
    }
}

// Keep a familiar extension visible when long or mixed-script names need
// ellipsis. The original path still drives all actions/accessibility labels.
fn path_text(path: &Path, folder: bool, p: Palette) -> Div {
    let full = typography::path_label(path);
    let text = div()
        .font(typography::mono())
        .text_color(rgb(p.text))
        .min_w_0();
    if !folder && let Some((prefix, extension)) = typography::split_extension(path) {
        text.flex()
            .items_baseline()
            .overflow_hidden()
            .child(div().min_w_0().flex_shrink_1().truncate().child(prefix))
            .child(div().flex_none().child(extension))
    } else {
        text.truncate().child(full)
    }
}

fn path_cell(path: &Path, p: Palette) -> impl IntoElement {
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    let item = hash.finish() as usize;
    let full = typography::path_label(path);
    let tip = full.clone();
    div()
        .id(("path-cell", item))
        .flex_1()
        .min_w_0()
        .text_size(px(14.))
        .line_height(px(21.))
        .font(typography::mono())
        .font_weight(FontWeight::MEDIUM)
        .truncate()
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: tip.clone(),
                palette: p,
            })
            .into()
        })
        .child(full)
}

fn file_row(path: &Path, kind: String, bytes: u64, p: Palette) -> Div {
    file_row_with_name(path_cell(path, p), kind, bytes, p)
}

fn explorer_name_cell(path: &Path, folder: bool, p: Palette) -> impl IntoElement {
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    let item = hash.finish() as usize;
    let full = typography::path_label(path);
    let name = path.file_name().map(Path::new).unwrap_or(path);
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    div()
        .id(("explorer-name", item))
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .child(if folder {
            sidebar_icon::icon(Page::Files, p.muted).into_any_element()
        } else {
            sidebar_icon::document(p.dim).into_any_element()
        })
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: full.clone(),
                palette: p,
            })
            .into()
        })
        .child(
            // Reserve the filename's natural width before the supplementary
            // parent. A compact selection rail must not hide a short basename
            // just to retain a decorative fragment of its parent directory.
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    path_text(name, folder, p)
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .flex_none()
                        .max_w_full(),
                )
                .when_some(parent, |cell, path| {
                    cell.child(
                        label(typography::path_label(path), p.dim)
                            .font(typography::mono())
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                }),
        )
}

const CATEGORY_COLUMN_WIDTH: f32 = 132.;

fn file_row_with_name(name: impl IntoElement, kind: String, bytes: u64, p: Palette) -> Div {
    file_row_with_name_width(name, kind, bytes, (CATEGORY_COLUMN_WIDTH, 104., 12.), p)
}

fn file_row_with_name_width(
    name: impl IntoElement,
    kind: String,
    bytes: u64,
    widths: (f32, f32, f32),
    p: Palette,
) -> Div {
    let (category_width, size_width, gap) = widths;
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(gap))
        .h(px(38.))
        .border_b_1()
        .border_color(rgb(p.border))
        .child(name)
        .child(
            div()
                .w(px(category_width))
                .flex_none()
                .text_size(px(12.))
                .text_color(rgb(p.dim))
                .truncate()
                .child(kind),
        )
        .child(
            div()
                .w(px(size_width))
                .flex_none()
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_right()
                .font(typography::mono())
                .font_features(typography::tabular())
                .child(human_bytes(bytes)),
        )
}
fn file_details_button(
    entry: &Entry,
    selected: bool,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let mut hash = DefaultHasher::new();
    entry.path.hash(&mut hash);
    let id = hash.finish() as usize;
    let entry = entry.clone();
    div()
        .id(("file-details", id))
        .role(gpui::Role::Button)
        .aria_label("File properties")
        .tab_index(0)
        .w(px(32.))
        .h(px(30.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(transparent_black())
        .rounded(px(6.))
        .cursor_pointer()
        .text_color(rgb(p.text))
        .text_size(px(14.))
        .font_weight(FontWeight::BOLD)
        .when(selected, |b| b.bg(rgb(p.active)))
        .hover(move |s| s.bg(rgb(p.active)).border_color(rgb(p.border)))
        .focus_visible(move |s| s.border_color(rgb(p.focus)))
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: "File properties".into(),
                palette: p,
            })
            .into()
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            file_properties::open(this, entry.clone(), window.focused(cx), window, cx);
        }))
        .child(
            div()
                .size(px(15.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(p.muted))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .child("i"),
        )
}

fn table_header(p: Palette) -> Div {
    div()
        .flex()
        .gap_3()
        .pb_2()
        .border_b_1()
        .border_color(rgb(p.border))
        .child(div().flex_1().min_w_0().child(label("NAME / PATH", p.dim)))
        .child(
            div()
                .w(px(CATEGORY_COLUMN_WIDTH))
                .flex_none()
                .child(label("CATEGORY", p.dim)),
        )
        .child(
            div()
                .w(px(104.))
                .flex_none()
                .text_right()
                .child(label("LOGICAL SIZE", p.dim)),
        )
}

fn indexed_modified(secs: Option<u64>) -> String {
    secs.and_then(|value| i64::try_from(value).ok())
        .and_then(|value| time::OffsetDateTime::from_unix_timestamp(value).ok())
        .map_or_else(
            || "Unavailable".into(),
            |value| {
                format!(
                    "{} {:02}:{:02} UTC",
                    value.date(),
                    value.hour(),
                    value.minute()
                )
            },
        )
}

fn indexed_modified_cell(
    id: impl Into<gpui::ElementId>,
    secs: Option<u64>,
    width: f32,
    p: Palette,
) -> impl IntoElement {
    let full = indexed_modified(secs);
    let short = if full == "Unavailable" {
        "—".to_owned()
    } else {
        full.split_whitespace().next().unwrap_or("—").to_owned()
    };
    div()
        .id(id)
        .role(gpui::Role::Group)
        .aria_label(format!("Indexed modified time: {full}"))
        .w(px(width))
        .flex_none()
        .min_w_0()
        .text_size(px(12.))
        .text_color(rgb(p.muted))
        .font(typography::mono())
        .font_features(typography::tabular())
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: full.clone(),
                palette: p,
            })
            .into()
        })
        .child(label(short, p.muted).text_size(px(12.)).truncate())
}

fn category_chip(
    category: Option<Category>,
    active: bool,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let name = category.map_or("All categories", table_order::category_label);
    div()
        .id(name)
        .role(gpui::Role::Button)
        .aria_label(name)
        .aria_toggled(if active {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .tab_index(0)
        .px_2()
        .py_1()
        .rounded(px(5.))
        .text_size(px(12.))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(rgb(p.text))
        .border_1()
        .border_color(rgb(if active { p.focus } else { p.border }))
        .when(active, |d| d.bg(rgb(p.active)))
        .focus_visible(move |s| s.border_color(rgb(p.focus)))
        .hover(move |s| s.bg(rgb(p.active)))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, window, cx| {
            this.file_category = category;
            this.categories_open = false;
            this.filter_files(cx);
            window.focus(&this.category_focus, cx);
        }))
        .child(if active {
            format!("{name} · Selected")
        } else {
            name.to_owned()
        })
}

// Keep the breadcrumb and its adjacent commands on one control grid.
// Different fills convey state and emphasis, not different geometry.
fn chart_control() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .min_w_0()
        .h(px(36.))
        .px_3()
        .rounded(px(7.))
        .border_1()
        .border_color(transparent_black())
        .text_size(px(13.))
        .line_height(px(19.))
}

fn chart_button(
    id: impl Into<gpui::ElementId>,
    p: Palette,
    handler: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &Context<Workspace>,
) -> gpui::Stateful<Div> {
    chart_control()
        .id(id)
        .role(gpui::Role::Button)
        .tab_index(0)
        .cursor_pointer()
        .focus_visible(move |style| style.border_color(rgb(p.focus)))
        .on_click(cx.listener(handler))
}

fn chart_crumb(item: impl IntoElement, separator: Option<&'static str>, p: Palette) -> Div {
    // Wrap the whole crumb, so a divider is never stranded at the end of a row.
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .when_some(separator, |piece, text| piece.child(label(text, p.dim)))
        .child(item)
}

fn chart_breadcrumbs(
    root_path: &Path,
    this: &Workspace,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    use crate::folder_rings::{chart_ancestors, drill_into, drill_up, open_in_files};
    let scope = this.ring_navigation.scope();
    let at_root = scope.as_os_str().is_empty();
    let (ancestors, omitted) = chart_ancestors(scope);
    let mut trail = div()
        .id("chart-trail")
        .role(gpui::Role::Navigation)
        .aria_label("Chart folder breadcrumb")
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2();
    for (position, path) in ancestors.into_iter().enumerate() {
        let separator = match position {
            0 => None,
            1 if omitted => Some("…"),
            _ => Some("›"),
        };
        let title = path.file_name().map_or_else(
            || "Chart root".to_owned(),
            |name| typography::path_label(Path::new(name)),
        );
        let full_path = typography::path_label(&root_path.join(&path));
        let aria = format!("Show chart for {full_path}");
        let crumb = chart_button(
            ("chart-ancestor", position),
            p,
            move |this, _, window, cx| drill_into(this, &path, window, cx),
            cx,
        )
        .aria_label(aria)
        .max_w(px(160.))
        .hover(move |style| style.bg(rgb(p.active)))
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: full_path.clone(),
                palette: p,
            })
            .into()
        })
        .child(label(title, p.muted).min_w_0().truncate());
        trail = trail.child(chart_crumb(crumb, separator, p));
    }

    let title = if at_root {
        "Chart root".to_owned()
    } else {
        typography::path_label(Path::new(scope.file_name().unwrap_or(scope.as_os_str())))
    };
    let current = if at_root {
        typography::path_label(root_path)
    } else {
        typography::path_label(&root_path.join(scope))
    };
    let crumb = chart_control()
        .id("chart-current")
        .role(gpui::Role::Group)
        .aria_label(format!("Current chart folder: {current}"))
        .max_w(px(215.))
        .bg(rgb(p.active))
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: current.clone(),
                palette: p,
            })
            .into()
        })
        .child(
            label(title, p.text)
                .min_w_0()
                .font_weight(FontWeight::SEMIBOLD)
                .truncate(),
        );
    let target = scope.to_owned();
    trail
        .child(chart_crumb(crumb, (!at_root).then_some("›"), p))
        .when(!at_root, |row| {
            row.child(
                chart_button(
                    "chart-up",
                    p,
                    |this, _, window, cx| drill_up(this, window, cx),
                    cx,
                )
                .border_color(rgb(p.border))
                .hover(move |style| style.bg(rgb(p.active)))
                .child(label("Chart Up", p.text)),
            )
        })
        .child(
            chart_button(
                "chart-view-files",
                p,
                move |this, _, window, cx| open_in_files(this, &target, window, cx),
                cx,
            )
            .bg(rgb(p.button))
            .hover(|style| style.opacity(0.88))
            .active(|style| style.opacity(0.72))
            .child(label("View files here", p.button_text).font_weight(FontWeight::SEMIBOLD)),
        )
        .child(file_properties::folder_button(this, scope, p, cx))
}

// The chart deliberately summarizes small/zero-byte branches. Keep those
// folders reachable via a bounded set of ordinary keyboard-focusable rows.
fn chart_folder_list(
    root_path: &Path,
    root: &crate::folders::Folder,
    folders: &crate::folders::Folders,
    this: &Workspace,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    use crate::folder_rings::drill_into;
    let nav = &this.ring_navigation;
    let count = root.children.len();
    let scan_total = this.scan.as_ref().map_or(0, |scan| scan.logical_bytes);
    let mut section = div()
        .flex()
        .flex_col()
        .gap_2()
        .border_t_1()
        .border_color(rgb(p.border))
        .pt_2()
        .child(
            div().flex().justify_start().child(
                chart_button(
                    "chart-all-folders",
                    p,
                    |this, _, _, cx| {
                        let nav = &mut this.ring_navigation;
                        nav.folder_list_open = !nav.folder_list_open;
                        cx.notify();
                    },
                    cx,
                )
                .aria_expanded(nav.folder_list_open)
                .aria_label(if nav.folder_list_open {
                    "Hide indexed subfolders"
                } else {
                    "Browse all indexed subfolders"
                })
                .hover(move |style| style.bg(rgb(p.active)))
                .child(label(
                    if nav.folder_list_open {
                        format!("▾  All indexed subfolders ({count})")
                    } else {
                        format!("▸  All indexed subfolders ({count})")
                    },
                    p.text,
                )),
            ),
        );
    if !nav.folder_list_open {
        return section;
    }
    let (page, pages, range) = crate::folders::chart_folder_page(count, nav.folder_list_page);
    let first = range.start;
    for index in range {
        let path = &root.children[index];
        let Some(folder) = folders.get(path) else {
            continue;
        };
        let title = typography::path_label(path.file_name().map(Path::new).unwrap_or(path));
        let full_path = typography::path_label(&root_path.join(path));
        let size = human_bytes(folder.total.bytes);
        let share = crate::folders::indexed_share(folder.total.bytes, scan_total);
        let target = path.clone();
        section = section.child(
            chart_button(
                ("chart-list-folder", index),
                p,
                move |this, _, window, cx| {
                    drill_into(this, &target, window, cx);
                },
                cx,
            )
            .w_full()
            .when(index == first, |row| {
                row.track_focus(&nav.folder_list_first)
            })
            .aria_label(format!(
                "Open chart for {full_path}; {size} indexed; {share} of indexed scan"
            ))
            .hover(move |style| style.bg(rgb(p.active)))
            .tooltip(move |_, cx| {
                cx.new(|_| FullPathTip {
                    value: full_path.clone(),
                    palette: p,
                })
                .into()
            })
            .child(label(title, p.text).truncate().flex_1().min_w_0())
            .child(label(format!("{size}  ·  {share}"), p.muted).flex_none()),
        );
    }
    if pages > 1 {
        section = section.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .when(page > 0, |row| {
                    row.child(
                        chart_button(
                            "chart-list-prev",
                            p,
                            move |this, _, window, cx| {
                                this.ring_navigation.folder_list_page = page - 1;
                                window.focus(&this.ring_navigation.folder_list_first, cx);
                                cx.notify();
                            },
                            cx,
                        )
                        .child(label("Previous", p.text)),
                    )
                })
                .child(label(format!("Page {} of {pages}", page + 1), p.muted))
                .when(page + 1 < pages, |row| {
                    row.child(
                        chart_button(
                            "chart-list-next",
                            p,
                            move |this, _, window, cx| {
                                this.ring_navigation.folder_list_page = page + 1;
                                window.focus(&this.ring_navigation.folder_list_first, cx);
                                cx.notify();
                            },
                            cx,
                        )
                        .child(label("Next", p.text)),
                    )
                }),
        );
    }
    section
}

fn folder_treemap(
    root_path: &Path,
    root: &crate::folders::Folder,
    this: &Workspace,
    p: Palette,
    shades: [u32; 6],
    cx: &Context<Workspace>,
) -> impl IntoElement {
    use crate::treemap::{Kind, tiles};
    let scope = this.ring_navigation.scope();
    let mut chart = div()
        .id("folder-treemap")
        .role(gpui::Role::Group)
        .aria_label("Indexed folder treemap")
        .track_focus(&this.ring_navigation.focus)
        .relative()
        .h(px(224.))
        .w_full();
    for (i, tile) in tiles(root).into_iter().enumerate() {
        let (title, full_path, target, color) = match tile.kind {
            Kind::Folder(path, rank) => (
                typography::path_label(Path::new(path.file_name().unwrap_or(path.as_os_str()))),
                root_path.join(&path),
                Some(path),
                shades[rank % shades.len()],
            ),
            Kind::Direct => (
                "Files directly here".into(),
                root_path.join(scope),
                None,
                p.dim,
            ),
            Kind::Other => (
                "Other folders".into(),
                root_path.join(scope),
                None,
                p.border,
            ),
        };
        let share = 100. * tile.bytes as f64 / root.total.bytes.max(1) as f64;
        let size = human_bytes(tile.bytes);
        let fraction = if share < 0.1 {
            "<0.1%".into()
        } else {
            format!("{share:.1}%")
        };
        let detail = format!(
            "{title} · {size} · {fraction}\n{}",
            typography::path_label(&full_path)
        );
        let contrast =
            if ((color >> 16) & 255) * 3 + ((color >> 8) & 255) * 6 + (color & 255) > 1400 {
                0x141619
            } else {
                0xf6f7f8
            };
        let slot = div()
            .absolute()
            .left(relative(tile.rect.x))
            .top(relative(tile.rect.y))
            .w(relative(tile.rect.w))
            .h(relative(tile.rect.h))
            .p(px(1.));
        let tile_body = div()
            .id(("treemap-tile", i))
            .size_full()
            .rounded(px(7.))
            .overflow_hidden()
            .bg(rgb(color))
            .border_1()
            .border_color(transparent_black())
            .aria_label(detail.clone())
            .tooltip(move |_, cx| {
                cx.new(|_| FullPathTip {
                    value: detail.clone(),
                    palette: p,
                })
                .into()
            })
            .when(tile.rect.w >= 0.22 && tile.rect.h >= 0.19, |body| {
                body.px_2()
                    .py_1()
                    .child(
                        label(title, contrast)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                    )
                    .when(tile.rect.h >= 0.26, |body| {
                        body.child(label(size, contrast))
                    })
            });
        chart = if let Some(path) = target {
            let keyboard_path = path.clone();
            chart.child(
                slot.child(
                    tile_body
                        .role(gpui::Role::Button)
                        .tab_index(0)
                        .cursor_pointer()
                        .focus_visible(move |style| style.border_color(rgb(p.focus)))
                        .hover(|style| style.opacity(0.88))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            crate::folder_rings::drill_into(this, &path, window, cx)
                        }))
                        .on_key_down(cx.listener(
                            move |this, event: &gpui::KeyDownEvent, window, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    cx.stop_propagation();
                                    crate::folder_rings::drill_into(
                                        this,
                                        &keyboard_path,
                                        window,
                                        cx,
                                    );
                                }
                            },
                        )),
                ),
            )
        } else {
            chart.child(slot.child(tile_body))
        };
    }
    chart
}

fn folder_usage(
    root_path: &Path,
    root: &crate::folders::Folder,
    folders: &crate::folders::Folders,
    this: &Workspace,
    p: Palette,
    wide: bool,
    cx: &Context<Workspace>,
) -> Div {
    let shades = if this.dark {
        [0xd2d8df, 0xa8b8c6, 0x879fb2, 0x6e8498, 0x556977, 0x43545d]
    } else {
        [0x2b3845, 0x3e5164, 0x536c81, 0x6e879a, 0x8ca0ad, 0xa8b6c0]
    };
    let partial = this
        .scan
        .as_ref()
        .is_some_and(|scan| scan.cancelled || scan.truncated || scan.error_count > 0);
    let block = panel(p)
        .child(heading("Space by folder", p))
        .child(label(
            if partial {
                "Partial scan · only indexed bytes shown. Unindexed sizes are unknown."
            } else {
                "Indexed logical size · select a folder to explore it"
            },
            p.muted,
        ))
        .when(root.total.bytes > 0, |block| {
            let mut toggle = div().flex().gap_1();
            for (id, name, treemap) in [
                ("chart-rings-mode", "Rings", false),
                ("chart-treemap-mode", "Treemap", true),
            ] {
                let selected = this.ring_navigation.treemap == treemap;
                toggle = toggle.child(
                    chart_button(
                        id,
                        p,
                        move |this, _, _, cx| {
                            this.ring_navigation.treemap = treemap;
                            this.ring_navigation.dismiss_tip();
                            cx.notify();
                        },
                        cx,
                    )
                    .aria_label(if selected {
                        format!("{name}, selected")
                    } else {
                        name.into()
                    })
                    .when(selected, |button| button.bg(rgb(p.active)))
                    .hover(move |style| style.bg(rgb(p.active)))
                    .child(label(name, if selected { p.text } else { p.muted })),
                );
            }
            block.child(toggle)
        })
        .child(chart_breadcrumbs(root_path, this, p, cx))
        .when(
            !this.ring_navigation.scope().as_os_str().is_empty(),
            |block| {
                block.child(label(
                    format!(
                        "Indexed here and below: {} · {} {}. Other panels show the full scan.",
                        human_bytes(root.total.bytes),
                        root.total.files,
                        if root.total.files == 1 {
                            "file"
                        } else {
                            "files"
                        }
                    ),
                    p.muted,
                ))
            },
        );
    let scan_total = this.scan.as_ref().map_or(0, |scan| scan.logical_bytes);
    let listed_size = root
        .largest
        .iter()
        .fold(root.direct.bytes, |sum, (_, size)| {
            sum.saturating_add(size.bytes)
        });
    let other = root.total.bytes.saturating_sub(listed_size);
    if root.total.files == 0 {
        return block.child(label(
            "No files were indexed here. Choose another folder or rescan from Overview.",
            p.muted,
        ));
    }
    let mut list = div().flex().flex_col().flex_1().min_w_0().child(
        label("TOP FOLDERS · SHARE OF INDEXED SCAN", p.dim)
            .px_2()
            .pb_1(),
    );
    for (index, (path, size)) in root.largest.iter().enumerate() {
        let color = shades[index];
        let caption = typography::path_label(path.file_name().map(Path::new).unwrap_or(path));
        let target = path.clone();
        list = list.child(
            div()
                .id(("folder-usage", index))
                .role(Role::Button)
                .aria_label(format!(
                    "View files in {caption}; {} indexed; {} of indexed scan",
                    human_bytes(size.bytes),
                    crate::folders::indexed_share(size.bytes, scan_total)
                ))
                .tab_index(0)
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_2()
                .border_1()
                .border_color(transparent_black())
                .rounded(px(6.))
                .focus_visible(move |style| style.border_color(rgb(p.focus)))
                .hover(move |style| style.bg(rgb(p.active)))
                .cursor_pointer()
                .child(
                    div()
                        .size(px(9.))
                        .flex_none()
                        .rounded(px(2.))
                        .bg(rgb(color)),
                )
                .child(label(caption, p.text).flex_1().min_w_0().truncate())
                .child(label(format!("{} files", size.files), p.muted).flex_none())
                .child(
                    label(
                        format!(
                            "{}  ·  {}",
                            human_bytes(size.bytes),
                            crate::folders::indexed_share(size.bytes, scan_total)
                        ),
                        p.text,
                    )
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    crate::folder_rings::open_in_files(this, &target, window, cx);
                })),
        );
    }
    for (title, bytes, color) in [
        ("Files directly here", root.direct.bytes, p.dim),
        ("Other folders", other, p.border),
    ] {
        if bytes > 0 {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .py_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().size(px(9.)).rounded(px(2.)).bg(rgb(color)))
                            .child(label(title, p.muted)),
                    )
                    .child(label(
                        format!(
                            "{}  ·  {}",
                            human_bytes(bytes),
                            crate::folders::indexed_share(bytes, scan_total)
                        ),
                        p.muted,
                    )),
            );
        }
    }
    if root.total.bytes == 0 {
        return block.child(list).when(!root.children.is_empty(), |block| {
            block.child(chart_folder_list(root_path, root, folders, this, p, cx))
        });
    }
    let colors = crate::folder_rings::ChartColors {
        shades,
        direct: p.dim,
        other: p.border,
        dark: this.dark,
    };
    let chart = div()
        .flex_none()
        .min_w_0()
        .w(relative(if wide { 0.47 } else { 1.0 }))
        .child(if this.ring_navigation.treemap {
            folder_treemap(root_path, root, this, p, shades, cx).into_any_element()
        } else {
            crate::folder_rings::chart(root_path, root, folders, colors, this, partial, cx)
                .into_any_element()
        });
    let epoch = this.ring_navigation.epoch();
    let chart = if epoch != 0 && this.motion && !cx.reduce_motion() {
        chart
            .with_animation(("chart-scope", epoch), motion::transition(), |chart, t| {
                chart.opacity(0.82 + 0.18 * t)
            })
            .into_any_element()
    } else {
        chart.into_any_element()
    };
    block
        .child(
            div()
                .flex()
                .when_else(wide, |layout| layout.items_center(), |layout| layout.flex_col())
                .gap_4()
                .child(chart)
                .child(list),
        )
        .child(label(
            if this.ring_navigation.treemap {
                "Rectangle area shows indexed bytes in this folder. Hover for size and share, or tab to a folder and press Enter to open it."
            } else {
                "The inner ring groups this folder; outer rings show deeper folders. Hover or use arrows to inspect; click or press Enter to open a folder."
            },
            p.muted,
        ))
        .when(!root.children.is_empty(), |block| {
            block.child(chart_folder_list(root_path, root, folders, this, p, cx))
        })
}

fn saved_space_chart(recent: &crate::space_history::Recent, p: Palette) -> Div {
    use crate::space_history::{chart_samples, completeness, timestamp};
    let (max, samples) = chart_samples(&recent.newest);
    let heading_row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(heading("Saved space at a glance", p))
        .child(label(
            max.map(|bytes| format!("Scale: 0 B to {}", human_bytes(bytes)))
                .unwrap_or_else(|| "No complete total".into()),
            p.muted,
        ));
    let first = samples.first().map(|bar| bar.point.sample.sampled_unix_ns);
    let last = samples.last().map(|bar| bar.point.sample.sampled_unix_ns);
    let bars = div()
        .h(px(108.))
        .flex()
        .items_end()
        .gap_1()
        .border_b_1()
        .border_color(rgb(p.border))
        .children(samples.into_iter().enumerate().map(|(index, bar)| {
            let sample = &bar.point.sample;
            let description = if let Some(reason) = completeness(sample) {
                format!(
                    "{} · Incomplete ({reason}); no total plotted",
                    timestamp(sample.sampled_unix_ns)
                )
            } else {
                format!(
                    "{} · {} logical",
                    timestamp(sample.sampled_unix_ns),
                    human_bytes(sample.logical_bytes)
                )
            };
            div()
                .id(("history-chart-sample", index))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_end()
                .justify_center()
                .hover(move |style| style.bg(rgb(p.active)))
                .tooltip(move |_, cx| {
                    cx.new(|_| FullPathTip {
                        value: description.clone(),
                        palette: p,
                    })
                    .into()
                })
                .child(match bar.height {
                    Some(height) => div()
                        .w(relative(0.72))
                        .max_w(px(32.))
                        .h(px((height * 96.).max(2.)))
                        .rounded(px(3.))
                        .bg(rgb(p.text)),
                    None => div()
                        .w(px(5.))
                        .h(px(5.))
                        .mb_1()
                        .border_1()
                        .border_color(rgb(p.dim))
                        .rounded(px(3.)),
                })
        }));
    panel(p)
        .child(heading_row)
        .child(bars)
        .child(div().flex().flex_wrap().justify_between().gap_2()
            .when_some(first, |row, first| row.child(label(timestamp(first), p.dim)))
            .when_some(last.filter(|last| Some(*last) != first), |row, last| row.child(label(timestamp(last), p.dim))))
        .child(label("One column per saved sample, oldest first. A hollow mark is an incomplete sample, not zero. Uneven time gaps are not shown to scale.", p.muted))
}

fn space_history_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    use crate::space_history::{Location, completeness, difference, timestamp};
    let model = &this.space_history;
    let ready = !this.picker_open && !model.pending;
    #[cfg(target_os = "linux")]
    let ready = ready && model.reviewed_record().is_none();
    // History contains aggregate totals, not an index of individual files.
    let mut selectors = panel(p)
        .child(heading("Track storage over time", p).id("history-workflow-title").role(Role::Heading).aria_label("Track storage over time"))
        .child(label("Save a folder’s totals at different times to see its growth. Unlike Catalog, history does not store a list of its files.", p.muted));
    for (id, title, hint, path, button, location) in [
        (
            "history-scope",
            "1 · Folder to track",
            "The original folder whose storage totals you want to compare.",
            model.scope.as_deref(),
            "Choose sampled folder",
            Location::Scope,
        ),
        (
            "history-store",
            "2 · Save history",
            "An existing private folder for saved totals. Use one outside the tracked folder when saving a completed scan.",
            model.store.as_deref(),
            "Choose history folder",
            Location::Store,
        ),
    ] {
        let section = div()
            .flex()
            .flex_col()
            .gap_2()
            .pt_3()
            .border_t_1()
            .border_color(rgb(p.border))
            .child(
                label(title, p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .id(if matches!(location, Location::Store) {
                        "history-store-step"
                    } else {
                        "history-folder-step"
                    })
                    .role(Role::Heading)
                    .aria_label(title),
            )
            .child(label(hint, p.muted))
            .child(label(
                path.map(typography::path_label)
                    .unwrap_or_else(|| "Not selected".into()),
                p.text,
            ))
            .when(ready, |section| {
                section.child(div().flex().flex_wrap().gap_2().child(action(
                    id,
                    button,
                    p,
                    path.is_none()
                        && (matches!(location, Location::Scope) || model.scope.is_some()),
                    move |this, _, _, cx| this.choose_history_location(location, cx),
                    cx,
                )))
            });
        #[cfg(target_os = "linux")]
        let section = section.when(ready && matches!(location, Location::Scope), |section| {
            section.when_some(
                this.history_capture
                    .as_ref()
                    .filter(|capture| model.scope.as_deref() != Some(capture.root())),
                |section, capture| {
                    let shown_root = capture.root().to_owned();
                    section
                        .child(label(
                            format!(
                                "Last completed scan: {}",
                                typography::path_label(&shown_root)
                            ),
                            p.muted,
                        ))
                        .child(action(
                            "history-use-completed-scope",
                            "Use completed scan folder",
                            p,
                            false,
                            move |this, _, window, cx| {
                                if this.use_history_capture_scope(&shown_root, cx) {
                                    window.focus(&this.focus, cx);
                                }
                            },
                            cx,
                        ))
                },
            )
        });
        selectors = selectors.child(section);
    }
    if model.store.is_none() || model.scope.is_none() {
        selectors = selectors.child(label("Choose the folder, then its private history store. Read previous samples or record new ones to track changes.", p.muted));
    }
    let mut body = div().flex().flex_col().gap_4().child(selectors);

    #[cfg(target_os = "linux")]
    if let Some(notice) = model.record_notice {
        body = body.child(panel(p).child(label(notice, p.text)));
    }
    #[cfg(target_os = "linux")]
    if let Some((sample, review)) = model.reviewed_record() {
        return body.child(panel(p)
            .child(heading("Review saved sample", p))
            .child(label(format!("{} logical · {} files · {}", human_bytes(sample.logical_bytes), sample.files, timestamp(sample.sampled_unix_ns)), p.text))
            .child(label("SAMPLED FOLDER", p.dim))
            .child(label(typography::path_label(review.scope()), p.text))
            .child(label("PRIVATE STORE", p.dim))
            .child(label(typography::path_label(review.store()), p.text))
            .child(label("Write one aggregate from the existing completed scan, at its original capture time. No files are rescanned.", p.muted))
            .child(div().flex().flex_wrap().gap_2()
                .child(action("history-record-confirm", "Save storage totals", p, true, |this, _, _, cx| this.record_reviewed_history(cx), cx))
                .child(action("history-record-dismiss", "Cancel", p, false, |this, _, _, cx| this.dismiss_history_record(cx), cx))));
    }
    if model.pending {
        #[cfg(target_os = "linux")]
        let notice = model.record_busy.unwrap_or("Reading saved samples…");
        #[cfg(not(target_os = "linux"))]
        let notice = "Reading saved samples…";
        return body.child(panel(p).child(label(notice, p.muted)).child(
            operation_progress::unknown(
                "history-work-progress",
                notice,
                p,
                this.motion && !cx.reduce_motion(),
            ),
        ));
    }
    if model.store.is_some() && model.scope.is_some() {
        body = body.child(
            panel(p)
                .child(label(
                    "Reading saved totals does not scan folders or record file names.",
                    p.muted,
                ))
                .when(ready, |section| {
                    section.child(action(
                        "history-read",
                        "View history",
                        p,
                        true,
                        |this, _, _, cx| this.load_space_history(cx),
                        cx,
                    ))
                }),
        );
    }

    #[cfg(target_os = "linux")]
    if model.store.is_some() && model.scope.is_some() && ready {
        body = body.child(panel(p)
            .child(heading("Save an existing scan", p))
            .child(label("Choose a private store outside the scanned folder. Saving requires a reviewed, complete scan.", p.muted))
            .when_some(this.history_capture.as_ref(), |row, capture| {
                row.child(label(format!("Last completed scan: {}", typography::path_label(capture.root())), p.text))
                    .child(action("history-record-review", "Review last scan", p, false,
                        |this, _, _, cx| this.prepare_history_record(cx), cx))
            })
            .when(this.history_capture.is_none(), |row| row.child(label("No eligible completed scan yet.", p.text)))
            .when(this.cancel.is_none(), |row| row.child(action("history-open-overview", "Scan folder", p, false,
                |this, _, _, cx| this.scan_history_scope_in_overview(cx), cx))));
    }
    if let Some(result) = &model.result {
        body = match result {
            Err(error) => body.child(panel(p).child(heading("History could not be loaded", p)).child(label(*error, p.text))),
            Ok(recent) if recent.total == 0 => body.child(panel(p).child(heading("No saved samples", p))
                .child(label(if cfg!(target_os = "linux") { "No totals have been saved for this folder yet. Review a completed scan above to start tracking its growth." } else { "No totals have been saved for this folder yet. Record a sample with the CLI, then return here." }, p.muted))),
            Ok(recent) => body.child(saved_space_chart(recent, p)).child(panel(p)
                .child(heading("Recent samples", p))
                .child(label(format!("Showing {} of {} · newest first", recent.newest.len(), recent.total), p.muted))
                .child(label("Logical change compares neighboring complete samples with the same scope and store exclusion. An incomplete sample breaks the comparison.", p.muted))
                .children(recent.newest.iter().map(|point| {
                    let sample = &point.sample;
                    let partial = completeness(sample);
                    let cells = [
                        ("LOGICAL", human_bytes(sample.logical_bytes)),
                        ("ALLOCATED", sample.allocated_bytes.map(human_bytes).unwrap_or_else(|| "Unavailable".into())),
                        ("LOGICAL CHANGE", difference(point)),
                    ];
                    div().border_t_1().border_color(rgb(p.border)).pt_3().flex().flex_col().gap_2()
                        .child(div().flex().flex_wrap().justify_between().items_center().gap_2()
                            .child(heading(timestamp(sample.sampled_unix_ns), p))
                            .child(div().px_2().py_1().rounded(px(5.)).bg(rgb(p.active))
                                .child(label(if partial.is_some() { "INCOMPLETE" } else { "COMPLETE" }, p.text))))
                        .when_some(partial, |row, reason| row.child(label(format!("Partial totals: {reason}"), p.muted)))
                        .child(div().flex().flex_wrap().gap_3().children(cells.into_iter().map(|(title, value)| {
                            div().flex_1().min_w(px(125.)).flex().flex_col().gap_1()
                                .child(label(title, p.dim)).child(heading(value, p))
                        })))
                        .child(label(format!("{} files · {} folders · {} links skipped", sample.files, sample.directories, sample.skipped_links), p.muted))
                }))),
        };
    }
    body
}

#[cfg(target_os = "linux")]
fn organizer_action_notice(
    this: &Workspace,
    purpose: crate::organizer_actions::Purpose,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    let flow = this.file_flow(purpose);
    let mut strip = div().flex().flex_col().gap_3();
    if let Some(notice) = &flow.notice {
        let id = notice.names.id.clone();
        strip = strip.child(panel(p)
            .child(heading(notice.status, p))
            .when(notice.confirmed, |section| {
                let to = if notice.undo { notice.names.original.clone() } else { purpose.display_destination(&notice.names.proposed) };
                section.child(label(format!("Current path: {}", typography::path_label(Path::new(&to))), p.text))
            })
            .when(!notice.confirmed, |section| section.child(label(
                "This ID is from the review. The operation may not have written a receipt.",
                p.muted,
            )))
            .when(purpose.hold(), |section| section.child(label("Same-volume hold frees 0 bytes and never permanently deletes.", p.muted)))
            .child(label("Saved catalogs are not updated. Refresh explicitly before relying on their paths.", p.muted))
            .child(label(format!("Receipt: {}", notice.names.id), p.text))
            .child(div().flex().flex_wrap().gap_2()
                .child(action("organizer-copy-receipt", "Copy receipt ID", p, false,
                    move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone())), cx))
                .when(!flow.open && !this.picker_open && flow.editable(), |row| row.child(action(
                    "organizer-open-current-receipt", "Open this receipt", p, false,
                    move |this, _, _, cx| this.open_native_receipt(purpose, true, cx), cx)))));
    }
    if let Some(problem) = flow.problem {
        strip = strip.child(panel(p).child(label(problem, p.text)));
    }
    strip
}

#[cfg(target_os = "linux")]
fn organizer_group_rows(
    report: &crate::organizer_group::GroupReport,
    inspect_children: bool,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    let mut rows = div().flex().flex_col().gap_2();
    for (index, row) in report.rows.iter().enumerate() {
        let receipt = row.receipt.clone();
        let batch_id = report.batch_receipt.clone();
        rows = rows.child(
            div()
                .border_t_1()
                .border_color(rgb(p.border))
                .pt_2()
                .flex()
                .flex_col()
                .gap_2()
                .child(label(
                    format!("File {} · {}", index + 1, row.state.label()),
                    p.text,
                ))
                .child(label(
                    format!(
                        "Original: {}",
                        typography::path_label(Path::new(&row.original))
                    ),
                    p.muted,
                ))
                .child(label(
                    format!(
                        "Proposed: {}",
                        typography::path_label(Path::new(&row.proposed))
                    ),
                    p.text,
                ))
                .when(inspect_children && row.state.inspectable(), |section| {
                    section.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(named_action(
                                ("group-copy-child", index),
                                "Copy receipt",
                                format!("Copy file {} receipt", index + 1),
                                p,
                                false,
                                move |_, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        receipt.clone(),
                                    ))
                                },
                                cx,
                            ))
                            .child(named_action(
                                ("group-inspect-child", index),
                                "Open receipt",
                                format!("Open file {} receipt", index + 1),
                                p,
                                false,
                                move |this, _, _, cx| {
                                    this.open_group_child_receipt(&batch_id, index, cx)
                                },
                                cx,
                            )),
                    )
                }),
        );
    }
    rows
}

#[cfg(target_os = "linux")]
fn organizer_group_notice(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Option<Div> {
    let notice = this.organizer.batch_notice.as_ref()?;
    let id = notice.reviewed.batch_receipt.clone();
    Some(panel(p)
        .child(heading(notice.title(), p))
        .child(label(typography::path_label(&notice.reviewed.folder), p.muted))
        .child(label("Outcome immediately after the attempt. No automatic retry or rollback. Inspect the receipt for current names and individual undo.", p.muted))
        .child(label(format!("Batch receipt: {}", notice.reviewed.batch_receipt), p.text))
        .when_some(notice.outcome.as_ref(), |section, report| section.child(organizer_group_rows(report, false, p, cx)))
        .when(notice.outcome.is_none(), |section| section.child(label(
            "The review ID is retained; a durable receipt may not have been created. Inspect before starting any new rename.", p.text)))
        .child(div().flex().flex_wrap().gap_2()
            .child(action("group-notice-copy-id", "Copy batch receipt", p, false,
                move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone())), cx))
            .when(!this.organizer.pending && !this.picker_open && this.organizer.actions.editable(), |row| row.child(action(
                "group-notice-open", "Inspect batch receipt", p, true,
                |this, _, _, cx| this.open_group_notice_receipt(cx), cx)))))
}

#[cfg(target_os = "linux")]
fn organizer_action_panel(
    this: &Workspace,
    purpose: crate::organizer_actions::Purpose,
    p: Palette,
    cx: &Context<Workspace>,
) -> Option<Div> {
    let flow = this.file_flow(purpose);
    if let Some(busy) = flow.busy {
        return Some(panel(p)
            .child(heading(busy, p))
            .child(operation_progress::unknown("organizer-action-progress", busy, p, this.motion && !cx.reduce_motion()))
            .child(label("A reviewed move only acts on one file. No catalogs or scans are updated automatically.", p.muted)));
    }
    if let Some(review) = &flow.review {
        let names = review.names();
        let saved_id = names.id.clone();
        let destination = purpose.display_destination(&names.proposed);
        let (from, to) = if review.undo() {
            (&destination, &names.original)
        } else {
            (&names.original, &destination)
        };
        let (title, confirm) = match (purpose.hold(), review.undo()) {
            (true, false) => ("Review manual hold", "Confirm hold"),
            (true, true) => ("Review restore from hold", "Confirm restore"),
            (false, false) => ("Review one-file rename", "Confirm rename"),
            (false, true) => ("Review undo", "Confirm undo"),
        };
        return Some(panel(p)
            .child(heading(title, p))
            .child(label(typography::path_label(&names.folder), p.muted))
            .child(label(if purpose.hold() { "CURRENT PATH" } else { "CURRENT NAME" }, p.dim)).child(heading(typography::path_label(Path::new(from)), p))
            .child(label(if purpose.hold() { "DESTINATION" } else { "PROPOSED NAME" }, p.dim)).child(heading(typography::path_label(Path::new(to)), p))
            .child(label(format!("Receipt: {}", names.id), p.muted))
            .when(purpose.hold(), |section| section.child(label("Manual hold · 0 bytes reclaimed · no permanent deletion.", p.text)))
            .child(label("Only this file is affected. An existing destination will not be replaced. Stop other apps editing this folder before continuing.", p.muted))
            .when(!this.native_organizer_can_commit(), |section| section.child(label(
                "Wait for the active file or catalog operation before confirming.", p.text,
            )))
            .child(div().flex().flex_wrap().gap_2()
                .when(this.native_organizer_can_commit(), |row| row.child(action(
                    "organizer-confirm-move", confirm, p, true,
                    move |this, _, _, cx| this.confirm_native_organizer(purpose, cx), cx)))
                .child(action("organizer-review-copy-id", "Copy receipt ID", p, false,
                    move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(saved_id.clone())), cx))
                .child(action("organizer-dismiss-review", "Cancel review", p, false,
                    move |this, _, _, cx| { this.file_flow_mut(purpose).review = None; cx.notify(); }, cx))));
    }
    if !flow.open {
        return None;
    }
    let ready = !this.picker_open;
    let id = flow.receipt_input.read(cx).query();
    let entry = panel(p)
        .child(heading(if purpose.hold() { "Manual hold receipts" } else { "Rename receipts" }, p))
        .child(label("Paste the exact receipt ID and choose the original private folder. Inspecting does not move anything.", p.muted))
        .child(label(flow.receipt_folder.as_deref().map(typography::path_label).unwrap_or_else(|| "No receipt folder selected".into()), p.text))
        .child(flow.receipt_input.clone())
        .when(ready, |section| section.child(div().flex().flex_wrap().gap_2()
            .child(action("organizer-receipt-folder", "Choose receipt folder", p, false,
                move |this, _, _, cx| this.choose_receipt_folder(purpose, cx), cx))
            .when(flow.receipt_folder.is_some() && crate::organizer_actions::valid_id(id), |row| row.child(action(
                "organizer-inspect-receipt", "Inspect receipt", p, true, move |this, _, _, cx| this.inspect_native_receipt(purpose, cx), cx)))
            .child(action("organizer-close-receipt", if purpose.hold() { "Back to Cleanup" } else { "Back to Organizer" }, p, false,
                move |this, _, _, cx| { this.file_flow_mut(purpose).leave(); cx.notify(); }, cx))));
    Some(
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(organizer_action_notice(this, purpose, p, cx))
            .child(entry)
            .when_some(flow.inspected_group.as_ref(), |layout, report| {
                let id = report.batch_receipt.clone();
                layout.child(panel(p)
                    .child(heading("Observed batch receipt", p))
                    .child(label(format!("Batch receipt: {}", report.batch_receipt), p.text))
                    .child(action("copy-observed-group", "Copy batch receipt", p, false,
                        move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone())), cx))
                    .child(label("Each state is independently observed. Open a file receipt for a fresh undo review where available. No operation is resumed.", p.muted))
                    .child(organizer_group_rows(report, ready, p, cx)))
            })
            .when_some(flow.inspected.as_ref(), |layout, receipt| {
                layout.child(
                    panel(p)
                        .child(heading("Observed receipt state", p))
                        .child(label(receipt.state.description(purpose), p.text))
                        .child(label(
                            format!(
                                "Original: {}",
                                typography::path_label(Path::new(&receipt.original))
                            ),
                            p.muted,
                        ))
                        .child(label(
                            format!(
                                "{}: {}",
                                if purpose.hold() {
                                    "Held path"
                                } else {
                                    "Renamed"
                                },
                                typography::path_label(Path::new(
                                    &purpose.display_destination(&receipt.proposed)
                                ))
                            ),
                            p.muted,
                        ))
                        .when(receipt.can_undo() && ready, |section| {
                            section.child(action(
                                "organizer-review-undo",
                                if purpose.hold() {
                                    "Review restore"
                                } else {
                                    "Review undo"
                                },
                                p,
                                true,
                                move |this, _, _, cx| this.review_native_undo(purpose, cx),
                                cx,
                            ))
                        }),
                )
            }),
    )
}

#[cfg(target_os = "linux")]
fn manual_hold_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    use crate::organizer_actions::Purpose;
    let flow = &this.manual_hold;
    let selected = flow.hold_selection.as_deref();
    div().flex().flex_col().gap_3()
        .child(organizer_action_notice(this, Purpose::Hold, p, cx))
        .child(panel(p)
            .child(heading("Hold a file", p))
            .child(label("Choose one regular file yourself. This is separate from cleanup suggestions and does not identify files safe to interrupt.", p.muted))
            .child(label("Same-volume hold frees 0 bytes. No automatic clean or permanent deletion.", p.text))
            .when_some(selected, |section, path| section.child(label(typography::path_label(path), p.muted)))
            .when(!this.picker_open, |section| section.child(div().flex().flex_wrap().gap_2()
                .child(action("hold-select", "Choose file to hold", p, false,
                    |this, _, _, cx| this.choose_native_hold(cx), cx))
                .when(selected.is_some(), |row| row.child(action("hold-prepare", "Review hold", p, true,
                    |this, _, _, cx| this.prepare_native_hold(cx), cx)))
                .child(action("hold-find-receipt", "Inspect a hold receipt", p, false,
                    |this, _, _, cx| this.open_native_receipt(Purpose::Hold, false, cx), cx)))))
}

#[cfg(target_os = "linux")]
fn category_impact_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    use pira_core::category_impact::Totals;
    let studio = &this.organizer.rule_studio;
    let loaded = studio.loaded.as_ref().and_then(|rules| rules.as_ref().ok());
    let mut card = div().flex().flex_col().gap_3().border_t_1().border_color(rgb(p.border)).pt_3()
        .child(heading("Impact on existing scan", p))
        .child(label("Compare built-in and proposed category totals using the loaded rule snapshot and existing indexed filenames and logical sizes only. No new scan, content reads, catalog refresh, file actions, or changes to original scan categories.", p.muted));
    if this.scan.is_none() {
        return card.child(label(
            "No existing scan. You can explicitly scan a folder from Overview, then return here.",
            p.muted,
        ));
    }
    card = card.when(
        this.cancel.is_none() && !this.organizer.pending && !this.picker_open,
        |section| {
            section.child(action(
                "organizer-compare-impact",
                "Compare indexed scan",
                p,
                false,
                |this, _, _, cx| this.compare_organizer_rule_impact(cx),
                cx,
            ))
        },
    );
    let Some(preview) = studio.impact.as_ref() else {
        return card;
    };
    if !preview.is_current(this.scan.as_ref(), loaded) {
        return card.child(label(
            "The scan or loaded rules changed. Compare again for the current indexed results.",
            p.muted,
        ));
    }
    let report = &preview.report;
    let totals = |value: Totals| format!("{} files · {} bytes", value.files, value.logical_bytes);
    let partial = report.cancelled_scan || report.truncated_scan || report.scan_errors > 0;
    card = card.child(label(typography::path_label(&preview.root), p.muted))
        .child(label(format!("{} loaded rules · {} indexed files · {} logical bytes", preview.rules.rules().len(), report.indexed.files, report.indexed.logical_bytes), p.text))
        .child(label(format!("{} scan results · {} errors · {} links skipped · {} directories excluded", if partial { "Partial" } else { "Completed" }, report.scan_errors, report.skipped_links, report.excluded_directories), p.muted))
        .child(label("Only already indexed rows are counted. Files may since have changed; no freshness or disk-space reclamation is inferred.", p.muted))
        .child(div().flex().flex_wrap().gap_3()
            .child(div().flex_1().min_w(px(150.)).child(label("RULE MATCHES", p.dim)).child(heading(totals(report.matched), p)))
            .child(div().flex_1().min_w(px(150.)).child(label("CATEGORY REASSIGNMENTS", p.dim)).child(heading(totals(report.changed), p))))
        .child(label("A rule can match a filename without changing its built-in category. Totals below are logical bytes, not reclaimable space.", p.muted))
        .child(div().flex().flex_wrap().gap_2().pt_2()
            .child(div().flex_1().min_w(px(105.)).child(label("CATEGORY", p.dim)))
            .child(div().flex_1().min_w(px(140.)).child(label("BUILT-IN", p.dim)))
            .child(div().flex_1().min_w(px(140.)).child(label("PROPOSED", p.dim))));
    for (index, (category, row)) in report.categories.iter().enumerate() {
        let category = table_order::category_label(*category);
        let before = totals(row.built_in);
        let after = totals(row.proposed);
        card = card.child(
            div()
                .id(("rule-impact-category", index))
                .role(Role::Group)
                .aria_label(format!("{category}: built-in {before}; proposed {after}"))
                .flex()
                .flex_wrap()
                .gap_2()
                .border_t_1()
                .border_color(rgb(p.border))
                .pt_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(105.))
                        .child(label(category, p.text)),
                )
                .child(div().flex_1().min_w(px(140.)).child(label(before, p.muted)))
                .child(div().flex_1().min_w(px(140.)).child(label(after, p.text))),
        );
    }
    if !report.rules.is_empty() {
        card = card.child(heading("Rule contributions", p));
        for (index, row) in report.rules.iter().enumerate() {
            let title = format!(
                ".{} → {}",
                row.suffix,
                table_order::category_label(row.category)
            );
            let matched = totals(row.matched);
            let changed = totals(row.changed);
            card = card.child(
                div()
                    .id(("rule-impact-contribution", index))
                    .role(Role::Group)
                    .aria_label(format!("{title}: matched {matched}; reassigned {changed}"))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .border_t_1()
                    .border_color(rgb(p.border))
                    .pt_2()
                    .child(label(title, p.text))
                    .child(label(
                        format!("Matched {matched} · Reassigned {changed}"),
                        p.muted,
                    )),
            );
        }
    }
    if !report.examples.is_empty() {
        card = card.child(heading("Indexed reassignment examples", p))
            .child(label("First 12 changed rows in original scan order at most. Copy a path for reference; it is not opened or rechecked.", p.muted));
        for (index, row) in report.examples.iter().enumerate() {
            let path = row.path.clone();
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(p.border))
                    .pt_2()
                    .child(label(typography::path_label(&row.path), p.text))
                    .child(label(
                        format!(
                            "{} → {} · {} bytes",
                            table_order::category_label(row.built_in),
                            table_order::category_label(row.proposed),
                            row.logical_bytes
                        ),
                        p.muted,
                    ))
                    .when(row.path.to_str().is_some(), |section| {
                        section.child(named_action(
                            ("organizer-copy-impact-path", index),
                            "Copy indexed path",
                            format!("Copy indexed example {} path", index + 1),
                            p,
                            false,
                            move |this, _, _, cx| this.copy_organizer_impact_path(index, &path, cx),
                            cx,
                        ))
                    }),
            );
        }
    }
    card
}

#[cfg(target_os = "linux")]
fn saved_rule_studio_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let model = &this.organizer;
    let studio = &model.rule_studio;
    let mut card = panel(p)
        .child(heading("Saved category rules", p))
        .child(label("Local Organizer filename hints only. Rules never move, delete, tag or modify files, and do not change scan results, saved catalogs, or Cleanup. Load or reload the rules before use.", p.muted))
        .child(action("organizer-load-rules", if studio.loaded.is_some() { "Reload saved rules" } else { "Load saved rules" }, p, false,
            |this, _, _, cx| this.load_organizer_rules(cx), cx))
        .when_some(studio.notice, |section, message| section.child(label(message, p.text)));
    match &studio.loaded {
        None => card = card.child(label("No saved rules loaded yet.", p.muted)),
        Some(Err(message)) => card = card.child(label(*message, p.text)),
        Some(Ok(rules)) => {
            card = card.child(label(
                format!(
                    "{} of 32 rules loaded. One rule per final extension.",
                    rules.rules().len()
                ),
                p.text,
            ));
            for (index, rule) in rules.rules().iter().enumerate() {
                let suffix = rule.suffix().to_owned();
                let category = rule.category();
                card = card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .border_t_1()
                        .border_color(rgb(p.border))
                        .pt_2()
                        .child(div().flex_1().min_w(px(120.)).child(label(
                            format!(".{} → {}", suffix, table_order::category_label(category)),
                            p.text,
                        )))
                        .child(named_action(
                            ("organizer-remove-rule", index),
                            "Review removal",
                            format!("Review removal of .{} rule", suffix),
                            p,
                            false,
                            move |this, _, _, cx| {
                                this.review_organizer_rule_remove(&suffix, category, cx)
                            },
                            cx,
                        )),
                );
            }
            card = card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(action(
                        "organizer-review-save-rule",
                        "Review saving this rule",
                        p,
                        false,
                        |this, _, _, cx| this.review_organizer_rule_save(cx),
                        cx,
                    ))
                    .when(model.selection.is_some(), |row| {
                        row.child(action(
                            "organizer-classify-saved",
                            "Classify selected files",
                            p,
                            true,
                            |this, _, _, cx| this.classify_organizer_selection(cx),
                            cx,
                        ))
                    }),
            );
            if let Some(change) = &studio.change {
                let describe = |category: Option<Category>| {
                    category
                        .map(table_order::category_label)
                        .unwrap_or("Built-in default")
                };
                card = card.child(div().flex().flex_col().gap_2().border_t_1().border_color(rgb(p.border)).pt_3()
                    .child(heading("Review rule change", p))
                    .child(label(format!(".{}: {} → {}", change.suffix, describe(change.old), describe(change.new)), p.text))
                    .child(label("Only the private saved rules config changes. Existing scans and files stay unchanged. Classification uses this loaded rule set only when requested.", p.muted))
                    .child(div().flex().flex_wrap().gap_2()
                        .child(action("organizer-confirm-rule", if change.new.is_none() { "Remove saved rule" } else { "Save category rule" }, p, true,
                            |this, _, _, cx| this.confirm_organizer_rule_change(cx), cx))
                        .child(action("organizer-cancel-rule", "Cancel rule review", p, false,
                            |this, _, _, cx| { this.organizer.rule_studio.change = None; cx.notify(); }, cx))));
            }
            if let Some(rows) = &studio.classified {
                let matched = rows.iter().filter(|row| row.hint.matched).count();
                card = card.child(heading("Selected-file classification", p))
                    .child(label(format!("{matched} of {} user-assigned · remaining use built-in hints. Loaded rule snapshot, filenames only.", rows.len()), p.text));
                for (index, row) in rows.iter().enumerate() {
                    let source = if row.hint.matched {
                        "User-assigned"
                    } else {
                        "Built-in hint"
                    };
                    card =
                        card.child(
                            div()
                                .id(("rule-classified-row", index))
                                .role(Role::Group)
                                .aria_label(format!(
                                    "{}: {} → {} · {source}",
                                    typography::path_label(Path::new(&row.name)),
                                    table_order::category_label(row.hint.default),
                                    table_order::category_label(row.hint.proposed)
                                ))
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .items_center()
                                .border_t_1()
                                .border_color(rgb(p.border))
                                .pt_2()
                                .child(div().flex_1().min_w(px(150.)).child(label(
                                    typography::path_label(Path::new(&row.name)),
                                    p.text,
                                )))
                                .child(label(
                                    format!(
                                        "{} → {}",
                                        table_order::category_label(row.hint.default),
                                        table_order::category_label(row.hint.proposed)
                                    ),
                                    p.text,
                                ))
                                .child(label(
                                    if row.hint.matched {
                                        "User-assigned"
                                    } else {
                                        "Built-in hint"
                                    },
                                    p.muted,
                                )),
                        );
                }
            }
            card = card.child(category_impact_panel(this, p, cx));
        }
    }
    card
}

fn category_rule_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let model = &this.organizer;
    // Editing a saved filename rule does not require a selected file. Only the
    // single-rule filename preview requires a selection; after loading the
    // saved rules the same editor must remain available in either workflow.
    let editing = model.selection.is_some();
    #[cfg(target_os = "linux")]
    let editing = editing || matches!(&model.rule_studio.loaded, Some(Ok(_)));
    let mut card = panel(p)
        .child(heading("Category rule", p))
        .child(label(if cfg!(target_os = "linux") { "Choose a final-extension rule. Preview selected filenames, or edit a saved rule without choosing files. Nothing is moved or saved by previewing." } else { "Preview a final-extension rule on selected filenames. Nothing is moved or saved by previewing." }, p.muted))
        .when(editing, |section| section
            .child(label("File extension", p.dim))
            .child(model.rule_suffix.clone())
            .child(label("Proposed category", p.dim))
            .child(div().flex().flex_wrap().gap_2().children(CATEGORIES.into_iter().enumerate().map(|(index, category)| action(
                ("organizer-rule-category", index),
                table_order::category_label(category), p, model.rule_category == category,
                move |this, _, _, cx| { this.organizer.set_rule_category(category); cx.notify(); }, cx,
            )))))
        .when(model.selection.is_some(), |section| section.child(action("organizer-preview-rule", "Preview category rule", p, true,
            |this, _, _, cx| this.preview_organizer_rule(cx), cx)))
        .when(model.selection.is_none(), |section| section.child(label("Choose files to preview this rule.", p.muted)));
    #[cfg(target_os = "linux")]
    {
        card = card.when(!editing, |section| {
            section.child(label(
                "Load saved rules below to edit without choosing files.",
                p.muted,
            ))
        });
    }
    if let Some(result) = &model.rule_preview {
        match result {
            Err(error) => card = card.child(label(error.clone(), p.text)),
            Ok(rows) => {
                let matched = rows.iter().filter(|row| row.hint.matched).count();
                card = card.child(label(
                    format!("{matched} of {} match · based on names only", rows.len()),
                    p.text,
                ));
                for row in rows {
                    let default = table_order::category_label(row.hint.default);
                    let proposed = table_order::category_label(row.hint.proposed);
                    card =
                        card.child(
                            div()
                                .border_t_1()
                                .border_color(rgb(p.border))
                                .pt_2()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().min_w(px(150.)).child(label(
                                    typography::path_label(Path::new(&row.name)),
                                    p.text,
                                )))
                                .child(
                                    div()
                                        .min_w(px(120.))
                                        .child(label(format!("{default} → {proposed}"), p.text)),
                                )
                                .child(label(
                                    if row.hint.matched {
                                        "Matches rule"
                                    } else {
                                        "Keeps default"
                                    },
                                    p.muted,
                                )),
                        );
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(card)
            .child(saved_rule_studio_panel(this, p, cx))
    }
    #[cfg(not(target_os = "linux"))]
    card.child(label("Saved rule management is currently supported on Linux only. Single-rule filename previews remain available.", p.muted))
}

fn organizer_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    use crate::organizer::Mode;
    use pira_core::organize::{Order, Status};
    #[cfg(target_os = "linux")]
    if let Some(actions) =
        organizer_action_panel(this, crate::organizer_actions::Purpose::Rename, p, cx)
    {
        return actions;
    }
    let model = &this.organizer;
    let ready = !this.picker_open && !model.pending;
    let picker = panel(p)
        .child(heading("Selected files", p))
        .when(model.selection.is_none(), |section| section.child(label("Choose files from one folder. Pira will show you a preview before making any change.", p.muted)))
        .child(label(
            model
                .selection
                .as_ref()
                .map(|selected| format!("{} in one folder", selected.files.len()))
                .unwrap_or_else(|| "No files selected".into()),
            p.text,
        ))
        .when_some(model.selection.as_ref(), |section, selected| {
            section
                .child(label(typography::path_label(&selected.folder), p.muted))
                .child(div().flex().flex_wrap().gap_2().children(
                    selected.files.iter().take(6).map(|name| {
                        div()
                            .px_2()
                            .py_1()
                            .rounded(px(5.))
                            .bg(rgb(p.active))
                            .child(label(typography::path_label(Path::new(name)), p.muted))
                    }),
                ))
                .when(selected.files.len() > 6, |section| {
                    section.child(label(
                        "All selected files will appear in the preview.",
                        p.muted,
                    ))
                })
        })
        .when(ready, |section| {
            section.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(action(
                        "organizer-select",
                        "Choose files",
                        p,
                        model.selection.is_none(),
                        |this, _, _, cx| this.choose_organizer_files(cx),
                        cx,
                    ))
                    .when(model.selection.is_some(), |row| {
                        row.child(action(
                            "organizer-clear",
                            "Clear selection",
                            p,
                            false,
                            |this, _, _, cx| {
                                this.organizer.selection = None;
                                this.organizer.clear_preview();
                                cx.notify();
                            },
                            cx,
                        ))
                    }),
            )
        });
    let mut body = div().flex().flex_col().gap_4();
    #[cfg(target_os = "linux")]
    if let Some(notice) = organizer_group_notice(this, p, cx) {
        body = body.child(notice);
    }
    // Put the intent before the file picker and avoid displaying irrelevant forms.
    if !model.pending && model.selection.is_none() {
        body = body.child(panel(p)
            .child(heading("What do you want to organize?", p).id("organizer-workflow-title").role(Role::Heading).aria_label("What do you want to organize?"))
            .child(div().flex().flex_wrap().gap_3()
                .child(div().flex_1().min_w(px(200.)).flex().flex_col().gap_2()
                    .child(label("Batch rename", p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(label("Apply consistent numbered names to selected files; keep their extensions.", p.muted))
                    .child(action("organizer-mode-names", "Numbered names", p, model.mode == Mode::Names,
                        |this, _, _, cx| { this.organizer.set_mode(Mode::Names); cx.notify(); }, cx)))
                .child(div().flex_1().min_w(px(200.)).flex().flex_col().gap_2()
                    .child(label("File categories", p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(label("Teach Pira to classify a file extension. This does not move files.", p.muted))
                    .child(action("organizer-mode-rules", "Category rule", p, model.mode == Mode::Categories,
                        |this, _, _, cx| { this.organizer.set_mode(Mode::Categories); cx.notify(); }, cx)))));
    } else if !model.pending {
        body = body.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(action(
                    "organizer-mode-names",
                    "Numbered names",
                    p,
                    model.mode == Mode::Names,
                    |this, _, _, cx| {
                        this.organizer.set_mode(Mode::Names);
                        cx.notify();
                    },
                    cx,
                ))
                .child(action(
                    "organizer-mode-rules",
                    "Category rule",
                    p,
                    model.mode == Mode::Categories,
                    |this, _, _, cx| {
                        this.organizer.set_mode(Mode::Categories);
                        cx.notify();
                    },
                    cx,
                )),
        );
    }
    body = body.child(picker);
    #[cfg(target_os = "linux")]
    {
        if model.actions.notice.is_some() || model.actions.problem.is_some() {
            body = body.child(organizer_action_notice(
                this,
                crate::organizer_actions::Purpose::Rename,
                p,
                cx,
            ));
        }
    }
    if model.pending {
        let status = panel(p)
            .child(label(
                if model.impact_busy() {
                    "Comparing existing indexed category hints…"
                } else if model.rules_busy() {
                    "Reading or saving private category rules…"
                } else if model.actions_committing_group() {
                    "Renaming reviewed files one at a time…"
                } else {
                    "Checking the selected files and occupied names…"
                },
                p.muted,
            ))
            .child(operation_progress::unknown(
                "organizer-work-progress",
                "Organizer operation",
                p,
                this.motion && !cx.reduce_motion(),
            ));
        #[cfg(target_os = "linux")]
        let status = status.when(model.impact_busy(), |section| {
            section.child(action(
                "stop-organizer-rule-impact",
                "Stop comparison",
                p,
                false,
                |this, _, _, cx| this.stop_organizer_rule_impact(cx),
                cx,
            ))
        });
        return body.child(status);
    }
    if model.mode == Mode::Categories {
        return body.child(category_rule_panel(this, p, cx));
    }
    if model.selection.is_some() {
        body = body.child(
            panel(p)
                .child(heading("Numbered names", p))
                .child(label(
                    "Keep the original final extension. Previewing never renames or deletes files.",
                    p.muted,
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(220.))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(label("PREFIX", p.dim))
                                .child(model.prefix.clone()),
                        )
                        .child(
                            div()
                                .w(px(150.))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(label("FIRST NUMBER", p.dim))
                                .child(model.first.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(action(
                            "organizer-order-name",
                            "Name order",
                            p,
                            model.order == Order::Name,
                            |this, _, _, cx| {
                                this.organizer.set_order(Order::Name);
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(action(
                            "organizer-order-picked",
                            "Picked order",
                            p,
                            model.order == Order::Selection,
                            |this, _, _, cx| {
                                this.organizer.set_order(Order::Selection);
                                cx.notify();
                            },
                            cx,
                        ))
                        .when(ready, |row| {
                            row.child(action(
                                "organizer-preview",
                                "Preview names",
                                p,
                                true,
                                |this, _, _, cx| this.preview_organizer_names(cx),
                                cx,
                            ))
                        }),
                ),
        );
    }
    if let Some(result) = &model.result {
        body = match result {
            Err(error) => body.child(
                panel(p)
                    .child(heading("Could not preview", p))
                    .child(label(error.clone(), p.text)),
            ),
            Ok(preview) => body.child(
                panel(p)
                    .child(heading("Proposed names", p))
                    .child(label(
                        format!(
                            "{} proposed · {} occupied · {} unchanged",
                            preview.proposed_count,
                            preview.collision_count,
                            preview.unchanged_count
                        ),
                        p.text,
                    ))
                    .child(label(
                        "This is a preview only. Names on disk have not changed.",
                        p.muted,
                    ))
                    .children(preview.rows.iter().map(|row| {
                        let (status, detail) = match &row.status {
                            Status::Proposed => ("PROPOSED", None),
                            Status::Unchanged => ("UNCHANGED", None),
                            Status::Collision { occupied_by } => (
                                "OCCUPIED",
                                Some(
                                    occupied_by
                                        .iter()
                                        .map(|name| typography::path_label(Path::new(name)))
                                        .collect::<Vec<_>>()
                                        .join(", "),
                                ),
                            ),
                        };
                        div()
                            .border_t_1()
                            .border_color(rgb(p.border))
                            .pt_3()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_3()
                                    .child(div().w(px(96.)).child(label(status, p.dim)))
                                    .child(div().flex_1().min_w(px(140.)).child(label(
                                        typography::path_label(Path::new(&row.source)),
                                        p.muted,
                                    )))
                                    .child(div().flex_1().min_w(px(140.)).child(label(
                                        typography::path_label(Path::new(&row.proposed_name)),
                                        p.text,
                                    ))),
                            )
                            .when_some(detail, |row, names| {
                                row.child(label(format!("Occupied by {names}"), p.muted))
                            })
                    })),
            ),
        };
    }
    #[cfg(target_os = "linux")]
    if model.selection.is_none() {
        return body.child(
            panel(p)
                .child(heading("Previous renames", p))
                .child(label(
                    "Open a saved rename receipt to inspect or review an undo.",
                    p.muted,
                ))
                .when(ready, |row| {
                    row.child(action(
                        "organizer-native-receipt",
                        "Inspect a rename or batch receipt",
                        p,
                        false,
                        |this, _, _, cx| {
                            this.open_native_receipt(
                                crate::organizer_actions::Purpose::Rename,
                                false,
                                cx,
                            )
                        },
                        cx,
                    ))
                }),
        );
    }
    #[cfg(target_os = "linux")]
    {
        let one_proposal = model.result.as_ref().is_some_and(|result| match result {
            Ok(result) => matches!(result.rows.as_slice(), [row] if row.status == Status::Proposed),
            Err(_) => false,
        });
        body = body.child(panel(p)
             .child(heading("Rename review", p))
            .child(label("Review before applying. Group checks read 2–4 selected files (up to 16 MiB each) to verify identity, without renaming or saving a receipt. Larger groups are preview-only.", p.muted))
            .when_some(model.batch_review.as_ref(), |section, review| match review {
                Err(message) => section.child(label(message.clone(), p.text)),
                Ok(review) => {
                    let report = &review.report;
                    let batch_id = report.batch_receipt.clone();
                    section.child(heading("Group check passed. No files were renamed.", p))
                        .child(label(typography::path_label(&report.folder), p.muted))
                        .child(organizer_group_rows(report, false, p, cx))
                        .child(label("Renames run one at a time. Existing files are never replaced. If interrupted or any file changes, the group may stop partway; no automatic rollback. Stop other apps editing this folder before continuing.", p.text))
                        .child(label(format!("Review ID (also the batch receipt ID if applied): {}", report.batch_receipt), p.muted))
                        .when(!this.native_organizer_can_commit(), |row| row.child(label("Wait for the active file or catalog operation before confirming.", p.muted)))
                        .child(div().flex().flex_wrap().gap_2()
                            .when(this.native_organizer_can_commit() && ready, |row| row.child(action(
                                "organizer-confirm-group", match report.rows.len() {
                                    2 => "Rename 2 files",
                                    3 => "Rename 3 files",
                                    _ => "Rename 4 files",
                                }, p, true,
                                |this, _, _, cx| this.confirm_organizer_group(cx), cx)))
                            .child(action("group-review-copy", "Copy review ID", p, false,
                                move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(batch_id.clone())), cx))
                            .child(action("group-review-cancel", "Cancel group review", p, false,
                                |this, _, _, cx| { this.organizer.batch_review = None; cx.notify(); }, cx)))
                }
            })
            .when(ready, |section| section.child(div().flex().flex_wrap().gap_2()
                .when(one_proposal, |row| row.child(action("organizer-native-review", "Review file rename", p, false,
                    |this, _, _, cx| this.prepare_native_rename(cx), cx)))
                .when(model.can_review_group() && !matches!(&model.batch_review, Some(Ok(_))), |row| row.child(action("organizer-group-review", "Review group rename", p, false,
                    |this, _, _, cx| this.review_organizer_group(cx), cx)))
                .child(action("organizer-native-receipt", "Inspect a rename or batch receipt", p, false,
                    |this, _, _, cx| this.open_native_receipt(crate::organizer_actions::Purpose::Rename, false, cx), cx)))));
    }
    body
}

#[cfg(target_os = "linux")]
fn systemd_status_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let schedule = &this.saved_backup.schedule;
    let card=panel(p).child(heading("Existing timer status",p))
        .child(label("Read the current user's systemd status for the two fixed Pira backup unit names. This is independent of the draft, repository and password file. No unit is loaded, installed, enabled or started.",p.muted))
        .when(!schedule.timer_status_pending,|card|card.child(action(
            "check-systemd-status",
            if schedule.timer_status.is_some() {"Refresh timer status"}else{"Check existing timer"},
            p,false,|this,_,_,cx|this.check_systemd_status(cx),cx,
        )))
        .when(schedule.timer_status_pending,|card|card.child(
            label("Checking current user manager…",p.text).id("systemd-timer-status").role(Role::Status).aria_label("Checking current user manager…")
        ));
    let Some(report) = &schedule.timer_status else {
        return card;
    };
    let notice = if report.complete() {
        "Status observed for exact unit names. Not reported does not prove inactive or absent."
    } else {
        "Some or all status queries were unavailable. Unknown is not inactive or disabled."
    };
    card.child(label(notice,p.text).id("systemd-timer-status").role(Role::Status).aria_label(notice))
        .children([report.timer,report.service].into_iter().enumerate().map(|(i,unit)|{
            let installed=format!("Installed-file state: {}",unit.installed_file.label());
            let runtime=format!("Runtime: {}",unit.runtime.label());
            div().id(("systemd-observed-unit",i)).role(Role::Group)
                .aria_label(format!("{} · {installed} · {runtime}",unit.name))
                .flex().flex_col().gap_1().border_t_1().border_color(rgb(p.border)).pt_2()
                .child(label(unit.name,p.text)).child(label(installed,p.muted)).child(label(runtime,p.muted))
        }))
        .child(label("Names alone do not verify the installed configuration matches this draft, when a backup will run, or whether a backup succeeded. Refresh to check again.",p.muted))
}

#[cfg(target_os = "linux")]
fn systemd_unit_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    use crate::saved_backup::systemd_draft::CopyDraft;
    let model = &this.saved_backup;
    let draft = &model.schedule;
    let ready = !this.picker_open && model.busy.is_none() && !draft.unit_pending;
    let card = panel(p)
        .child(heading("Export Linux timer files", p))
        .child(label("Draft only. This draft does not query or change systemd. The separate timer status check above observes names only. A copied plan is only text until you manually review and configure it.", p.text))
        .child(label("Use trusted, stable local paths only. Removable or replaceable mounts are not supported. The draft does not verify the source, executable, or password-file identity; it guards only the repository at backup time.", p.muted));
    if model.repository.is_none() || model.password.is_none() {
        return card.child(label("Go back to Backups and choose a repository and its private password file, then return here to review the unit pair.", p.muted));
    }
    let card = card
        .child(label("REPOSITORY", p.dim))
        .child(label(model.repository.as_deref().map(typography::path_label).unwrap_or_default(), p.text))
        .child(label("PASSWORD FILE REFERENCE (NOT CONTENTS)", p.dim))
        .child(label(model.password.as_deref().map(typography::path_label).unwrap_or_default(), p.text))
        .child(label("INSTALLED PIRA CLI PATH", p.dim))
        .child(draft.executable.clone())
        .child(label("SOURCE FOLDER", p.dim))
        .child(draft.source.clone())
        .child(label("First preview the next seven runs. Review units then reads only the selected repository's bounded config to capture its fingerprint. It does not run restic, open the source or password file, or install a timer.", p.muted))
        .when(draft.unit_pending, |section| section.child(label("Checking repository fingerprint…", p.text)))
        .when(ready && draft.unit_inputs(model.repository.as_deref(), model.password.as_deref(), cx).is_some(), |section| {
            section.child(action("review-systemd-schedule", "Review timer files", p, true,
                |this, _, _, cx| this.review_systemd_schedule(cx), cx))
        })
        .when_some(draft.unit_feedback, |section, text| section.child(label(text, p.text)));
    match &draft.unit_draft {
        Some(Err(message)) => card.child(label(*message, p.text)),
        Some(Ok(units)) => {
            let unit_contents = |name: &'static str, contents: &str| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .border_t_1()
                    .border_color(rgb(p.border))
                    .pt_3()
                    .child(heading(name, p))
                    .children(contents.lines().map(|line| label(line.to_owned(), p.text)))
            };
            card.child(label("Guarded draft prepared. Missed slots are not replayed; the timer cannot wake the system. There are no retries or automatic retention actions. The service checks a two-minute start window. This is not proof that a backup ran or can be restored.", p.text))
                .child(label("Unit texts and JSON contain the selected paths and repository fingerprint, not the password. Save/share privately. The exact copies can be reviewed and saved manually; nothing here writes unit files.", p.muted))
                .when(ready, |section| section.child(div().flex().flex_wrap().gap_2()
                    .child(action("copy-systemd-service", "Copy service draft", p, false,
                        |this, _, _, cx| this.copy_systemd_schedule(CopyDraft::Service, cx), cx))
                    .child(action("copy-systemd-timer", "Copy timer draft", p, false,
                        |this, _, _, cx| this.copy_systemd_schedule(CopyDraft::Timer, cx), cx))
                    .child(action("copy-systemd-json", "Copy plan JSON", p, false,
                        |this, _, _, cx| this.copy_systemd_schedule(CopyDraft::Json, cx), cx))))
                .child(unit_contents("pira-local-backup.service", &units.service))
                .child(unit_contents("pira-local-backup.timer", &units.timer))
        }
        None => card,
    }
}

fn backup_schedule_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    use crate::saved_backup::schedule::{DAYS, repeat_label};
    let draft = &this.saved_backup.schedule;
    let mut days = div().flex().flex_wrap().gap_2();
    for (index, (_, name)) in DAYS.into_iter().enumerate() {
        days = days.child(action(
            ("backup-schedule-day", index),
            name,
            p,
            draft.days[index],
            move |this, _, _, cx| {
                if this.saved_backup.schedule.open {
                    this.saved_backup.schedule.toggle(index);
                    cx.notify();
                }
            },
            cx,
        ));
    }
    let mut card = panel(p)
        .child(div().flex().flex_wrap().items_center().justify_between().gap_2()
            .child(heading("Plan automatic backups", p).id("schedule-workflow-title").role(Role::Heading).aria_label("Plan automatic backups"))
            .child(div().px_2().py_1().rounded(px(5.)).bg(rgb(p.active))
                .child(label("PREVIEW ONLY", p.text).id("schedule-preview-status").role(Role::Status).aria_label("PREVIEW ONLY"))))
        .child(label("Choose when backups should run. Pira previews the calendar and can prepare Linux timer files for manual setup; nothing new is installed or started here.", p.muted))
        .child(div().flex().flex_col().gap_2().pt_3().border_t_1().border_color(rgb(p.border))
            .child(label("1 · When", p.text).font_weight(FontWeight::SEMIBOLD))
            .child(div().flex().flex_wrap().gap_3()
                .child(div().flex_1().min_w(px(140.)).flex().flex_col().gap_1()
                    .child(label("Time (24-hour)", p.dim)).child(draft.at.clone()))
                .child(div().flex_1().min_w(px(140.)).flex().flex_col().gap_1()
                    .child(label("Fixed UTC offset", p.dim)).child(draft.offset.clone())))
            .child(label("Enter your offset, for example +03:30. Daylight-saving changes do not apply.", p.muted)))
        .child(div().flex().flex_col().gap_2().pt_3().border_t_1().border_color(rgb(p.border))
            .child(label("2 · Repeat", p.text).font_weight(FontWeight::SEMIBOLD))
            .child(days)
            .child(label(repeat_label(draft.days), p.muted).id("schedule-repeat-summary").role(Role::Status).aria_label(repeat_label(draft.days))))
        .child(div().flex().flex_wrap().gap_2().pt_3().border_t_1().border_color(rgb(p.border))
            .child(action("backup-schedule-preview", "Preview next 7 runs", p, true,
                |this, _, _, cx| this.preview_backup_schedule(cx), cx))
            .child(action("backup-schedule-close", "Back to backups", p, false,
                |this, _, _, cx| { this.saved_backup.schedule.close(); cx.notify(); }, cx)));
    match &draft.preview {
        Some(Ok(runs)) => {
            let schedule_row = |local, utc, color| {
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(p.border))
                    .child(div().flex_1().min_w(px(210.)).child(label(local, color)))
                    .child(div().flex_1().min_w(px(160.)).child(label(utc, color)))
            };
            if let Some(next) = runs.first() {
                card = card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_3()
                        .rounded(px(7.))
                        .bg(rgb(p.active))
                        .child(
                            caption("NEXT PLANNED RUN", p)
                                .id("schedule-next-run-heading")
                                .role(Role::Heading)
                                .aria_label("NEXT PLANNED RUN"),
                        )
                        .child(heading(next.local.clone(), p))
                        .child(label(format!("{} · UTC", next.utc), p.muted))
                        .child(
                            label("Calendar prediction, not a configured backup.", p.muted)
                                .id("schedule-next-run-notice")
                                .role(Role::Status)
                                .aria_label("Calendar prediction, not a configured backup."),
                        ),
                );
            }
            card = card.child(schedule_row(
                "LOCAL TIME".to_owned(),
                "UTC".to_owned(),
                p.dim,
            ));
            for run in runs {
                card = card.child(schedule_row(run.local.clone(), run.utc.clone(), p.text));
            }
        }
        Some(Err(error)) => card = card.child(label(error.clone(), p.text)),
        None => {
            card = card.child(label(
                "The next planned runs will appear after you preview the calendar.",
                p.muted,
            ))
        }
    }
    #[cfg(target_os = "linux")]
    {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(card)
            .child(div().flex().flex_col().gap_1()
                .child(heading("Advanced Linux setup", p))
                .child(label("Inspect existing timer state or prepare the optional files for manual setup.", p.muted)))
            .child(systemd_status_panel(this, p, cx))
            .child(systemd_unit_panel(this, p, cx))
    }
    #[cfg(not(target_os = "linux"))]
    card.child(label("Scheduler unit drafts are currently available on Linux only. This calendar preview never installs or enables a scheduler.", p.muted))
}

fn saved_backup_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    use crate::saved_backup::{Location, PAGE_SIZE, RETENTION_PRESETS};
    let model = &this.saved_backup;
    if let Some(browser) = &model.browser {
        return snapshot_browser::browse(
            browser,
            &model.browser_close_focus,
            p,
            this.motion && !cx.reduce_motion(),
            cx,
        );
    }
    if model.schedule.open {
        return backup_schedule_panel(this, p, cx);
    }
    let ready = !this.picker_open && model.busy.is_none();
    let editable = ready
        && model.review_target().is_none()
        && model.check_details().is_none()
        && !model.creating
        && !model.retention_open;
    let overview = panel(p)
        .child(heading("Local restic repository", p))
        .child(
            label(
                model
                    .repository
                    .as_deref()
                    .map(typography::path_label)
                    .unwrap_or_else(|| "No repository selected".into()),
                p.muted,
            )
            .truncate(),
        )
        .child(label(
            if model.password.is_some() {
                "Private password file selected"
            } else {
                "No password file selected"
            },
            p.muted,
        ))
        .when(editable, |section| {
            section.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(action(
                        "backup-repo",
                        "Choose repository",
                        p,
                        false,
                        |this, _, _, cx| this.choose_backup_location(Location::Repository, cx),
                        cx,
                    ))
                    .child(action(
                        "backup-password",
                        "Choose password file",
                        p,
                        false,
                        |this, _, _, cx| this.choose_backup_location(Location::Password, cx),
                        cx,
                    ))
                    .child(action(
                        "backup-schedule-open",
                        "Schedule preview",
                        p,
                        false,
                        |this, _, _, cx| this.open_backup_schedule(cx),
                        cx,
                    ))
                    .when(
                        model.repository.is_some() && model.password.is_some(),
                        |row| {
                            row.child(action(
                                "backup-list",
                                "List snapshots",
                                p,
                                true,
                                |this, _, _, cx| this.list_backup_snapshots(cx),
                                cx,
                            ))
                            .child(action(
                                "backup-create-open",
                                "New backup",
                                p,
                                false,
                                |this, _, _, cx| this.open_backup_create(cx),
                                cx,
                            ))
                            .child(action(
                                "backup-check-review",
                                "Check repository",
                                p,
                                false,
                                |this, _, _, cx| this.review_backup_check(cx),
                                cx,
                            ))
                            .child(action(
                                "backup-retention-open",
                                "Retention preview",
                                p,
                                false,
                                |this, _, _, cx| this.open_backup_retention(cx),
                                cx,
                            ))
                        },
                    ),
            )
        });
    let mut body = div().flex().flex_col().gap_4().child(overview);
    if let Some(status) = model.busy.or(model.notice) {
        body = body.child(panel(p).child(label(status, p.text)).when(
            model.busy.is_some(),
            |card| {
                card.child(operation_progress::unknown(
                    "backup-operation-progress",
                    status,
                    p,
                    this.motion && !cx.reduce_motion(),
                ))
            },
        ));
    }
    if model.retention_open {
        let preview = model.retention.as_ref();
        let mut card = panel(p)
            .child(heading("Retention preview", p))
            .child(label(
                "See what keeping the latest snapshots per host and source set would leave behind. This does not change the repository or verify recoverability.",
                p.muted,
            ));
        if ready {
            let mut controls = div().flex().flex_wrap().gap_2();
            for (count, id, title) in RETENTION_PRESETS {
                controls = controls.child(action(
                    id,
                    title,
                    p,
                    preview.is_some_and(|report| report.keep_last == count),
                    move |this, _, _, cx| this.run_backup_retention(count, cx),
                    cx,
                ));
            }
            card = card.child(controls.child(action(
                "backup-retention-close",
                "Back to snapshots",
                p,
                false,
                |this, _, _, cx| {
                    this.saved_backup.dismiss_review();
                    this.saved_backup.notice = None;
                    cx.notify();
                },
                cx,
            )));
        }
        if let Some(preview) = preview {
            card = backup_retention::report(preview, card, p, cx);
        }
        return body.child(card);
    }
    if let Some((review_id, repository)) = model.check_details() {
        return body.child(panel(p)
            .child(heading("Review repository verification", p))
            .child(label("EXISTING REPOSITORY", p.dim))
            .child(label(typography::path_label(repository), p.text))
            .child(label("Restic verifies the stored data and may create a temporary lock. Larger repositories may time out after two minutes; use the CLI for a longer check. Integrity does not tell you whether the original backup omitted files.", p.muted))
            .child(div().flex().flex_wrap().gap_2()
                .child(action("backup-check-confirm", "Verify stored data", p, true,
                    move |this, _, _, cx| this.run_backup_check(review_id, cx), cx))
                .child(action("backup-check-back", "Back to snapshots", p, false,
                    |this, _, _, cx| { this.saved_backup.dismiss_review(); cx.notify(); }, cx))));
    }
    if let Some((source, repository)) = model.create_details() {
        return body.child(panel(p)
            .child(heading("Review backup", p))
            .child(label("SOURCE FOLDER", p.dim))
            .child(label(typography::path_label(source), p.text))
            .child(label("EXISTING REPOSITORY", p.dim))
            .child(label(typography::path_label(repository), p.text))
            .child(label("Save one snapshot with the selected private password file. Mounted filesystems beneath the source are skipped.", p.muted))
            .child(div().flex().flex_wrap().gap_2()
                .child(action("backup-create-confirm", "Save snapshot", p, true, |this, _, _, cx| this.run_backup_create(cx), cx))
                .child(action("backup-create-edit", "Back to source", p, false, |this, _, _, cx| { this.saved_backup.dismiss_review(); cx.notify(); }, cx))));
    }
    if model.creating {
        if !ready {
            return body;
        }
        return body.child(panel(p)
            .child(heading("Choose what to back up", p))
            .child(label("Select a folder on this device, or enter its full path. The folder must not contain the repository or the password file.", p.muted))
            .child(model.source.clone())
            .child(div().flex().flex_wrap().gap_2()
                .child(action("backup-create-picker", "Choose source", p, false,
                    |this, _, _, cx| this.choose_backup_location(Location::Source, cx), cx))
                .when(model.possible_source(cx), |row| row.child(action(
                    "backup-create-review", "Review backup", p, true, |this, _, _, cx| this.review_backup_create(cx), cx)))
                .child(action("backup-create-back", "Back to snapshots", p, false, |this, _, _, cx| {
                    this.saved_backup.creating = false;
                    cx.notify();
                }, cx))));
    }
    if let Some(target) = &model.verified {
        body = body.child(panel(p)
            .child(heading("Restore verified", p))
            .child(label(typography::path_label(target), p.muted))
            .child(label("Restored files were checked against the selected snapshot. This does not show whether the original backup omitted unreadable files.", p.muted)));
    }
    if let Some(target) = model.review_target() {
        return body.child(panel(p)
            .child(heading("Review restore", p))
            .child(label("EXACT SNAPSHOT ID", p.dim))
            .child(label(model.review_snapshot().unwrap_or_default().to_owned(), p.text))
            .child(label("NEW DESTINATION", p.dim))
            .child(label(typography::path_label(target), p.text))
            .child(label("Pira holds the reviewed destination open and verifies restored files. Existing destinations and changed folders are refused.", p.muted))
            .child(div().flex().flex_wrap().gap_2()
                .child(action("backup-confirm", "Restore and verify", p, true, |this, _, _, cx| this.run_backup_restore(cx), cx))
                .child(action("backup-dismiss", "Back to snapshots", p, false, |this, _, _, cx| { this.saved_backup.dismiss_review(); cx.notify(); }, cx))));
    }
    if model.busy.is_some() {
        return body;
    }
    if let Some(id) = &model.selected {
        body = body.child(panel(p)
            .child(heading("Restore to a separate folder", p))
            .child(label(format!("SELECTED SNAPSHOT · {}", &id[..12]), p.dim))
            .when(!pira_core::backup::supports_pinned_restore(), |section| section.child(
                label("Safe verified restore currently requires Linux. You can still browse snapshots here.", p.muted)
            ))
            .when(pira_core::backup::supports_pinned_restore(), |section| section
                .child(label("Enter a new folder path inside an existing owned parent without links or shared-write permissions.", p.muted))
                .child(model.target.clone())
                .when(editable && model.possible_target(cx), |section| section.child(
                    action("backup-review", "Review restore", p, true, |this, _, _, cx| this.review_backup_restore(cx), cx)
                ))));
    }
    if let Some(snapshots) = &model.results {
        let pages = snapshots.len().div_ceil(PAGE_SIZE);
        let mut listing = panel(p)
            .child(heading(format!("{} snapshots found", snapshots.len()), p))
            .child(label("Listing confirms these snapshots exist. It does not verify stored data or prove every source file was backed up.", p.muted));
        for (index, snapshot) in snapshots
            .iter()
            .enumerate()
            .skip(model.page * PAGE_SIZE)
            .take(PAGE_SIZE)
        {
            let selected = model.selected.as_deref() == Some(&snapshot.id);
            let id = snapshot.id.clone();
            let selection_description = format!("Snapshot: {id}");
            let browse_id = snapshot.id.clone();
            listing = listing.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(p.border))
                    .pt_2()
                    .child(label(
                        format!("{}  ·  {}", &snapshot.id[..12], snapshot.time),
                        p.text,
                    ))
                    .when(editable, |row| {
                        row.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    named_action(
                                        ("backup-snapshot-browse", index),
                                        "Browse snapshot",
                                        format!("Browse snapshot: {browse_id}"),
                                        p,
                                        false,
                                        move |this, _, window, cx| {
                                            this.open_snapshot_browser(
                                                browse_id.clone(),
                                                index,
                                                window,
                                                cx,
                                            );
                                        },
                                        cx,
                                    )
                                    .track_focus(&model.browse_row_focus[index % PAGE_SIZE]),
                                )
                                .child(
                                    named_action(
                                        ("backup-snapshot", index),
                                        if selected {
                                            "Selected"
                                        } else {
                                            "Select snapshot"
                                        },
                                        if selected {
                                            "Selected"
                                        } else {
                                            "Select snapshot"
                                        },
                                        p,
                                        selected,
                                        move |this, _, _, cx| {
                                            if this.saved_backup.browser.is_none()
                                                && this.saved_backup.busy.is_none()
                                            {
                                                this.saved_backup.selected = Some(id.clone());
                                                this.saved_backup.notice = None;
                                                this.saved_backup.verified = None;
                                                cx.notify();
                                            }
                                        },
                                        cx,
                                    )
                                    .aria_description(selection_description),
                                ),
                        )
                    }),
            );
        }
        if editable && pages > 1 {
            listing = listing.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(model.page > 0, |row| {
                        row.child(action(
                            "backup-prev",
                            "Previous",
                            p,
                            false,
                            |this, _, _, cx| {
                                this.saved_backup.page = this.saved_backup.page.saturating_sub(1);
                                cx.notify();
                            },
                            cx,
                        ))
                    })
                    .child(label(
                        format!("Page {} of {}", model.page + 1, pages),
                        p.muted,
                    ))
                    .when(model.page + 1 < pages, |row| {
                        row.child(action(
                            "backup-next",
                            "Next",
                            p,
                            false,
                            move |this, _, _, cx| {
                                this.saved_backup.page =
                                    (this.saved_backup.page + 1).min(pages - 1);
                                cx.notify();
                            },
                            cx,
                        ))
                    }),
            );
        }
        body = body.child(listing);
    }
    body
}

fn catalog_store_privacy() -> &'static str {
    if cfg!(unix) {
        "Use a parent folder you control. The new store is created without group or other access."
    } else {
        "Use a parent only your account can access. The new store inherits that parent's permissions; Pira does not set or verify them."
    }
}

fn saved_catalog_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let model = &this.saved_catalog;
    let ready = !model.pending
        && model.rules_loading.is_none()
        && model.refreshing.is_none()
        && !this.picker_open
        && !model.store_pending;
    let editable = ready && !model.store_form;
    let mut paths = panel(p)
        .child(heading("Find files without scanning again", p).id("catalog-workflow-title").role(Role::Heading).aria_label("Find files without scanning again"))
        .child(label("Catalog keeps a private index of file names, paths, sizes and categories so you can search it later. Space history tracks only totals; neither is a backup of your files.", p.muted));
    for (store, title, hint, location, id, button) in [
        (
            false,
            "1 · Folder to index",
            "The folder or drive whose files you want to search later.",
            model.root.as_deref(),
            "catalog-root",
            "Choose indexed folder",
        ),
        (
            true,
            "2 · Catalog storage",
            "A private folder where Pira saves its search index. Prefer a separate location.",
            model.store.as_deref(),
            "catalog-store",
            "Choose private store",
        ),
    ] {
        let row = div()
            .flex()
            .flex_col()
            .gap_2()
            .pt_3()
            .border_t_1()
            .border_color(rgb(p.border))
            .child(
                label(title, p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .id(if store {
                        "catalog-store-step"
                    } else {
                        "catalog-folder-step"
                    })
                    .role(Role::Heading)
                    .aria_label(title),
            )
            .child(label(hint, p.muted))
            .child(label(
                location
                    .map(typography::path_label)
                    .unwrap_or_else(|| "Not selected".into()),
                p.text,
            ))
            .when(editable, |slot| {
                slot.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(action(
                            id,
                            button,
                            p,
                            location.is_none() && (!store || model.root.is_some()),
                            move |this, _, _, cx| this.choose_catalog_location(store, cx),
                            cx,
                        ))
                        .when(!store, |row| {
                            row.when_some(
                                this.scan.as_ref().filter(|scan| {
                                    model.root.as_deref() != Some(scan.root.as_path())
                                }),
                                |row, scan| {
                                    let shown = scan.root.clone();
                                    row.child(action(
                                        "catalog-use-scan-folder",
                                        "Use current scan folder",
                                        p,
                                        false,
                                        move |this, _, _, cx| {
                                            this.use_catalog_scan_root(&shown, cx)
                                        },
                                        cx,
                                    ))
                                },
                            )
                        })
                        .when(store && model.root.is_some(), |row| {
                            row.child(action(
                                "catalog-store-open",
                                "New private store",
                                p,
                                false,
                                |this, _, _, cx| this.open_catalog_store_form(cx),
                                cx,
                            ))
                        }),
                )
            });
        paths = paths.child(row);
    }
    if model.root.is_none() || model.store.is_none() {
        paths = paths.child(label("Choose a folder and its index storage. Next, search an existing index or review a scan to build one.", p.muted));
    }
    let mut body = div().flex().flex_col().gap_4().child(paths);
    if let Some(notice) = model.store_notice {
        body = body.child(panel(p).child(label(notice, p.text)));
    }
    if model.store_pending {
        return body.child(panel(p).child(label("Creating one empty folder…", p.muted)));
    }
    if let Some((path, root)) = model.reviewed_store() {
        return body.child(
            panel(p)
                .child(heading("Review new catalog store", p))
                .child(label("NEW FOLDER", p.dim))
                .child(label(typography::path_label(path), p.text))
                .child(label("INDEXED FOLDER", p.dim))
                .child(label(typography::path_label(root), p.text))
                .child(label(
                    "Only this new folder will be created. No index or scan starts here.",
                    p.muted,
                ))
                .child(label(catalog_store_privacy(), p.muted))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(action(
                            "catalog-store-create",
                            "Create empty store",
                            p,
                            true,
                            |this, _, _, cx| this.create_reviewed_catalog_store(cx),
                            cx,
                        ))
                        .child(action(
                            "catalog-store-edit",
                            "Back to path",
                            p,
                            false,
                            |this, _, _, cx| {
                                this.saved_catalog.edit_store_review();
                                cx.notify();
                            },
                            cx,
                        )),
                ),
        );
    }
    if model.store_form {
        return body.child(panel(p)
            .child(heading("New catalog store", p))
            .child(label("Enter the full path to a new folder under an existing parent. Pira will not open or change an existing item.", p.muted))
            .child(label(catalog_store_privacy(), p.muted))
            .child(model.store_input.clone())
            .child(div().flex().flex_wrap().gap_2()
                .when(model.can_review_store(cx), |row| row.child(action(
                    "catalog-store-review", "Review new store", p, true,
                    |this, _, _, cx| this.review_new_catalog_store(cx), cx)))
                .child(action("catalog-store-cancel", "Cancel", p, false,
                    |this, _, _, cx| { this.saved_catalog.close_store_form(); this.saved_catalog.store_notice = None; cx.notify(); }, cx))));
    }
    if model.root.is_none() || model.store.is_none() {
        return body;
    }
    let mut filters = div().flex().flex_wrap().gap_2();
    for (id, (category, title)) in [
        (None, "All types"),
        (Some(Category::Document), "Documents"),
        (Some(Category::Image), "Images"),
        (Some(Category::Video), "Video"),
        (Some(Category::Audio), "Audio"),
        (Some(Category::Archive), "Archives"),
        (Some(Category::Source), "Source"),
        (Some(Category::Executable), "Executables"),
        (Some(Category::Temporary), "Temporary"),
        (
            Some(Category::AiModel),
            table_order::category_label(Category::AiModel),
        ),
        (
            Some(Category::Compiled),
            table_order::category_label(Category::Compiled),
        ),
        (
            Some(Category::Font),
            table_order::category_label(Category::Font),
        ),
        (
            Some(Category::Data),
            table_order::category_label(Category::Data),
        ),
        (
            Some(Category::DiskImage),
            table_order::category_label(Category::DiskImage),
        ),
        (Some(Category::Other), "Other"),
    ]
    .into_iter()
    .enumerate()
    {
        filters = filters.child(action(
            ("catalog-type", id),
            title,
            p,
            model.category == category,
            move |this, _, _, cx| {
                let model = &mut this.saved_catalog;
                if !model.pending && model.rules_loading.is_none() && model.refreshing.is_none() {
                    model.category = category;
                    model.result = None;
                    cx.notify();
                }
            },
            cx,
        ));
    }
    let mut sizes = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(label("Size", p.dim).w(px(55.)));
    for (index, (bounds, title)) in [
        ((None, None), "Any size"),
        ((None, Some(1024 * 1024 - 1)), "Under 1 MiB"),
        ((Some(100 * 1024 * 1024), None), "100 MiB+"),
        ((Some(1024 * 1024 * 1024), None), "1 GiB+"),
    ]
    .into_iter()
    .enumerate()
    {
        sizes = sizes.child(action(
            ("catalog-size", index),
            title,
            p,
            model.size_bounds == bounds,
            move |this, _, _, cx| {
                let model = &mut this.saved_catalog;
                if !model.pending && model.rules_loading.is_none() && model.refreshing.is_none() {
                    model.size_bounds = bounds;
                    model.result = None;
                    cx.notify();
                }
            },
            cx,
        ));
    }
    let mut orders = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(label("Order", p.dim).w(px(55.)));
    for (index, (order, title)) in [
        (pira_core::catalog::SearchOrder::Largest, "Largest first"),
        (pira_core::catalog::SearchOrder::Smallest, "Smallest first"),
        (pira_core::catalog::SearchOrder::Path, "Path A–Z"),
    ]
    .into_iter()
    .enumerate()
    {
        orders = orders.child(action(
            ("catalog-order", index),
            title,
            p,
            model.order == order,
            move |this, _, _, cx| {
                let model = &mut this.saved_catalog;
                if !model.pending && model.rules_loading.is_none() && model.refreshing.is_none() {
                    model.order = order;
                    model.result = None;
                    cx.notify();
                }
            },
            cx,
        ));
    }
    let search = panel(p).child(heading("Search saved files", p))
        .child(model.query.clone())
        .child(filters)
        .child(sizes)
        .child(orders)
        .child(div().flex().flex_wrap().gap_2()
            .child(action("catalog-persian", if model.persian { "Persian matching: on" } else { "Persian matching: off" }, p, false,
                |this, _, _, cx| {
                    let model = &mut this.saved_catalog;
                    if !model.pending && model.rules_loading.is_none() && model.refreshing.is_none() {
                        model.persian = !model.persian;
                        model.result = None;
                        cx.notify();
                    }
                }, cx))
            .when(ready, |row| row.child(action("catalog-search", "Search catalog", p, true, |this, _, _, cx| this.query_saved_catalog(cx), cx)))
            .when(model.pending, |row| row.child(label("Reading saved index…", p.muted))))
        .when(model.pending, |card| card.child(operation_progress::unknown("catalog-query-progress", "Reading saved index", p, this.motion && !cx.reduce_motion())))
        .child(label("Read-only search. The latest saved snapshot is filtered and ordered before the 50-result limit.", p.muted));
    let mut refresh = panel(p).child(heading("Refresh this index", p)).child(label(
        "Scans the selected folder only when you confirm. Saves relative names, categories and sizes in the private store, not file contents.",
        p.muted,
    ));
    if let Some(cancel) = &model.refreshing {
        let stopping = cancel.load(std::sync::atomic::Ordering::Relaxed);
        let progress = model
            .refresh_activity
            .as_ref()
            .map(|active| active.progress)
            .unwrap_or_default();
        let phase = if stopping {
            "Cancelling refresh…"
        } else if progress.committing {
            "Saving completed index…"
        } else if progress.building_index {
            "Building search index…"
        } else {
            "Scanning selected folder…"
        };
        let counts = format!(
            "{} {} found · {}",
            progress.files_staged,
            if progress.files_staged == 1 {
                "file"
            } else {
                "files"
            },
            human_bytes(progress.logical_bytes),
        );
        refresh = refresh
            .child(
                label(phase, p.text)
                    .id("catalog-refresh-phase")
                    .role(Role::Status)
                    .aria_label(phase),
            )
            .child(
                label(counts.clone(), p.muted)
                    .id("catalog-refresh-counts")
                    .role(Role::Group)
                    .aria_label(counts),
            )
            .child(operation_progress::unknown(
                "catalog-refresh-progress",
                phase,
                p,
                this.motion && !cx.reduce_motion() && !stopping,
            ))
            .when(!stopping && !progress.committing, |row| {
                row.child(action(
                    "catalog-refresh-stop",
                    "Cancel refresh",
                    p,
                    false,
                    |this, _, _, cx| this.stop_catalog_refresh(cx),
                    cx,
                ))
            });
    } else if model.rules_loading.is_some() {
        refresh = refresh
            .child(
                label("Reading saved category rules…", p.text)
                    .id("catalog-rules-loading")
                    .role(Role::Status)
                    .aria_label("Reading saved category rules"),
            )
            .child(operation_progress::unknown(
                "catalog-rules-progress",
                "Reading saved category rules",
                p,
                this.motion && !cx.reduce_motion(),
            ));
    } else if ready && model.refresh_confirm {
        refresh = refresh.child(label(
            "The previous index is replaced only when a complete scan succeeds.",
            p.text,
        ));
        if let Some(rules) = &model.refresh_rules {
            refresh = refresh.child(label(
                "Apply these exact saved rules to the new catalog only. They will not change Cleanup or the regular scan.",
                p.muted,
            ));
            let mut chips = div().flex().flex_wrap().gap_2();
            for (i, rule) in rules.rules().iter().enumerate() {
                let title = format!(
                    ".{} → {}",
                    rule.suffix(),
                    table_order::category_label(rule.category())
                );
                chips = chips.child(
                    div()
                        .id(("catalog-review-rule", i))
                        .role(Role::Group)
                        .aria_label(title.clone())
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(p.border))
                        .px_2()
                        .py_1()
                        .child(label(title, p.text)),
                );
            }
            refresh = refresh.child(chips);
        } else {
            refresh = refresh.child(label("Use built-in categories.", p.muted));
        }
        refresh = refresh.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(action(
                    "catalog-refresh-confirm",
                    "Scan and save index",
                    p,
                    true,
                    |this, _, _, cx| this.start_catalog_refresh(cx),
                    cx,
                ))
                .child(action(
                    "catalog-refresh-dismiss",
                    "Not now",
                    p,
                    false,
                    |this, _, _, cx| {
                        this.saved_catalog.dismiss_refresh_review();
                        cx.notify();
                    },
                    cx,
                )),
        );
    } else if ready {
        let choices = div().flex().flex_wrap().gap_2().child(action(
            "catalog-refresh-review",
            "Review refresh",
            p,
            true,
            |this, _, _, cx| {
                this.saved_catalog.dismiss_refresh_review();
                this.saved_catalog.refresh_confirm = true;
                this.saved_catalog.refresh_result = None;
                this.catalog_scroll.set_offset(gpui::point(px(0.), px(0.)));
                cx.notify();
            },
            cx,
        ));
        #[cfg(target_os = "linux")]
        let choices = choices.child(action(
            "catalog-review-rules",
            "Review with saved rules",
            p,
            false,
            |this, _, _, cx| this.review_catalog_rules(cx),
            cx,
        ));
        refresh = refresh.child(choices);
    }
    if let Some(message) = model.rules_notice {
        refresh = refresh.child(
            label(message, p.text)
                .id("catalog-rules-notice")
                .role(Role::Status)
                .aria_label(message),
        );
    }
    if let Some(outcome) = &model.refresh_result {
        let message = match outcome {
            Ok(summary) => format!("Index updated · {} files", summary.entries),
            Err(error) => error.clone(),
        };
        refresh = refresh.child(
            label(message.clone(), p.text)
                .id("catalog-refresh-result")
                .role(Role::Status)
                .aria_label(message),
        );
    }
    // A deliberate refresh review is a task, not a hidden panel below the
    // search results. Keep the decision near the selected locations.
    body = if model.refresh_confirm || model.rules_loading.is_some() || model.refreshing.is_some() {
        body.child(refresh).child(search)
    } else {
        body.child(search).child(refresh)
    };
    match &model.result {
        None => body,
        Some(Err(error)) => body.child(
            panel(p)
                .child(heading("Could not search the saved index", p))
                .child(label(
                    "Check the selected source and private store, then search again.",
                    p.text,
                ))
                .child(label(
                    format!("Details: {}", typography::path_label(Path::new(error))),
                    p.muted,
                )),
        ),
        Some(Ok((root, result))) => {
            let summary = &result.summary;
            let caption = format!(
                "{} shown · {} indexed",
                result.matches.len(),
                summary.entries
            );
            let mut list = panel(p)
                .child(
                    heading(caption.clone(), p)
                        .id("catalog-result-count")
                        .role(Role::Heading)
                        .aria_label(caption),
                )
                .child(label(
                    format!(
                        "Last refresh: {}",
                        indexed_modified(u64::try_from(summary.indexed_unix_secs).ok())
                    ),
                    p.dim,
                ))
                .when(summary.truncated || summary.error_count != 0, |card| {
                    card.child(label(
                        format!(
                            "Partial index · {} scan errors{}",
                            summary.error_count,
                            if summary.truncated {
                                " · scan limit reached"
                            } else {
                                ""
                            }
                        ),
                        p.text,
                    ))
                });
            // Catalog snapshots may be explicitly categorized by CLI or a
            // saved rule set; never label those rows as current built-in hints.
            if let Some(provenance) = summary.category_rules.as_ref() {
                let count = provenance.rules.len();
                list = list.child(label(format!(
                    "User rules at last refresh · {count} {}",
                    if count == 1 { "rule" } else { "rules" }
                ), p.text).id("catalog-category-provenance").role(Role::Status).aria_label(format!("User rules at last refresh: {count}")))
                    .child(label("These categories use the rules saved with this index, not current preferences.", p.muted));
            }
            list = list.child(label("File type hints are retained from the last index refresh; they may differ from a new scan.", p.muted));
            if result.matches.is_empty() {
                let message = if summary.entries == 0 {
                    "No files in this saved index. Review the source folder, then refresh the index."
                } else {
                    "No saved files match. Change the search or filters, then select Search catalog."
                };
                list = list.child(
                    label(message, p.muted)
                        .id("catalog-empty-results")
                        .role(Role::Status)
                        .aria_label(message),
                );
            }
            for (i, hit) in result.matches.iter().enumerate() {
                list = list.child(
                    div()
                        .id(("catalog-result-row", i))
                        .role(Role::Group)
                        .aria_label(format!(
                            "Saved file: {}",
                            typography::path_label(Path::new(&hit.relative_path))
                        ))
                        .aria_description(human_bytes(hit.logical_bytes))
                        .flex()
                        .items_center()
                        .gap_3()
                        .py_2()
                        .border_b_1()
                        .border_color(rgb(p.border))
                        .child(div().min_w_0().flex_1().child(file_row(
                            Path::new(&hit.relative_path),
                            table_order::category_label(hit.category).into(),
                            hit.logical_bytes,
                            p,
                        )))
                        .when_some(
                            catalog_clipboard_path(root, &hit.relative_path),
                            |row, path| {
                                row.child(named_action(
                                    ("catalog-copy", i),
                                    "Copy path",
                                    format!(
                                        "Copy path: {}",
                                        typography::path_label(Path::new(&hit.relative_path))
                                    ),
                                    p,
                                    false,
                                    move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            path.clone(),
                                        ));
                                        this.message = "Original catalog path copied.".into();
                                        cx.notify();
                                    },
                                    cx,
                                ))
                            },
                        ),
                );
            }
            body.child(list)
        }
    }
}

fn cargo_recovery_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    use crate::workspace::{RecoveryAction, RecoveryOutcome};
    let mut card = panel(p).child(heading("Cargo quarantine & recovery", p));
    if !cfg!(target_os = "linux") {
        return card.child(label("This tool is available only on Linux.", p.muted));
    }
    let Some(root) = this.root.clone() else {
        return card.child(label("Open a Cargo project folder first.", p.muted));
    };
    card = card
        .child(label("Review one generated .d file in target/debug. Moving it does not free disk space or delete it.", p.muted))
        .child(label(typography::path_label(&root), p.dim).truncate())
        .child(label("Artifact filename", p.text))
        .child(this.cargo_name.clone());
    let name = this.cargo_name.read(cx).query().trim().to_owned();
    if this.recovery_pending {
        return card.child(label("Working…", p.muted));
    }
    if !name.is_empty() {
        let path = root.clone();
        let name = name.clone();
        card = card.child(action(
            "cargo-review",
            "Review artifact",
            p,
            false,
            move |this, _, _, cx| {
                this.recover_cargo(path.clone(), RecoveryAction::Review(name.clone()), cx);
            },
            cx,
        ));
    }
    if let Some((path, outcome)) = &this.recovery_result {
        match outcome {
            RecoveryOutcome::Review {
                name: reviewed,
                token,
                bytes,
            } if path == &root && reviewed == &name => {
                let path = path.clone();
                let operation = RecoveryAction::Quarantine(name, token.clone(), *bytes);
                card = card
                    .child(label(
                        format!(
                            "Eligible: {} · Moved: 0 B · Reclaimed: 0 B",
                            human_bytes(*bytes)
                        ),
                        p.text,
                    ))
                    .child(action(
                        "cargo-apply",
                        "Move to quarantine",
                        p,
                        true,
                        move |this, _, _, cx| {
                            this.recover_cargo(path.clone(), operation.clone(), cx);
                        },
                        cx,
                    ));
            }
            RecoveryOutcome::Quarantined { receipt, bytes } => {
                let copy = receipt.clone();
                card = card
                    .child(label(
                        format!(
                            "Moved to quarantine: {} · Reclaimed: 0 B",
                            human_bytes(*bytes)
                        ),
                        p.text,
                    ))
                    .child(
                        label(
                            format!("Receipt for {}", typography::path_label(path)),
                            p.muted,
                        )
                        .truncate(),
                    )
                    .child(action(
                        "cargo-copy-receipt",
                        "Copy recovery receipt",
                        p,
                        false,
                        move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            this.message = "Recovery receipt copied.".into();
                            cx.notify();
                        },
                        cx,
                    ));
                if path == &root {
                    let path = path.clone();
                    let operation = RecoveryAction::Restore(receipt.clone());
                    card = card.child(action(
                        "cargo-undo",
                        "Restore quarantined file",
                        p,
                        false,
                        move |this, _, _, cx| {
                            this.recover_cargo(path.clone(), operation.clone(), cx);
                        },
                        cx,
                    ));
                }
            }
            RecoveryOutcome::Restored if path == &root => {
                card = card.child(label(
                    "File restored. Refresh the scan to update the file list.",
                    p.text,
                ));
            }
            _ => {}
        }
    }
    card = card
        .child(label(
            "Restore after reopening: select the same project and paste its receipt.",
            p.muted,
        ))
        .child(this.cargo_receipt.clone());
    let receipt = this.cargo_receipt.read(cx).query().trim().to_owned();
    if !receipt.is_empty() {
        let path = root.clone();
        let operation = RecoveryAction::Restore(receipt);
        card = card.child(action(
            "cargo-restore-receipt",
            "Restore from receipt",
            p,
            false,
            move |this, _, _, cx| {
                this.recover_cargo(path.clone(), operation.clone(), cx);
            },
            cx,
        ));
    }
    if let Some((path, error)) = &this.recovery_error
        && path == &root
    {
        card = card.child(label(error.clone(), p.text));
    }
    card
}

fn step_file_history(
    this: &mut Workspace,
    direction: FolderStep,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if this.folder_trail.can_step(direction) {
        // The focused folder row or disappearing nav button may be replaced.
        // Search is stable and must remain editable across a history step.
        if !this.file_query.read(cx).focus_handle(cx).is_focused(window) {
            window.focus(&this.focus, cx);
        }
        this.step_files_folder(direction, cx);
    }
}

fn explorer_navigation_button(
    group: &tooltip_group::TooltipGroup,
    id: &'static str,
    text: &'static str,
    enabled: bool,
    p: Palette,
    handler: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let button = div()
        .id(id)
        .h(px(34.))
        .px_2()
        .flex_none()
        .flex()
        .items_center()
        .rounded(px(6.))
        .border_1()
        .border_color(transparent_black())
        .child(label(text, p.text));
    if enabled {
        let detail = match id {
            "files-folder-back" | "files-live-history-back" => "Previous folder",
            "files-folder-forward" | "files-live-history-forward" => "Next folder",
            "files-folder-up" | "files-live-up" => "Parent folder",
            "files-folder-root" => "Scanned root folder",
            _ => text,
        };
        group.tip(
            button
                .role(gpui::Role::Button)
                .aria_label(text)
                .aria_description(detail)
                .tab_index(0)
                .focus_visible(move |s| s.border_color(rgb(p.focus)))
                .hover(move |s| s.bg(rgb(p.active)))
                .cursor_pointer()
                .on_click(cx.listener(handler)),
            detail,
            p,
        )
    } else {
        button.opacity(0.46)
    }
}

fn folder_toolbar(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> gpui::Stateful<Div> {
    this.folder_tooltips.track(
        div()
            .id("files-navigation-hint-group")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(explorer_navigation_button(
                &this.folder_tooltips,
                "files-folder-back",
                "Back",
                this.folder_trail.can_step(FolderStep::Back),
                p,
                |this, _, window, cx| step_file_history(this, FolderStep::Back, window, cx),
                cx,
            ))
            .child(explorer_navigation_button(
                &this.folder_tooltips,
                "files-folder-forward",
                "Forward",
                this.folder_trail.can_step(FolderStep::Forward),
                p,
                |this, _, window, cx| step_file_history(this, FolderStep::Forward, window, cx),
                cx,
            )),
    )
}

fn folder_browser(
    this: &Workspace,
    scan: &Scan,
    p: Palette,
    cx: &Context<Workspace>,
) -> gpui::Stateful<Div> {
    let path = this.folder_path.as_deref();
    let current = path
        .filter(|path| !path.as_os_str().is_empty())
        .map_or_else(|| scan.root.clone(), |path| scan.root.join(path));
    let current = typography::path_label(&current);
    let toolbar = folder_toolbar(this, p, cx)
        .child(explorer_navigation_button(
            &this.folder_tooltips,
            "files-folder-up",
            "↑ Up",
            path.and_then(Path::parent).is_some(),
            p,
            |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.files_folder_up(cx);
            },
            cx,
        ))
        .child(
            div()
                .id("files-address")
                .role(gpui::Role::Group)
                .aria_label(format!("Indexed location: {current}"))
                .h(px(34.))
                .flex()
                .items_center()
                .gap_2()
                .min_w(px(110.))
                .flex_1()
                .border_1()
                .border_color(rgb(p.border))
                .rounded(px(6.))
                .px_2()
                .bg(rgb(p.panel))
                .tooltip({
                    let current = current.clone();
                    move |_, cx| {
                        cx.new(|_| FullPathTip {
                            value: current.clone(),
                            palette: p,
                        })
                        .into()
                    }
                })
                .child(sidebar_icon::icon(Page::Files, p.muted))
                .child(
                    label(current, p.text)
                        .font(typography::mono())
                        .min_w_0()
                        .truncate(),
                ),
        )
        .when(
            path.is_some_and(|path| !path.as_os_str().is_empty()),
            |bar| {
                bar.child(explorer_navigation_button(
                    &this.folder_tooltips,
                    "files-folder-root",
                    "Root",
                    true,
                    p,
                    |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        this.set_files_folder(Some(Default::default()), cx);
                    },
                    cx,
                ))
            },
        )
        .child(explorer_navigation_button(
            &this.folder_tooltips,
            if path.is_some() {
                "all-scanned-files"
            } else {
                "browse-folders"
            },
            if path.is_some() {
                "All files"
            } else {
                "Folders"
            },
            true,
            p,
            |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.set_files_folder(this.folder_path.is_none().then(Default::default), cx);
            },
            cx,
        ))
        .child(file_location_menu::render(
            this,
            path.unwrap_or_else(|| Path::new("")),
            p,
            cx,
        ));
    #[cfg(target_os = "linux")]
    let toolbar = toolbar.when(live_browse::has_entry_status(this), |toolbar| {
        toolbar.child(live_browse::entry_status(this, p))
    });
    toolbar
}

fn indexed_folder_row(
    path: &Path,
    bytes: u64,
    index: usize,
    metrics: files_interactions::ColumnMetrics,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let name = path.file_name().map_or(path, Path::new);
    let target = path.to_owned();
    let surface = files_interactions::indexed_row_surface(
        explorer_name_cell(name, true, p),
        "Folder".into(),
        "Folder".into(),
        bytes,
        metrics,
        p,
    )
    .id(("indexed-folder", index))
    .role(gpui::Role::Button)
    .aria_label(format!("Open folder {}", typography::path_label(name)))
    .tab_index(0)
    .focus_visible(move |style| style.bg(rgb(p.active)).border_color(rgb(p.focus)))
    .cursor_pointer()
    .hover(move |style| style.bg(rgb(p.active)))
    .child(indexed_modified_cell(
        ("folder-modified", index),
        None,
        metrics.modified,
        p,
    ))
    .child(div().w(px(72.)).flex_none().child(label("›", p.muted)))
    .on_click(cx.listener(move |this, _, window, cx| {
        window.focus(&this.focus, cx);
        this.set_files_folder(Some(target.clone()), cx);
    }));
    files_interactions::indexed_row_frame(surface)
}

fn subfolder_toggle(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> impl IntoElement {
    let included = this.include_subfolders;
    div()
        .id("include-subfolders")
        .role(gpui::Role::Switch)
        .aria_label("Include subfolders")
        .aria_description(
            "Show indexed files in this folder and its descendants, without scanning.",
        )
        .aria_toggled(if included {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .tab_index(0)
        .h(px(30.))
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(if included { p.focus } else { p.border }))
        .when(included, |button| button.bg(rgb(p.active)))
        .focus_visible(move |s| s.border_color(rgb(p.focus)))
        .hover(move |s| s.bg(rgb(p.active)))
        .cursor_pointer()
        .on_click(cx.listener(|this, _, _, cx| this.toggle_file_subfolders(cx)))
        .child(label("Include subfolders", p.text).font_weight(FontWeight::SEMIBOLD))
        .child(label(if included { "On" } else { "Off" }, p.muted))
}

fn files_toolbar(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> impl IntoElement {
    let query_has_text = !this.file_query.read(cx).query().is_empty();
    let category = this
        .file_category
        .map_or("All categories", table_order::category_label);
    let category_toggle = div()
        .id("toggle-file-categories")
        .role(gpui::Role::Button)
        .aria_label("Filter files by category")
        .aria_description(category)
        .aria_expanded(this.categories_open)
        .track_focus(&this.category_focus)
        .tab_index(0)
        .h(px(34.))
        .flex_none()
        .flex()
        .items_center()
        .rounded(px(7.))
        .px_3()
        .border_1()
        .border_color(rgb(if this.categories_open {
            p.focus
        } else {
            p.border
        }))
        .focus_visible(move |s| s.border_color(rgb(p.focus)))
        .hover(move |s| s.bg(rgb(p.active)))
        .cursor_pointer()
        .text_size(px(13.))
        .child(if this.categories_open {
            format!("{category} – Hide")
        } else {
            format!("{category} ▾")
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.categories_open = !this.categories_open;
            cx.notify();
        }));
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .gap_2()
                .items_center()
                .child(div().flex_1().min_w_0().child(this.file_query.clone()))
                .when(query_has_text, |row| {
                    row.child(action(
                        "clear-file-search",
                        "Clear",
                        p,
                        false,
                        |this, _, window, cx| {
                            this.clear_file_search(window, cx);
                            window.focus(&this.file_query.read(cx).focus_handle(cx), cx);
                        },
                        cx,
                    ))
                })
                .child(category_toggle),
        )
        .when(
            this.folder_path.is_some() || this.file_size_band.is_some() || this.unclassified_filter,
            |bar| {
                bar.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .when(this.folder_path.is_some(), |filters| {
                            filters.child(subfolder_toggle(this, p, cx))
                        })
                        .when_some(this.file_size_band, |filters, band| {
                            filters.child(size_distribution::active_filter(this, band, p, cx))
                        })
                        .when(this.unclassified_filter, |filters| {
                            filters.child(storage_purpose::active_filter(this, p, cx))
                        }),
                )
            },
        )
        .when(this.categories_open, |bar| {
            bar.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(category_chip(None, this.file_category.is_none(), p, cx))
                    .children(CATEGORIES.into_iter().map(|category| {
                        category_chip(Some(category), this.file_category == Some(category), p, cx)
                    })),
            )
        })
}

fn sort_header<C: Copy + Eq + 'static>(
    columns: &[(C, &'static str, Option<f32>, bool)],
    id: &'static str,
    order: &TableOrder<C>,
    controls: (&[gpui::FocusHandle], Option<gpui::AnyElement>, f32),
    p: Palette,
    change_sort: fn(&mut Workspace, C, &mut Context<Workspace>),
    cx: &Context<Workspace>,
) -> Div {
    let (focus_handles, mut first_prefix, gap) = controls;
    let mut header = div()
        .flex()
        .items_center()
        .gap(px(gap))
        .pb_1()
        .border_b_1()
        .border_color(rgb(p.border));
    for (index, (column, title, width, right_aligned)) in columns.iter().copied().enumerate() {
        let selected = order.column == column && order.direction != Direction::Original;
        let arrow = match (selected, order.direction) {
            (false, _) | (true, Direction::Original) => "↕",
            (true, Direction::Ascending) => "↑",
            (true, Direction::Descending) => "↓",
        };
        let state = match (selected, order.direction) {
            (false, _) | (true, Direction::Original) => "not sorted",
            (true, Direction::Ascending) => "ascending",
            (true, Direction::Descending) => "descending",
        };
        let focus = focus_handles[index].clone();
        let click_focus = focus.clone();
        let a11y_focus = focus.clone();
        let entity = cx.weak_entity();
        let mut cell = div()
            .id((id, index))
            .role(gpui::Role::Button)
            .aria_label(format!("Sort by {title}: {state}"))
            .track_focus(&focus)
            .key_context("PiraSortHeader")
            .tab_index(0)
            .border_1()
            .border_color(transparent_black())
            .focus_visible(move |style| style.border_color(rgb(p.focus)))
            .rounded(px(5.))
            .flex()
            .items_center()
            .gap_1()
            .px(px(6.))
            .h(px(29.))
            .cursor_pointer()
            .hover(move |style| style.bg(rgb(p.active)))
            .active(|style| style.opacity(0.78))
            .text_size(px(11.))
            .font_weight(if selected {
                FontWeight::BOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(rgb(if selected { p.text } else { p.muted }))
            .child(div().truncate().child(title))
            .child(div().flex_none().child(arrow))
            .on_click(cx.listener(move |workspace, _, window, cx| {
                window.focus(&click_focus, cx);
                change_sort(workspace, column, cx);
            }))
            .on_action(cx.listener(move |workspace, _: &ActivateTableSort, _, cx| {
                change_sort(workspace, column, cx);
                cx.stop_propagation();
            }))
            .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, app| {
                let _ = entity.update(app, |workspace, cx| {
                    window.focus(&a11y_focus, cx);
                    change_sort(workspace, column, cx);
                });
            });
        cell = if let Some(width) = width {
            cell.w(px(width)).flex_none()
        } else {
            cell.flex_1().min_w_0()
        };
        if right_aligned {
            cell = cell.justify_end();
        }
        if index == 0
            && let Some(prefix) = first_prefix.take()
        {
            header = header.child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .child(prefix)
                    .child(cell),
            );
        } else {
            header = header.child(cell);
        }
    }
    header
}

fn compare_row(index: usize, row: &pira_core::compare::Entry, p: Palette) -> gpui::AnyElement {
    let state = table_order::difference_label(&row.difference);
    let size = |bytes: Option<u64>| bytes.map(human_bytes).unwrap_or_else(|| "—".into());
    let sizes = format!("{} / {}", size(row.left_bytes), size(row.right_bytes));
    div()
        .id(("comparison-row", index))
        .role(Role::Group)
        .aria_label(format!(
            "Comparison path {}; {state}; {sizes}",
            typography::path_label(&row.relative_path)
        ))
        .w_full()
        .h(px(38.))
        .flex()
        .items_center()
        .gap_3()
        .border_b_1()
        .border_color(rgb(p.border))
        .child(path_cell(&row.relative_path, p))
        .child(div().w(px(150.)).flex_none().child(label(state, p.muted)))
        .child(
            div()
                .w(px(156.))
                .flex_none()
                .text_right()
                .font(typography::mono())
                .font_features(typography::tabular())
                .child(label(sizes, p.dim)),
        )
        .into_any_element()
}

fn compare_summary(
    this: &Workspace,
    summary: &pira_core::compare::Summary,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    use pira_core::compare::Difference;
    let pair = |stats: &pira_core::compare::GroupSummary| {
        format!(
            "{} / {}",
            human_bytes(stats.first_bytes),
            human_bytes(stats.second_bytes)
        )
    };
    let groups = [
        (
            Difference::LeftOnly,
            "Only first",
            &summary.first_only,
            human_bytes(summary.first_only.first_bytes),
        ),
        (
            Difference::RightOnly,
            "Only second",
            &summary.second_only,
            human_bytes(summary.second_only.second_bytes),
        ),
        (
            Difference::SizeChanged,
            "Different size",
            &summary.different_size,
            pair(&summary.different_size),
        ),
        (
            Difference::SameSizeUnverified,
            "Same size · unverified",
            &summary.same_size_unverified,
            pair(&summary.same_size_unverified),
        ),
    ];
    div()
        .flex()
        .flex_wrap()
        .gap_2()
        .children(groups.into_iter().enumerate().map(
            |(index, (difference, name, stats, detail))| {
                let selected = this.compare_filter == Some(difference);
                let focus = this.compare_filter_focus[index].clone();
                let click_focus = focus.clone();
                let accessibility_focus = focus.clone();
                let entity = cx.weak_entity();
                div()
                    .id(("compare-filter", index))
                    .role(Role::Button)
                    .aria_toggled(if selected {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    })
                    .aria_label(format!(
                        "{name}: {} {}; {detail}",
                        stats.paths,
                        if stats.paths == 1 { "path" } else { "paths" }
                    ))
                    .aria_description(if selected {
                        "Selected. Activate again to show all paths."
                    } else {
                        "Filter the comparison to this status."
                    })
                    .track_focus(&focus)
                    .key_context("PiraCompareFilter")
                    .tab_index(0)
                    .flex_1()
                    .min_w(px(128.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(if selected { p.focus } else { p.border }))
                    .when(selected, |card| card.bg(rgb(p.active)))
                    .focus_visible(move |style| style.border_color(rgb(p.focus)))
                    .hover(move |style| style.bg(rgb(p.active)))
                    .cursor_pointer()
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(caption(name, p))
                    .child(
                        div()
                            .text_size(px(21.))
                            .font(typography::mono())
                            .font_weight(FontWeight::SEMIBOLD)
                            .font_features(typography::tabular())
                            .child(stats.paths.to_string()),
                    )
                    .child(label(detail, p.muted).text_size(px(12.)))
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        window.focus(&click_focus, cx);
                        workspace.toggle_compare_filter(difference, cx);
                    }))
                    .on_action(
                        cx.listener(move |workspace, _: &ActivateCompareFilter, _, cx| {
                            workspace.toggle_compare_filter(difference, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, app| {
                        let _ = entity.update(app, |workspace, cx| {
                            window.focus(&accessibility_focus, cx);
                            workspace.toggle_compare_filter(difference, cx);
                        });
                    })
            },
        ))
}

fn compare_results(
    this: &Workspace,
    report: &pira_core::compare::Report,
    p: Palette,
    cx: &mut Context<Workspace>,
) -> Div {
    let total = report.entries.len();
    let count = this.compare_order.visible_len(total);
    let count_label = if this.compare_filter.is_some() {
        format!("Showing {count} of {total} file paths")
    } else {
        format!("{total} file paths")
    };
    let base = panel(p)
        .child(div().flex().items_center().justify_between().gap_2()
            .child(heading(count_label.clone(), p).id("compare-path-count").role(Role::Status).aria_label(count_label))
            .when(this.compare_filter.is_some(), |bar| bar.child(action(
                "clear-compare-filter", "Show all paths", p, false,
                |workspace, _, window, cx| {
                    if let Some(status) = workspace.compare_filter {
                        use pira_core::compare::Difference;
                        let index = match status {
                            Difference::LeftOnly => 0, Difference::RightOnly => 1,
                            Difference::SizeChanged => 2, Difference::SameSizeUnverified => 3,
                        };
                        window.focus(&workspace.compare_filter_focus[index], cx);
                    }
                    workspace.clear_compare_filter(cx);
                }, cx,
            )))
        )
        .child(label(
            "Metadata only · Logical bytes, first / second. Equal size does not prove equal contents.",
            p.muted,
        ))
        .child(compare_summary(this, &report.summary, p, cx))
        .child(label("Select a status to filter the table.", p.dim))
        .when(this.compare_order.pending, |panel| {
            panel.child(label("Updating comparison…", p.dim).id("compare-update-status").role(Role::Status).aria_label("Updating comparison…"))
                .child(operation_progress::unknown("compare-update-progress", "Updating comparison", p, this.motion && !cx.reduce_motion()))
        });
    if total == 0 {
        return base.child(label("Neither folder contains comparable files.", p.dim));
    }
    if count == 0 {
        return base.child(
            label("No file paths have this status.", p.muted)
                .id("compare-empty-filter")
                .role(Role::Status)
                .aria_label("No file paths have this status."),
        );
    }
    let render_rows = cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
        let Some(rows) = &this.comparison else {
            return Vec::new();
        };
        range
            .filter_map(|i| {
                this.compare_order
                    .visible_index(i)
                    .and_then(|index| rows.entries.get(index).map(|row| (index, row)))
            })
            .map(|(index, row)| compare_row(index, row, p))
            .collect()
    });
    let list = uniform_list("compare-rows", count, render_rows)
        .track_scroll(&this.compare_scroll)
        .flex_1()
        .w_full();
    base.h(px(460.))
        .child(sort_header(
            &[
                (CompareColumn::Path, "RELATIVE PATH", None, false),
                (CompareColumn::Status, "STATUS", Some(150.), false),
                (CompareColumn::Sizes, "FIRST / SECOND", Some(156.), true),
            ],
            "compare-sort",
            &this.compare_order,
            (&this.compare_sort_focus, None, 12.),
            p,
            Workspace::sort_comparison,
            cx,
        ))
        .child(list)
}

#[cfg(not(target_os = "linux"))]
fn duplicate_row(this: &Workspace, index: usize, p: Palette) -> Option<Div> {
    let result = this.duplicates.as_ref()?;
    let group_number = this
        .duplicate_offsets
        .partition_point(|offset| *offset <= index)
        .checked_sub(1)?;
    let group = result.groups.get(group_number)?;
    let within = index - this.duplicate_offsets[group_number];
    let row = div()
        .w_full()
        .h(px(37.))
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .border_b_1()
        .border_color(rgb(p.border));
    Some(if within == 0 {
        row.bg(rgb(p.active))
            .child(heading(format!("Group {:02}", group_number + 1), p))
            .child(label(
                format!(
                    "{} copies · {} each",
                    group.paths.len(),
                    human_bytes(group.bytes_per_file)
                ),
                p.muted,
            ))
    } else {
        let path = group.paths.get(within - 1)?;
        let relative = this
            .scan
            .as_ref()
            .and_then(|scan| path.strip_prefix(&scan.root).ok())
            .unwrap_or(path);
        row.child(
            div()
                .w(px(28.))
                .flex_none()
                .child(label(format!("{:02}", within), p.dim)),
        )
        .child(path_cell(relative, p))
    })
}

#[cfg(not(target_os = "linux"))]
fn duplicate_results(this: &Workspace, p: Palette, cx: &mut Context<Workspace>) -> Option<Div> {
    let data = this.duplicates.as_ref()?;
    if data.cancelled {
        return Some(empty("Search cancelled. No partial results shown.", p));
    }
    let partial = !data.scan_complete || !data.errors.is_empty();
    let heading_text = if partial {
        "Partial results"
    } else {
        "Matching groups"
    };
    let mut section = panel(p).child(heading(
        format!("{} · {}", heading_text, data.groups.len()),
        p,
    ));
    if partial {
        section = section.child(label(
            "Some files could not be checked. These results do not rule out more duplicates.",
            p.text,
        ));
    } else {
        section = section.child(label(
            "Read-only matches. No files are selected or removed.",
            p.dim,
        ));
    }
    if data.groups.is_empty() {
        let detail = if partial {
            "No match found in files checked so far."
        } else {
            "No matching files found."
        };
        return Some(section.child(label(detail, p.muted)));
    }
    let count = this.duplicate_offsets.last().copied().unwrap_or(0);
    let rows = cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
        range
            .filter_map(|index| duplicate_row(this, index, p))
            .collect::<Vec<_>>()
    });
    Some(
        section.h(px(385.)).child(
            uniform_list("duplicate-results", count, rows)
                .flex_1()
                .w_full(),
        ),
    )
}

pub(crate) const STORAGE_PAGES: [Page; 5] = [
    Page::Overview,
    Page::Files,
    Page::Cleanup,
    Page::Duplicates,
    Page::Health,
];
pub(crate) const MORE_PAGES: [Page; 7] = [
    Page::Compare,
    Page::History,
    Page::Catalog,
    Page::Backups,
    Page::Remote,
    Page::Organizer,
    Page::Tools,
];

/// Map a destination to its direct child row including the two section captions.
pub(crate) fn navigation_child_index(page: Page) -> Option<usize> {
    STORAGE_PAGES
        .iter()
        .position(|item| *item == page)
        .map(|index| index + 1)
        .or_else(|| {
            MORE_PAGES
                .iter()
                .position(|item| *item == page)
                .map(|index| index + STORAGE_PAGES.len() + 2)
        })
}

impl Workspace {
    pub(crate) fn reveal_sidebar_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(page) = STORAGE_PAGES
            .into_iter()
            .chain(MORE_PAGES)
            .find(|page| self.navigation_focus[*page as usize].is_focused(window))
        else {
            return;
        };
        let Some(index) = navigation_child_index(page) else {
            return;
        };
        let scroll = &self.navigation_scroll;
        if page == Page::Tools {
            // The terminal row is guaranteed by the scroll rail's actual
            // maximum, independently of stale per-child layout bounds.
            scroll.scroll_to_bottom();
            cx.notify();
            return;
        }
        if let Some(child) = scroll.bounds_for_item(index) {
            let region = scroll.bounds();
            let offset = scroll.offset();
            let top = child.top() + offset.y;
            let bottom = child.bottom() + offset.y;
            if top < region.top() || bottom > region.bottom() {
                // The last row must align inside the clipped viewport, not
                // leave a focused row immediately below it. Top alignment
                // clamps at the real content end and also works in reverse.
                scroll.scroll_to_top_of_item(index);
            }
        } else {
            scroll.scroll_to_item(index);
        }
        cx.notify();
    }

    fn navigate_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != page && !self.add_server_open() && self.compare_scope_dialog.is_none() {
            #[cfg(target_os = "linux")]
            if self.organizer.actions.committing || self.manual_hold.committing {
                return;
            }
            if self.page == Page::Remote {
                self.remote.leave(window, cx);
            }
            if self.page == Page::Catalog {
                self.saved_catalog.dismiss_refresh_review();
                self.saved_catalog.close_store_form();
            }
            if self.page == Page::Backups {
                self.saved_backup.dismiss_review();
            }
            if self.page == Page::Organizer {
                self.organizer.clear_preview();
                #[cfg(target_os = "linux")]
                self.organizer.actions.leave();
            }
            #[cfg(target_os = "linux")]
            if self.page == Page::Cleanup {
                self.manual_hold.leave();
            }
            if self.page == Page::Tools {
                self.leave_optional_tools();
                #[cfg(any(target_os = "linux", windows, target_os = "macos"))]
                self.app_inventory.clear();
            }
            if self.page == Page::History {
                self.space_history.invalidate();
            }
            #[cfg(windows)]
            if self.page == Page::Health {
                self.windows_health.leave();
            }
            #[cfg(target_os = "macos")]
            if self.page == Page::Health {
                self.macos_health.leave();
            }
            #[cfg(target_os = "linux")]
            if self.page == Page::Health {
                self.smart_review.reset_inventory();
                self.smart_discovery.leave();
                self.smart_manual = false;
            }
            #[cfg(target_os = "linux")]
            if self.page == Page::Duplicates {
                self.duplicate_review.reset();
            }
            self.largest_file_menu = None;
            self.file_location_menu_open = false;
            self.file_selection = Default::default();
            #[cfg(target_os = "linux")]
            if self.page == Page::Files {
                self.live_browse.close();
            }
            self.page = page;
            // Both pointer and Ctrl+K navigation keep the active row visible.
            // The two section captions are direct children of the same scroll view.
            if let Some(index) = navigation_child_index(page) {
                self.navigation_scroll.scroll_to_item(index);
            }
            #[cfg(target_os = "linux")]
            if page == Page::Health {
                self.find_smart_devices(cx);
            }
            self.file_inspection = None;
            self.categories_open = false;
            self.motion_epoch = self.motion_epoch.wrapping_add(1);
            cx.notify();
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.modal_open() {
            self.ring_navigation.clear_tips();
            self.file_location_menu_open = false;
        }
        let p = Palette::new(self.dark);
        let viewport = window.viewport_size();
        let compact = viewport.height < px(650.) || viewport.width < px(1024.);
        let nav = div()
            .id("sidebar")
            .w(px(if compact { 185. } else { 208. }))
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(p.side))
            .border_r_1()
            .border_color(rgb(p.border))
            .p(px(if compact { 12. } else { 16. }))
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .h(px(if compact { 42. } else { 50. }))
                    .flex_none()
                    .child(
                        div()
                            .size(px(38.))
                            .flex_none()
                            .bg(rgb(p.button))
                            .text_color(rgb(p.button_text))
                            .rounded(px(9.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .path(crate::brand::MARK)
                                    .size(px(28.))
                                    .text_color(rgb(p.button_text)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(23.))
                                    .line_height(px(26.))
                                    .font_weight(FontWeight::BOLD)
                                    .child("Pira"),
                            )
                            .child(caption(
                                if compact { "STORAGE" } else { "DISK WORKSPACE" },
                                p,
                            )),
                    ),
            )
            .child(div().h(px(if compact { 8. } else { 18. })).flex_none());
        let mut links = div()
            .id("workspace-navigation")
            .role(Role::Navigation)
            .aria_label("Workspace sections")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.navigation_scroll)
            .flex()
            .flex_col()
            .gap_1();
        for (name, pages) in [
            ("STORAGE", STORAGE_PAGES.as_slice()),
            ("MORE TOOLS", MORE_PAGES.as_slice()),
        ] {
            links = links.child(div().flex_none().pt_1().child(caption(name, p)));
            for &page in pages {
                let accessible_workspace = cx.weak_entity();
                links = links.child(
                    div()
                        .id(("nav", page as usize))
                        .role(Role::Button)
                        .aria_label(page.title())
                        .when(self.page == page, |item| {
                            item.aria_description("Current section")
                        })
                        .flex_none()
                        .track_focus(&self.navigation_focus[page as usize])
                        .tab_index(0)
                        .border_1()
                        .border_color(transparent_black())
                        .focus_visible(move |style| style.border_color(rgb(p.focus)))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .h(px(if compact { 32. } else { 36. }))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .bg(rgb(if self.page == page { p.active } else { p.side }))
                        .hover(move |s| s.bg(rgb(p.active)))
                        .when(self.page == page, |row| {
                            row.child(motion::active_marker(self, p.muted, cx))
                        })
                        .child(sidebar_icon::icon(
                            page,
                            if self.page == page { p.text } else { p.muted },
                        ))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(if self.page == page {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .child(page.title()),
                        )
                        .on_key_down(cx.listener(
                            move |this, event: &gpui::KeyDownEvent, window, cx| {
                                if event.keystroke.modifiers.number_of_modifiers() == 0
                                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                                {
                                    this.navigate_page(page, window, cx);
                                    cx.stop_propagation();
                                }
                            },
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.navigate_page(page, window, cx);
                        }))
                        // GPUI's fallback for accessibility Click synthesizes a
                        // pointer event at the node's center. That center can
                        // be outside the clipped sidebar on small displays.
                        // Dispatch the actual navigation action instead.
                        .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, app| {
                            let _ = accessible_workspace.update(app, |this, cx| {
                                if this.quick_start.is_some()
                                    || this.scan_coverage_dialog.is_some()
                                    || this.compare_scope_dialog.is_some()
                                    || this.navigation_palette.is_some()
                                    || this.file_inspection.is_some()
                                    || this.add_server_open()
                                    || this.picker_open
                                {
                                    return;
                                }
                                #[cfg(target_os = "linux")]
                                if this.overview_trash.open() || this.overview_delete.open() {
                                    return;
                                }
                                let previous = this.page;
                                this.navigate_page(page, window, cx);
                                if this.page != previous {
                                    window.focus(&this.focus, cx);
                                }
                            });
                        }),
                );
            }
        }
        // The sidebar has its own scroll rail: compact windows should never
        // hide Tools without a discoverable way to reach it.
        let nav = nav
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(links)
                    .child(files_interactions::named_scrollbar(
                        "navigation-scrollbar",
                        self.navigation_scroll.clone(),
                        p,
                    )),
            )
            .child(appearance_controls::render(
                self,
                if self.page == Page::Remote {
                    "READ-ONLY SFTP"
                } else {
                    "LOCAL & PRIVATE"
                },
                p,
                cx,
            ));
        let files_page = self.page == Page::Files;
        let live_files = files_page && self.browsing_live();
        let files_have_list = files_page && (self.scan.is_some() || live_files);
        let inline_scan = self.scan.is_none()
            && match self.page {
                Page::Overview => self.intro_skipped,
                Page::Files => !live_files,
                Page::Cleanup => !self.hold_panel_active(),
                Page::Duplicates => true,
                Page::Compare => self.root.is_none(),
                _ => false,
            };
        let scan_idle = self.cancel.is_none() && !self.picker_open;
        // Keep one activity surface. Scan-dependent pages get the full live
        // view instead of a blank/disabled placeholder; independent pages
        // retain the compact footer while the worker continues.
        let inline_scan_activity = self.scan_activity.is_some()
            && scan_activity::inline_on_page(self.page, live_files, self.hold_panel_active());
        let mut body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_4()
            .p(px(if compact { 20. } else { 28. }))
            .when(files_page, |body| body.gap_3().p_4())
            .when(files_have_list, |body| body.min_h_0().size_full())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .when(!files_page, |header| {
                                header.child(caption(
                                    if self.page == Page::Remote {
                                        "SFTP / WORKSPACE"
                                    } else {
                                        "LOCAL STORAGE / WORKSPACE"
                                    },
                                    p,
                                ))
                            })
                            .child(reveal(
                                div()
                                    .text_size(px(if compact { 29. } else { 36. }))
                                    .line_height(px(if compact { 35. } else { 42. }))
                                    .font_weight(FontWeight::BOLD)
                                    .child(self.page.title()),
                                ("page-heading", self.motion_epoch),
                                self.motion && !files_page && !cx.reduce_motion(),
                                motion::STANDARD_MS,
                                4.0,
                            ))
                            .when(
                                !files_page || (!live_files && self.scan.is_none()),
                                |header| {
                                    header.child(
                                    label(
                                        if files_page
                                            && self.scan.is_none()
                                            && cfg!(target_os = "linux")
                                        {
                                            "Browse folder names now, or scan to search and sort."
                                        } else {
                                            self.page.description()
                                        },
                                        p.muted,
                                    )
                                    .text_size(px(14.))
                                    .line_height(px(21.)),
                                )
                                },
                            ),
                    )
                    .when(self.page == Page::Overview, |header| {
                        header.child(action(
                            "open-transfer",
                            "Transfer…",
                            p,
                            false,
                            |this, _, _, cx| {
                                transfer_window::open(Vec::new(), this.bundled_fonts, cx)
                            },
                            cx,
                        ))
                    })
                    .when(
                        !matches!(
                            self.page,
                            Page::Tools
                                | Page::Catalog
                                | Page::Backups
                                | Page::Remote
                                | Page::Organizer
                                | Page::History
                                | Page::Health
                        ) && !self.hold_panel_active()
                            && !live_files
                            && !inline_scan
                            && scan_idle
                            && !(files_page && self.scan.is_some())
                            && self.scan.is_some(),
                        |header| {
                            header.child(action(
                                "choose",
                                "Choose folder",
                                p,
                                true,
                                |this, _, _, cx| this.choose(cx),
                                cx,
                            ))
                        },
                    )
                    .when(
                        self.cancel.is_some()
                            && self.scan_activity.is_none()
                            && self.page != Page::Remote,
                        |d| {
                            d.child(action(
                                "cancel",
                                "Cancel",
                                p,
                                false,
                                |this, _, _, cx| this.stop(cx),
                                cx,
                            ))
                        },
                    )
                    .when(
                        !matches!(
                            self.page,
                            Page::Tools
                                | Page::Catalog
                                | Page::Backups
                                | Page::Remote
                                | Page::Organizer
                                | Page::History
                                | Page::Health
                        ) && !self.hold_panel_active()
                            && !live_files
                            && self.cancel.is_none()
                            && !self.picker_open
                            && self.root.is_some(),
                        |d| {
                            d.child(action(
                                "rescan",
                                if self.page == Page::Compare && self.compare_right.is_some() {
                                    "Refresh compare"
                                } else {
                                    "Rescan"
                                },
                                p,
                                false,
                                |this, _, _, cx| this.rescan(cx),
                                cx,
                            ))
                        },
                    )
                    .child(
                        self.header_tooltips.track(
                            div()
                                .id("header-hint-group")
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap_1()
                                .child(quick_start::help_button(&self.header_tooltips, p, cx))
                                .child(navigation_palette::header_button(
                                    &self.header_tooltips,
                                    p,
                                    cx,
                                )),
                        ),
                    ),
            )
            .when(
                self.root.is_some()
                    && !matches!(
                        self.page,
                        Page::Tools
                            | Page::Catalog
                            | Page::Backups
                            | Page::Remote
                            | Page::Organizer
                            | Page::History
                            | Page::Health
                            | Page::Files
                    ),
                |layout| {
                    layout.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .rounded(px(5.))
                            .px_3()
                            .py_2()
                            .border_1()
                            .border_color(rgb(p.border))
                            .child(label(
                                if self.page == Page::Compare {
                                    "FIRST FOLDER"
                                } else {
                                    "LOCATION"
                                },
                                p.dim,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .child(
                                        self.root
                                            .as_ref()
                                            .map(|r| typography::path_label(r))
                                            .unwrap_or_else(|| "No folder selected".into()),
                                    ),
                            ),
                    )
                },
            );
        match self.page {
            _ if inline_scan_activity => {
                if let Some(scan) = self.scan_activity.as_ref() {
                    body = body.child(scan_activity::render_content(
                        self,
                        scan.snapshot,
                        viewport.width < px(990.),
                        p,
                        cx,
                    ));
                }
            }
            Page::Overview => {
                if let Some(s) = &self.scan {
                    let candidates = self
                        .cleanup
                        .as_ref()
                        .map(|c| c.plan.candidate_logical_bytes)
                        .unwrap_or(0);
                    body = body.child(
                        div()
                            .flex()
                            .gap_3()
                            .child(metric(
                                "LOGICAL FILE SIZE",
                                human_bytes(s.logical_bytes),
                                format!("{} files indexed", s.files.len()),
                                p,
                            ))
                            .child(metric(
                                "ALLOCATED FILE SIZE",
                                s.allocated_bytes
                                    .map(human_bytes)
                                    .unwrap_or_else(|| "Unknown".into()),
                                "Not a reclaim guarantee".into(),
                                p,
                            ))
                            .child(metric(
                                "REVIEW CANDIDATES",
                                human_bytes(candidates),
                                "Unverified · nothing selected".into(),
                                p,
                            )),
                    );
                    if let Some(index) = self.folders.as_ref()
                        && let Some(root) = index.get(self.ring_navigation.scope())
                    {
                        body = body.child(folder_usage(
                            &s.root,
                            root,
                            index,
                            self,
                            p,
                            viewport.width >= px(1080.),
                            cx,
                        ));
                    }
                    let mut categories: Vec<_> = s.category_bytes.iter().collect();
                    categories.sort_by_key(|(_, bytes)| std::cmp::Reverse(**bytes));
                    let shades = if self.dark {
                        [0xe1e1e1, 0xbcbcbc, 0x909090, 0x6a6a6a, 0x4f4f4f, 0x3d3d3d]
                    } else {
                        [0x202020, 0x4a4a4a, 0x6a6a6a, 0x909090, 0xb8b8b8, 0xd0d0d0]
                    };
                    let mut band = div()
                        .flex()
                        .w_full()
                        .h(px(18.))
                        .overflow_hidden()
                        .rounded(px(3.));
                    let mut legend = div().flex().flex_wrap().gap_3();
                    for (i, (c, bytes)) in categories.iter().enumerate() {
                        if **bytes == 0 {
                            continue;
                        }
                        let share = **bytes as f64 / s.logical_bytes.max(1) as f64;
                        band = band.child(
                            div()
                                .h_full()
                                .w(relative(share as f32))
                                .bg(rgb(shades[i % 6])),
                        );
                        let category_label = table_order::category_label(**c);
                        legend = legend.child(
                            div()
                                .id(("composition-category", **c as usize))
                                .role(gpui::Role::Group)
                                .aria_label(category_label)
                                .aria_description(format!(
                                    "{} logical bytes; {:.1}% of indexed logical size.",
                                    **bytes,
                                    100.0 * share
                                ))
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().size(px(8.)).bg(rgb(shades[i % 6])))
                                .child(label(
                                    format!(
                                        "{}  {} · {:.1}%",
                                        category_label,
                                        human_bytes(**bytes),
                                        100.0 * share
                                    ),
                                    p.muted,
                                )),
                        );
                    }
                    body = body.child(
                        panel(p)
                            .child(
                                heading("Storage composition", p)
                                    .id("storage-composition-heading")
                                    .role(gpui::Role::Heading)
                                    .aria_label("Storage composition"),
                            )
                            .child(label(
                                "Logical size by file type · filename hints, not verified contents",
                                p.dim,
                            ))
                            .child(band)
                            .child(legend),
                    );
                    body = body.child(storage_purpose::render(
                        self,
                        p,
                        viewport.width < px(990.),
                        cx,
                    ));
                    if let Some(folders) = &self.folders {
                        body = body.child(size_distribution::render(self, folders, s, p, cx));
                    }
                    body = body.child(overview_files::largest(self, s, p, cx));
                } else if scan_idle {
                    body = if self.intro_skipped {
                        body.child(start_routes::scan_card(self.page, true, p, cx))
                    } else {
                        body.child(quick_start::welcome(p, cx))
                    };
                }
            }
            Page::Files => {
                if self.browsing_live() {
                    #[cfg(target_os = "linux")]
                    {
                        body = body.child(live_browse::render(self, p, cx));
                    }
                } else if let Some(s) = &self.scan {
                    let partial = s.cancelled || s.truncated || s.error_count > 0;
                    let count = self.visible_file_count(s);
                    let filtered = self.matched_files.is_some() || self.filter_pending;
                    let available = self.files_in_folder().map_or(s.files.len(), |folder| {
                        if self.include_subfolders {
                            usize::try_from(folder.total.files).unwrap_or(s.files.len())
                        } else {
                            folder.files.len()
                        }
                    });
                    let folders = self
                        .files_in_folder()
                        .map_or(0, |folder| folder.children.len());
                    let rows = folders.saturating_add(count);
                    let count_caption = match (folders, filtered) {
                        (0, false) => format!("{count} files"),
                        (0, true) => format!("{count} of {available} files"),
                        (_, false) => format!("{folders} folders · {count} files"),
                        (_, true) => format!("{folders} folders · {count} of {available} files"),
                    };
                    // Keep every indexed sort reachable at the minimum window size;
                    // the name cell flexes and the date uses a short UTC format.
                    let metrics =
                        files_interactions::ColumnMetrics::for_compact(viewport.width < px(990.));
                    let file_columns = [
                        (FileColumn::Path, "NAME", None, false),
                        (FileColumn::Type, "TYPE", Some(metrics.file_type), false),
                        (
                            FileColumn::Category,
                            "CATEGORY",
                            Some(metrics.category),
                            false,
                        ),
                        (FileColumn::Size, "LOGICAL SIZE", Some(metrics.size), true),
                        (
                            FileColumn::Modified,
                            "MODIFIED",
                            Some(metrics.modified),
                            false,
                        ),
                    ];
                    body = body.child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .gap_2()
                            .child(folder_browser(self, s, p, cx))
                            .child(files_toolbar(self, p, cx))
                            .when(self.unclassified_filter && folders > 0, |panel| {
                                panel.child(label("Folder sizes cover all indexed files; only file rows are filtered.", p.dim))
                            })
                            .child(div().flex().flex_wrap().items_center().justify_between().gap_2().min_h(px(30.))
                                .child(div().flex().flex_wrap().items_center().gap_2()
                                    .child(div().flex().items_center().gap_1()
                                        .child(sidebar_icon::document(p.dim))
                                        .child(label(count_caption.clone(), p.dim))
                                        .id("indexed-file-count").role(Role::Status).aria_label(count_caption))
                                    .when(partial, |bar| bar.child(div().flex().items_center().gap_1()
                                        .child(div().size(px(14.)).rounded_full().flex().items_center().justify_center()
                                            .border_1().border_color(rgb(p.muted)).text_size(px(10.)).text_color(rgb(p.muted)).child("!"))
                                        .child(label("Partial results", p.muted))
                                        .id("indexed-partial-results").role(Role::Status)
                                        .aria_label("Partial scan. Open View details in the status bar for skipped items."))))
                                .when(self.file_selection.active(), |bar| bar.child(files_interactions::toolbar(self, p, cx))))
                            .when(self.file_order.pending, |panel| {
                                panel.child(label("Sorting…", p.dim))
                            })
                            .when(self.filter_pending && count != 0, |panel| {
                                panel.child(label("Updating file results…", p.dim))
                            })
                            .when(!s.files.is_empty(), |panel| {
                                panel.child(
                                    sort_header(
                                        &file_columns,
                                        "files-sort",
                                        &self.file_order,
                                        (&self.file_sort_focus, Some(files_interactions::select_all(self, count, p, cx).into_any_element()), metrics.gap),
                                        p,
                                        Workspace::sort_files,
                                        cx,
                                    )
                                    .child(div().w(px(72.)).flex_none())
                                    .pl(px(files_interactions::ROW_CONTENT_INSET))
                                    .pr(px(files_interactions::RAIL_WIDTH + files_interactions::ROW_CONTENT_INSET)),
                                )
                            })
                            .when(count == 0, |panel| {
                                let status = if self.filter_pending {
                                        "Preparing results…"
                                    } else if available == 0 && self.folder_path.is_some() {
                                        if self.include_subfolders {
                                            "No indexed files here or below. Browse another folder or rescan."
                                        } else {
                                            "No indexed files here. Include subfolders or browse another folder."
                                        }
                                    } else if s.files.is_empty() {
                                        "No files were indexed. Rescan or choose another folder."
                                    } else if self.unclassified_filter {
                                        "No matching unclassified files. Change the search or clear the purpose filter."
                                    } else {
                                        "No matching files. Change the search or filters."
                                    };
                                panel.child(label(status, p.muted)
                                    .id("indexed-results-status")
                                    .role(Role::Status)
                                    .aria_label(status))
                            })
                            .when(rows != 0, |panel| {
                                panel.child(
                                    div().flex().flex_1().min_h_0().w_full().child(
                                    uniform_list(
                                        "files",
                                        rows,
                                        cx.processor(
                                            move |this, range: std::ops::Range<usize>, _, cx| {
                                                let Some(s) = &this.scan else {
                                                    return Vec::new();
                                                };
                                                let folder = this.files_in_folder();
                                                range
                                                    .filter_map(|row| {
                                                        if row < folders {
                                                            let path = folder?.children.get(row)?;
                                                            let info = this.folders.as_ref()?.get(path)?;
                                                            return Some(indexed_folder_row(path, info.total.bytes, row, metrics, p, cx).into_any_element());
                                                        }
                                                        let index = row - folders;
                                                        let id = this.visible_file_index(index)?;
                                                        let entry = s.files.get(id)?;
                                                        Some(files_interactions::row(
                                                            this, id, index, entry, metrics, p, cx,
                                                        ).into_any_element())
                                                    })
                                                    .collect::<Vec<_>>()
                                            },
                                        ),
                                    )
                                    .track_scroll(&self.files_scroll)
                                    .flex_1()
                                    .min_h_0()
                                    .min_w_0(),
                                    ).child(files_interactions::scrollbar(self.files_scroll.0.borrow().base_handle.clone(), p)),
                                )
                            }),
                    );
                } else {
                    body = body.child(start_routes::files(self, p, cx));
                }
            }
            Page::Cleanup => {
                #[cfg(target_os = "linux")]
                let manual =
                    organizer_action_panel(self, crate::organizer_actions::Purpose::Hold, p, cx);
                #[cfg(not(target_os = "linux"))]
                let manual: Option<Div> = None;
                if let Some(manual) = manual {
                    body = body.child(manual);
                } else {
                    body = if self.cleanup.is_none() && self.scan.is_none() {
                        body.child(start_routes::scan_card(self.page, scan_idle, p, cx))
                    } else if self.cleanup.is_none() {
                        let message = "Cleanup suggestions weren’t prepared for this scan. Scan the folder again to review candidates.";
                        body.child(
                            empty(message, p)
                                .id("cleanup-unprepared")
                                .role(Role::Status)
                                .aria_label(message),
                        )
                    } else {
                        body.child(cleanup_panel::suggestions(self, p, cx))
                    };
                    #[cfg(target_os = "linux")]
                    {
                        body = body.child(manual_hold_panel(self, p, cx));
                    }
                    body = body.child(cargo_recovery_panel(self, p, cx));
                }
            }
            Page::Duplicates => {
                #[cfg(target_os = "linux")]
                let at_groups = self.duplicate_review.selection.is_none();
                #[cfg(not(target_os = "linux"))]
                let at_groups = true;
                if at_groups && self.scan.is_some() && self.cancel.is_none() && !self.picker_open {
                    body = body.child(div().flex().child(action(
                        "find-dupes",
                        if self.duplicates.is_some() {
                            "Search again"
                        } else {
                            "Find duplicate files"
                        },
                        p,
                        true,
                        |this, _, _, cx| this.find_duplicates(cx),
                        cx,
                    )));
                }
                if self.duplicate_search_active() {
                    let stopping = self
                        .cancel
                        .as_ref()
                        .is_some_and(|cancel| cancel.load(std::sync::atomic::Ordering::Relaxed));
                    body = body.child(operation_progress::unknown(
                        "duplicate-search-progress",
                        "Searching for duplicate files",
                        p,
                        self.motion && !cx.reduce_motion() && !stopping,
                    ));
                }
                #[cfg(target_os = "linux")]
                let results = duplicate_panel::render(self, p, cx);
                #[cfg(not(target_os = "linux"))]
                let results = duplicate_results(self, p, cx);
                body = body.child(results.unwrap_or_else(|| {
                    if self.scan.is_none() {
                        start_routes::scan_card(self.page, scan_idle, p, cx)
                    } else {
                        empty(
                            if self.cancel.is_some() {
                                "Checking file content…"
                            } else {
                                "Start the read-only duplicate search."
                            },
                            p,
                        )
                    }
                }));
            }
            Page::Compare => {
                // The shared cancellation flag is also used for scanning and duplicates.
                if let Some(cancel) = self
                    .cancel
                    .as_ref()
                    .filter(|_| self.scan_activity.is_none() && !self.duplicate_search_active())
                {
                    body = body.child(operation_progress::unknown(
                        "compare-folder-progress",
                        "Comparing folder inventories",
                        p,
                        self.motion
                            && !cx.reduce_motion()
                            && !cancel.load(std::sync::atomic::Ordering::Relaxed),
                    ));
                }
                if self.root.is_some() {
                    let right = self
                        .compare_right
                        .as_ref()
                        .map(|path| typography::path_label(path))
                        .unwrap_or_else(|| "No folder selected".into());
                    body = body.child(
                        panel(p)
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(label("SECOND FOLDER", p.dim))
                                    .child(div().truncate().child(right)),
                            )
                            .when(
                                self.cancel.is_none()
                                    && !self.picker_open
                                    && self.compare_right.is_some(),
                                |panel| panel.child(compare_scope::trigger(self, p, cx)),
                            )
                            .when(self.cancel.is_none() && !self.picker_open, |panel| {
                                panel.child(action(
                                    "compare-folder",
                                    if self.compare_right.is_some() {
                                        "Change folder"
                                    } else {
                                        "Choose second folder"
                                    },
                                    p,
                                    self.compare_right.is_none(),
                                    |this, _, _, cx| this.choose_compare_folder(cx),
                                    cx,
                                ))
                            }),
                    );
                }
                if let Some(rows) = &self.comparison {
                    let scope = &rows.scope;
                    let scope_label = format!(
                        "Regular files only · Links skipped: {} first / {} second. Nested filesystems are not traversed.",
                        scope.first.skipped_links, scope.second.skipped_links
                    );
                    body = body.child(
                        label(scope_label.clone(), p.muted)
                            .id("compare-scope")
                            .role(Role::Status)
                            .aria_label(scope_label),
                    );
                    if scope.requested_exclusions > 0 {
                        let excluded = format!(
                            "Excluded paths: {} · Files skipped: {} first / {} second · Folders skipped: {} first / {} second",
                            scope.requested_exclusions,
                            scope.first.excluded_file_paths,
                            scope.second.excluded_file_paths,
                            scope.first.excluded_directories,
                            scope.second.excluded_directories
                        );
                        body = body.child(
                            label(excluded.clone(), p.muted)
                                .whitespace_normal()
                                .id("compare-scope-excluded")
                                .role(Role::Status)
                                .aria_label(excluded),
                        );
                    }
                    body = body.child(compare_results(self, rows, p, cx));
                } else if self.root.is_none() {
                    body = body.child(start_routes::scan_card(self.page, scan_idle, p, cx));
                }
            }
            Page::Health => {
                #[cfg(target_os = "linux")]
                {
                    body = body.child(smart_panel::render(self, p, cx));
                }
                #[cfg(windows)]
                {
                    body = body.child(windows_health::render(self, p, cx));
                }
                #[cfg(target_os = "macos")]
                {
                    body = body.child(macos_health::render(self, p, cx));
                }
                body = body.child(health_capacity::render(self, p, cx));
            }
            Page::History => body = body.child(space_history_panel(self, p, cx)),
            Page::Organizer => body = body.child(organizer_panel(self, p, cx)),
            Page::Remote => body = body.child(remote_panel::render(self, p, cx)),
            Page::Backups => body = body.child(saved_backup_panel(self, p, cx)),
            Page::Catalog => body = body.child(saved_catalog_panel(self, p, cx)),
            Page::Tools => {
                #[cfg(any(target_os = "linux", windows, target_os = "macos"))]
                {
                    body = body.child(app_inventory::render(self, p, cx));
                }
                #[cfg(target_os = "linux")]
                {
                    body = body.child(package_inventory::render(self, p, cx));
                }
                let mut tools = panel(p).child(heading("Optional tools", p)).child(label(
                    "Check filenames on PATH without opening or running them. Installed versions and trust are not verified.", p.muted));
                if let Some(cancel) = &self.tools_cancel {
                    let stopping = cancel.load(std::sync::atomic::Ordering::Relaxed);
                    tools = tools
                        .child(
                            label(
                                if stopping {
                                    "Stopping after the current check…"
                                } else {
                                    "Checking PATH…"
                                },
                                p.muted,
                            )
                            .id("optional-tools-status")
                            .role(gpui::Role::Status)
                            .aria_label(if stopping {
                                "Stopping after the current check"
                            } else {
                                "Checking PATH"
                            }),
                        )
                        .child(operation_progress::unknown(
                            "optional-tools-progress",
                            "Checking optional tools",
                            p,
                            self.motion && !cx.reduce_motion() && !stopping,
                        ));
                    if !stopping {
                        tools = tools.child(div().flex().child(action(
                            "cancel-optional-tools",
                            "Stop check",
                            p,
                            false,
                            |this, _, window, cx| {
                                // The stop control disappears while the worker settles.
                                // Keep navigation shortcuts in the workspace focus scope.
                                window.focus(&this.focus, cx);
                                this.leave_optional_tools();
                                cx.notify();
                            },
                            cx,
                        )));
                    }
                } else {
                    tools = tools.child(div().flex().child(action(
                        "check-optional-tools",
                        if self.tools.is_some() {
                            "Refresh tool check"
                        } else {
                            "Check optional tools"
                        },
                        p,
                        false,
                        |this, _, window, cx| {
                            // The action is replaced by a progress row. Move focus
                            // before that render so Ctrl+K remains available.
                            window.focus(&this.focus, cx);
                            this.check_optional_tools(cx);
                        },
                        cx,
                    )));
                }
                if let Some(review) = &self.tools {
                    let status = format!(
                        "{} candidates · {} absolute PATH folders{}",
                        review.candidates.len(),
                        review.directories,
                        if review.limited {
                            " · limit reached"
                        } else {
                            ""
                        }
                    );
                    tools = tools
                        .child(
                            label(status.clone(), p.text)
                                .id("optional-tools-result")
                                .role(gpui::Role::Status)
                                .aria_label(status),
                        )
                        .children(review.candidates.iter().enumerate().map(|(index, tool)| {
                            div()
                                .id(("optional-tool", index))
                                .role(gpui::Role::Group)
                                .aria_label(format!("PATH candidate: {}", tool.name))
                                .aria_description(typography::path_label(&tool.executable))
                                .flex()
                                .items_center()
                                .gap_3()
                                .py_2()
                                .border_b_1()
                                .border_color(rgb(p.border))
                                .child(div().w(px(120.)).child(tool.name))
                                .child(div().flex_1().min_w_0().truncate().child(label(
                                    typography::path_label(&tool.executable),
                                    p.muted,
                                )))
                        }));
                }
                body = body.child(tools);
            }
        }
        if self.page == Page::Health {
            body = div()
                .w_full()
                .flex()
                .justify_center()
                .child(body.max_w(px(1140.)));
        }
        // A fixed ID reuses GPUI's outer scroll state across pages, so a
        // scrolled Overview can hide the title and controls on entry to Files.
        let page_rail = match self.page {
            Page::Overview => Some(&self.overview_scroll),
            Page::Catalog => Some(&self.catalog_scroll),
            Page::Backups => Some(&self.saved_backup.scroll),
            Page::Cleanup => Some(&self.cleanup_scroll),
            _ => None,
        };
        let workspace_scroll = div()
            .id(("workspace-scroll", self.page as usize))
            .flex_1()
            .min_h_0()
            .when(files_have_list, |workspace| workspace.overflow_hidden())
            .when(!files_have_list, |workspace| workspace.overflow_y_scroll())
            .when_some(page_rail, |workspace, rail| workspace.track_scroll(rail));
        #[cfg(target_os = "linux")]
        let workspace_scroll = workspace_scroll.when(self.page == Page::Duplicates, |scroll| {
            scroll.track_scroll(&self.duplicate_review.scroll)
        });
        #[cfg(target_os = "linux")]
        let trash_open = self.overview_trash.open() || self.overview_delete.open();
        #[cfg(not(target_os = "linux"))]
        let trash_open = false;
        let rendered = div()
            .id("pira")
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if this.compare_scope_dialog.is_some() {
                    match event.keystroke.key.as_str() {
                        "escape" => compare_scope::close(this, window, cx),
                        "tab" => compare_scope::cycle_focus(
                            this,
                            event.keystroke.modifiers.shift,
                            window,
                            cx,
                        ),
                        _ => return,
                    }
                    cx.stop_propagation();
                    return;
                }
                if this.scan_coverage_dialog.is_some() {
                    match event.keystroke.key.as_str() {
                        "escape" => overview_files::close_coverage(this, window, cx),
                        "tab" => overview_files::cycle_coverage_focus(
                            this,
                            event.keystroke.modifiers.shift,
                            window,
                            cx,
                        ),
                        _ => return,
                    }
                    cx.stop_propagation();
                    return;
                }
                #[cfg(target_os = "linux")]
                if this.overview_delete.key(
                    (
                        &this.focus,
                        &this.overview_delete_input,
                        &this.overview_delete_cancel_focus,
                        &this.overview_delete_action_focus,
                    ),
                    event,
                    window,
                    cx,
                ) {
                    cx.stop_propagation();
                    return;
                }
                #[cfg(target_os = "linux")]
                if this.overview_trash.open() {
                    match event.keystroke.key.as_str() {
                        "escape" => {
                            cx.stop_propagation();
                            this.overview_trash.dismiss(window, &this.focus, cx);
                            return;
                        }
                        "tab" => {
                            cx.stop_propagation();
                            if !this.overview_trash.committing() {
                                let forward = this.overview_trash_cancel_focus.is_focused(window);
                                let reverse = !this.overview_trash_confirm_focus.is_focused(window);
                                let next = if this.overview_trash.ready()
                                    && if event.keystroke.modifiers.shift {
                                        reverse
                                    } else {
                                        forward
                                    } {
                                    &this.overview_trash_confirm_focus
                                } else {
                                    &this.overview_trash_cancel_focus
                                };
                                window.focus(next, cx);
                            }
                            return;
                        }
                        _ => {}
                    }
                }
                if this.file_inspection.is_some()
                    && event.keystroke.key == "escape"
                    && event.keystroke.modifiers.number_of_modifiers() == 0
                {
                    cx.stop_propagation();
                    file_properties::close(this, window, cx);
                    return;
                }
                if this.add_server_open()
                    && event.keystroke.key == "escape"
                    && event.keystroke.modifiers.number_of_modifiers() == 0
                {
                    cx.stop_propagation();
                    this.close_add_server(window, cx);
                }
                if file_location_menu::handle_key(this, event, window, cx) {
                    return;
                }
                if matches!(this.page, Page::Files | Page::Overview)
                    && event.keystroke.key == "escape"
                    && event.keystroke.modifiers.number_of_modifiers() == 0
                    && let Some((_, previous)) = this.largest_file_menu.take()
                {
                    cx.stop_propagation();
                    window.focus(previous.as_ref().unwrap_or(&this.focus), cx);
                    cx.notify();
                    return;
                }
                if this.page == Page::Overview
                    && event.keystroke.key == "escape"
                    && event.keystroke.modifiers.number_of_modifiers() == 0
                    && this.ring_navigation.dismiss_tip()
                {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .key_context(if self.compare_scope_dialog.is_some() {
                "CompareScope"
            } else if self.scan_coverage_dialog.is_some() {
                "ScanCoverage"
            } else if trash_open {
                "PiraOverviewTrash"
            } else if self.quick_start.is_some() {
                "Pira QuickStart"
            } else if self.navigation_palette.is_some() {
                "Pira NavigationPalette"
            } else if self.file_inspection.is_some() {
                "Pira FileDetails"
            } else if self.page == Page::Files && self.browsing_live() {
                "Pira PiraLiveFiles"
            } else if self.page == Page::Files && self.scan.is_some() {
                if self.categories_open {
                    "Pira PiraFiles CategoryChooser"
                } else {
                    "Pira PiraFiles"
                }
            } else if self.page == Page::Overview {
                "Pira PiraOverview"
            } else {
                "Pira"
            })
            .on_action(cx.listener(|this, _: &OpenWorkspaceHelp, window, cx| {
                quick_start::open(this, quick_start::View::Guide, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseWorkspaceHelp, window, cx| {
                quick_start::close(this, window, cx);
            }))
            .on_action(cx.listener(|this, _: &WorkspaceHelpPageUp, _, cx| {
                quick_start::scroll(this, false, cx);
            }))
            .on_action(cx.listener(|this, _: &WorkspaceHelpPageDown, _, cx| {
                quick_start::scroll(this, true, cx);
            }))
            .on_action(
                cx.listener(|this, _: &ToggleNavigationPalette, window, cx| {
                    navigation_palette::toggle(this, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &CloseNavigationPalette, window, cx| {
                navigation_palette::close(this, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousNavigationResult, _, cx| {
                navigation_palette::move_cursor(this, true, cx);
            }))
            .on_action(cx.listener(|this, _: &NextNavigationResult, _, cx| {
                navigation_palette::move_cursor(this, false, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenNavigationResult, window, cx| {
                navigation_palette::accept(this, window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoToParentChart, window, cx| {
                crate::folder_rings::drill_up(this, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusFileSearch, window, cx| {
                #[cfg(target_os = "linux")]
                if this.browsing_live() {
                    if this.live_browse.can_filter() {
                        window.focus(&this.live_query.read(cx).focus_handle(cx), cx);
                    }
                    return;
                }
                window.focus(&this.file_query.read(cx).focus_handle(cx), cx);
            }))
            .on_action(cx.listener(|this, _: &GoToParentFolder, window, cx| {
                #[cfg(target_os = "linux")]
                if this.browsing_live() {
                    live_browse::up(this, window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.page != Page::Files
                    || this.folder_path.as_deref().and_then(Path::parent).is_none()
                {
                    return;
                }
                if !this.file_query.read(cx).focus_handle(cx).is_focused(window) {
                    window.focus(&this.focus, cx);
                }
                this.files_folder_up(cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &GoBackInFiles, window, cx| {
                #[cfg(target_os = "linux")]
                if this.browsing_live() {
                    live_browse::step(this, FolderStep::Back, window, cx);
                    cx.stop_propagation();
                    return;
                }
                step_file_history(this, FolderStep::Back, window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoForwardInFiles, window, cx| {
                #[cfg(target_os = "linux")]
                if this.browsing_live() {
                    live_browse::step(this, FolderStep::Forward, window, cx);
                    cx.stop_propagation();
                    return;
                }
                step_file_history(this, FolderStep::Forward, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseCategoryChooser, window, cx| {
                this.categories_open = false;
                window.focus(&this.category_focus, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CloseFileDetails, window, cx| {
                file_properties::close(this, window, cx)
            }))
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .on_action(cx.listener(|this, _: &NextControl, window, cx| {
                if this.quick_start.is_some() {
                    cx.stop_propagation();
                    quick_start::cycle_focus(this, false, window, cx);
                } else if this.navigation_palette.is_some() {
                    cx.stop_propagation();
                } else if this.file_location_menu_open {
                    cx.stop_propagation();
                    file_location_menu::tab_focus(this, false, window, cx);
                } else if this.file_inspection.is_some() {
                    cx.stop_propagation();
                    file_properties::cycle_focus(this, false, window, cx);
                } else if this.add_server_open() {
                    cx.stop_propagation();
                    this.focus_add_server_control(false, window, cx);
                } else {
                    window.focus_next(cx);
                    this.reveal_sidebar_focus(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PreviousControl, window, cx| {
                if this.quick_start.is_some() {
                    cx.stop_propagation();
                    quick_start::cycle_focus(this, true, window, cx);
                } else if this.navigation_palette.is_some() {
                    cx.stop_propagation();
                } else if this.file_location_menu_open {
                    cx.stop_propagation();
                    file_location_menu::tab_focus(this, true, window, cx);
                } else if this.file_inspection.is_some() {
                    cx.stop_propagation();
                    file_properties::cycle_focus(this, true, window, cx);
                } else if this.add_server_open() {
                    cx.stop_propagation();
                    this.focus_add_server_control(true, window, cx);
                } else {
                    window.focus_prev(cx);
                    this.reveal_sidebar_focus(window, cx);
                }
            }))
            .relative()
            .size_full()
            .flex()
            .font(typography::ui(self.bundled_fonts))
            .bg(rgb(p.bg))
            .text_color(rgb(p.text))
            .child(nav)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .child(workspace_scroll.min_w_0().child(body))
                            .when_some(page_rail, |row, rail| {
                                row.child(files_interactions::scrollbar(rail.clone(), p))
                            }),
                    )
                    .when_some(
                        self.scan_activity
                            .as_ref()
                            .filter(|_| !inline_scan_activity),
                        |content, scan| {
                            content.child(scan_activity::render(self, scan.snapshot, p, cx))
                        },
                    )
                    .child(
                        div()
                            .h(px(32.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px_3()
                            .bg(rgb(p.side))
                            .border_t_1()
                            .border_color(rgb(p.border))
                            .child({
                                let status = if self.scan_activity.is_some() {
                                    "Read-only metadata scan. Nothing is being changed.".into()
                                } else if self.page == Page::Remote {
                                    self.remote
                                        .busy
                                        .unwrap_or(
                                            "Only explicit directory requests contact the host.",
                                        )
                                        .to_owned()
                                } else if self.page == Page::Duplicates {
                                    self.duplicate_message
                                        .as_ref()
                                        .unwrap_or(&self.message)
                                        .clone()
                                } else {
                                    self.message.clone()
                                };
                                let is_scan_status = status.starts_with("Partial scan")
                                    || status.starts_with("Scan stopped");
                                let coverage = ((self.page == Page::Overview || is_scan_status)
                                    && self.cancel.is_none())
                                .then(|| {
                                    self.scan
                                        .as_deref()
                                        .and_then(overview_files::coverage_summary)
                                })
                                .flatten();
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .when_some(coverage.clone(), |row, summary| {
                                        row.child(overview_files::coverage_trigger(
                                            self, summary, p, cx,
                                        ))
                                    })
                                    .when(coverage.is_none() || !is_scan_status, |row| {
                                        row.child(
                                            div().flex_1().min_w_0().truncate().child(
                                                label(status.clone(), p.muted)
                                                    .text_size(px(12.))
                                                    .id("workspace-footer-status")
                                                    .role(gpui::Role::Status)
                                                    .aria_label(status),
                                            ),
                                        )
                                    })
                            }),
                    ),
            )
            .when_some(self.compare_scope_dialog.as_ref(), |root, state| {
                root.child(compare_scope::dialog(self, state, viewport.height, p, cx))
            })
            .when_some(self.scan_coverage_dialog.as_ref(), |root, state| {
                root.children(self.scan.as_ref().map(|scan| {
                    overview_files::coverage_dialog(self, state, scan, viewport.height, p, cx)
                }))
            })
            .when_some(self.quick_start.as_ref(), |root, state| {
                root.child(quick_start::dialog(self, state, p, cx))
            })
            .when_some(self.navigation_palette.as_ref(), |root, state| {
                root.child(navigation_palette::dialog(self, state, p, cx))
            })
            .when_some(self.file_inspection.as_ref(), |root, details| {
                root.child(file_properties::dialog(
                    self,
                    details,
                    viewport.height,
                    p,
                    cx,
                ))
            })
            .when(self.add_server_open(), |root| {
                root.child(remote_panel::add_server_dialog(
                    self,
                    viewport.height,
                    p,
                    cx,
                ))
            });
        #[cfg(target_os = "linux")]
        let rendered = rendered
            .when(self.overview_trash.open(), |root| {
                root.child(overview_trash::dialog(self, viewport.height, p, cx))
            })
            .when(self.overview_delete.open(), |root| {
                root.child(overview_delete::dialog(self, viewport.height, p, cx))
            });
        rendered
    }
}
