mod appearance_controls;
mod cleanup_panel;
#[cfg(target_os = "linux")]
mod duplicate_panel;
mod health_capacity;
#[cfg(target_os = "macos")]
pub(crate) mod macos_health;
#[cfg(target_os = "linux")]
pub(crate) mod overview_delete;
mod overview_files;
#[cfg(target_os = "linux")]
pub(crate) mod overview_trash;
mod remote_panel;
mod sidebar_icon;
#[cfg(target_os = "linux")]
mod smart_panel;
pub(crate) mod transfer_window;
#[cfg(windows)]
pub(crate) mod windows_health;

use crate::{
    file_filter::CATEGORIES,
    folders::FolderStep,
    table_order::{self, CompareColumn, Direction, FileColumn, TableOrder},
    typography,
    workspace::{FileInspection, Page, Workspace, catalog_clipboard_path},
};
use gpui::{
    Animation, AnimationExt, App, ClipboardItem, Context, Div, Focusable, FontWeight, KeyBinding,
    Window, div, ease_in_out, prelude::*, px, relative, rgb, svg, transparent_black, uniform_list,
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
        GoToParentFolder,
        GoBackInFiles,
        GoForwardInFiles,
        GoToParentChart,
        CloseCategoryChooser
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
    let browsing = Some("PiraFiles && !CategoryChooser && !FileDetails");
    cx.bind_keys([
        KeyBinding::new(find, FocusFileSearch, Some("PiraFiles")),
        KeyBinding::new(back, GoBackInFiles, browsing),
        KeyBinding::new(forward, GoForwardInFiles, browsing),
        KeyBinding::new(
            parent,
            GoToParentFolder,
            Some("PiraFiles && !CategoryChooser && !FileDetails"),
        ),
        KeyBinding::new(parent, GoToParentChart, Some("PiraOverview")),
        KeyBinding::new("escape", CloseCategoryChooser, Some("CategoryChooser")),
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

// Only the incoming title or inspector heading moves; controls, table rows and
// scroll areas stay fixed. Both user and OS reduced motion bypass the animator.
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
            Animation::new(std::time::Duration::from_millis(duration_ms))
                .with_easing(ease_in_out)
                .with_max_fps(60.0),
            move |element, progress| {
                element
                    .relative()
                    .top(px(offset_px * (1.0 - progress)))
                    .opacity(0.60 + 0.40 * progress)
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
    div()
        .id(id)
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
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        panel(self.palette)
            .max_w(px(420.))
            .text_size(px(13.))
            .text_color(rgb(self.palette.text))
            .child(self.value.clone())
    }
}

fn compact_path(path: &Path) -> String {
    let value = path.to_string_lossy();
    if value.chars().count() <= 39 {
        return typography::path_label(path);
    }
    let head = value.chars().take(22).collect::<String>();
    let tail: String = value
        .chars()
        .rev()
        .take(14)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    typography::path_label(Path::new(&format!("{head}…{tail}")))
}

fn path_cell(path: &Path, p: Palette) -> impl IntoElement {
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    let item = hash.finish() as usize;
    let full = typography::path_label(path);
    div()
        .id(("path-cell", item))
        .flex_1()
        .min_w_0()
        .text_size(px(14.))
        .line_height(px(21.))
        .font_weight(FontWeight::MEDIUM)
        .truncate()
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: full.clone(),
                palette: p,
            })
            .into()
        })
        .child(compact_path(path))
}

fn file_row(path: &Path, kind: String, bytes: u64, p: Palette) -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap_3()
        .h(px(38.))
        .border_b_1()
        .border_color(rgb(p.border))
        .child(path_cell(path, p))
        .child(
            div()
                .w(px(105.))
                .flex_none()
                .text_size(px(12.))
                .text_color(rgb(p.dim))
                .truncate()
                .child(kind),
        )
        .child(
            div()
                .w(px(104.))
                .flex_none()
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_right()
                .font_features(typography::tabular())
                .child(human_bytes(bytes)),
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
                .w(px(105.))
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
        .tab_index(0)
        .w(px(32.))
        .h(px(30.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(rgb(p.border))
        .rounded(px(6.))
        .cursor_pointer()
        .text_color(rgb(p.text))
        .text_size(px(14.))
        .font_weight(FontWeight::BOLD)
        .when(selected, |b| b.bg(rgb(p.active)))
        .hover(move |s| s.bg(rgb(p.active)))
        .focus_visible(move |s| s.border_color(rgb(p.focus)))
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: "File details".into(),
                palette: p,
            })
            .into()
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            this.file_inspection = Some(FileInspection {
                entry: entry.clone(),
                return_focus: window.focused(cx),
                copied: false,
            });
            this.inspector_epoch = this.inspector_epoch.wrapping_add(1);
            window.focus(&this.inspector_close_focus, cx);
            cx.notify();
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

fn category_chip(
    category: Option<Category>,
    active: bool,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let name = category.map_or("All categories", table_order::category_label);
    div()
        .id(name)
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
            .aria_label(format!("Open chart for {full_path}; {size} indexed"))
            .hover(move |style| style.bg(rgb(p.active)))
            .tooltip(move |_, cx| {
                cx.new(|_| FullPathTip {
                    value: full_path.clone(),
                    palette: p,
                })
                .into()
            })
            .child(label(title, p.text).truncate().flex_1().min_w_0())
            .child(label(size, p.muted).flex_none()),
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
                "Indexed logical size · select a ring segment to explore a folder"
            },
            p.muted,
        ))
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
    let listed_size = root
        .largest
        .iter()
        .fold(root.direct.bytes, |sum, (_, size)| {
            sum.saturating_add(size.bytes)
        });
    let other = root.total.bytes.saturating_sub(listed_size);
    if root.total.files == 0 {
        return block.child(label(
            "No indexed files to chart in this snapshot.",
            p.muted,
        ));
    }
    let mut list = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(label("TOP FOLDERS", p.dim).px_2().pb_1());
    for (index, (path, size)) in root.largest.iter().enumerate() {
        let color = shades[index];
        let caption = typography::path_label(path.file_name().map(Path::new).unwrap_or(path));
        let target = path.clone();
        list = list.child(
            div()
                .id(("folder-usage", index))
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
                    label(human_bytes(size.bytes), p.text)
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
                    .child(label(human_bytes(bytes), p.muted)),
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
        .child(crate::folder_rings::chart(
            root_path,
            root,
            folders,
            colors,
            &this.ring_navigation,
            partial,
            cx,
        ));
    let epoch = this.ring_navigation.epoch();
    let chart = if epoch != 0 && this.motion && !cx.reduce_motion() {
        chart
            .with_animation(
                ("chart-scope", epoch),
                Animation::new(std::time::Duration::from_millis(145))
                    .with_easing(ease_in_out)
                    .with_max_fps(45.0),
                |chart, t| chart.opacity(0.82 + 0.18 * t),
            )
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
            "The inner ring groups this folder; outer rings show deeper folders. Hover or use arrows to inspect; click or press Enter to open a folder.",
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
    let mut selectors = div().flex().gap_3().flex_wrap();
    for (id, title, path, button, location) in [
        (
            "history-scope",
            "Sampled folder",
            model.scope.as_deref(),
            "Choose sampled folder",
            Location::Scope,
        ),
        (
            "history-store",
            "Private history store",
            model.store.as_deref(),
            "Choose history store",
            Location::Store,
        ),
    ] {
        let section = panel(p)
            .flex_1()
            .min_w(px(220.))
            .child(heading(title, p))
            .child(label(
                path.map(typography::path_label)
                    .unwrap_or_else(|| "Not selected".into()),
                p.muted,
            ))
            .when(ready, |section| {
                section.child(action(
                    id,
                    button,
                    p,
                    false,
                    move |this, _, _, cx| this.choose_history_location(location, cx),
                    cx,
                ))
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
                            model.scope.is_none(),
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
                .child(action("history-record-confirm", "Save sample", p, true, |this, _, _, cx| this.record_reviewed_history(cx), cx))
                .child(action("history-record-dismiss", "Cancel", p, false, |this, _, _, cx| this.dismiss_history_record(cx), cx))));
    }
    if model.pending {
        #[cfg(target_os = "linux")]
        let notice = model.record_busy.unwrap_or("Reading saved samples…");
        #[cfg(not(target_os = "linux"))]
        let notice = "Reading saved samples…";
        return body.child(panel(p).child(label(notice, p.muted)));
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
                        "Read saved history",
                        p,
                        true,
                        |this, _, _, cx| this.load_space_history(cx),
                        cx,
                    ))
                }),
        );
    } else {
        body = body.child(panel(p).child(label(
            "Choose both the original sampled folder and the private store holding its aggregate samples.",
            p.muted,
        )));
    }

    #[cfg(target_os = "linux")]
    if model.store.is_some() && model.scope.is_some() && ready {
        body = body.child(panel(p)
            .child(heading("Save an existing scan", p))
            .child(label("Choose a private store outside the scanned folder. Saving requires a reviewed, complete scan.", p.muted))
            .when_some(this.history_capture.as_ref(), |row, capture| {
                row.child(label(format!("Last completed scan: {}", typography::path_label(capture.root())), p.text))
                    .child(action("history-record-review", "Review completed scan", p, false,
                        |this, _, _, cx| this.prepare_history_record(cx), cx))
            })
            .when(this.history_capture.is_none(), |row| row.child(label("No eligible completed scan yet.", p.text)))
            .when(this.cancel.is_none(), |row| row.child(action("history-open-overview", "Scan scope in Overview", p, false,
                |this, _, _, cx| this.scan_history_scope_in_overview(cx), cx))));
    }
    if let Some(result) = &model.result {
        body = match result {
            Err(error) => body.child(panel(p).child(heading("History could not be loaded", p)).child(label(*error, p.text))),
            Ok(recent) if recent.total == 0 => body.child(panel(p).child(heading("No saved samples", p))
                .child(label("This pair has no history. Choose a different store or record a sample with the CLI.", p.muted))),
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

fn organizer_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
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
                        false,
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
    let mut body = div().flex().flex_col().gap_4().child(picker);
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
        return body.child(panel(p).child(label(
            "Checking the selected files and occupied names…",
            p.muted,
        )));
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
    {
        let one_proposal = model.result.as_ref().is_some_and(|result| match result {
            Ok(result) => matches!(result.rows.as_slice(), [row] if row.status == Status::Proposed),
            Err(_) => false,
        });
        body = body.child(panel(p)
            .child(heading("Linux one-file rename", p))
            .child(label("Only one selected file in a supported private folder can be renamed after separate confirmation. Multiple selections remain preview-only.", p.muted))
            .when(ready, |section| section.child(div().flex().flex_wrap().gap_2()
                .when(one_proposal, |row| row.child(action("organizer-native-review", "Check one-file rename", p, false,
                    |this, _, _, cx| this.prepare_native_rename(cx), cx)))
                .child(action("organizer-native-receipt", "Inspect a rename receipt", p, false,
                    |this, _, _, cx| this.open_native_receipt(crate::organizer_actions::Purpose::Rename, false, cx), cx)))));
    }
    body
}

fn backup_schedule_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    use crate::saved_backup::schedule::DAYS;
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
        .child(heading("Schedule preview", p))
        .child(label(
            "Preview seven future runs at a fixed UTC offset. Daylight-saving changes do not apply; no timer is installed and no backup starts here.",
            p.muted,
        ))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(div().flex_1().min_w(px(140.)).child(label("TIME · 24-HOUR", p.dim)).child(draft.at.clone()))
                .child(div().flex_1().min_w(px(140.)).child(label("FIXED UTC OFFSET", p.dim)).child(draft.offset.clone())),
        )
        .child(label("REPEAT ON", p.dim))
        .child(days)
        .child(div().flex().flex_wrap().gap_2()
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
        None => {}
    }
    card
}

fn saved_backup_panel(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    use crate::saved_backup::{Location, PAGE_SIZE, RETENTION_PRESETS};
    let model = &this.saved_backup;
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
        body = body.child(panel(p).child(label(status, p.text)));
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
            let summary = if preview.group_count == 0 {
                "No snapshots found for this preview.".into()
            } else {
                format!(
                    "{} kept · {} older candidates · {} groups",
                    preview.kept, preview.candidates, preview.group_count
                )
            };
            card = card.child(label(summary, p.text));
            for group in &preview.groups {
                let remaining = group.path_count.saturating_sub(1);
                let mut scope = typography::path_label(Path::new(&group.first_path));
                if remaining > 0 {
                    scope.push_str(&format!(" · +{remaining} more paths"));
                }
                card = card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .border_t_1()
                        .border_color(rgb(p.border))
                        .pt_2()
                        .child(
                            label(typography::path_label(Path::new(&group.host)), p.text)
                                .truncate(),
                        )
                        .child(label(scope, p.muted).truncate())
                        .child(label(
                            format!("{} kept · {} candidates", group.kept, group.candidates),
                            p.muted,
                        )),
                );
            }
            if preview.groups.len() < preview.group_count {
                card = card.child(label(
                    format!("Showing the first {} groups.", preview.groups.len()),
                    p.muted,
                ));
            }
            if preview.group_count > 0 {
                card = card.child(label(
                    "Use the CLI retention preview for exact snapshot IDs. A newer snapshot may be incomplete; verify a restore before relying on it.",
                    p.muted,
                ));
            }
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
            .child(label(model.selected.clone().unwrap_or_default(), p.text))
            .child(label("NEW DESTINATION", p.dim))
            .child(label(typography::path_label(target), p.text))
            .child(label("Pira creates a new folder and verifies restored files. Existing destinations are refused.", p.muted))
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
            .child(label("Enter the full path to a folder that does not exist yet. Its parent must already exist.", p.muted))
            .child(model.target.clone())
            .when(editable && model.possible_target(cx), |section| section.child(
                action("backup-review", "Review restore", p, true, |this, _, _, cx| this.review_backup_restore(cx), cx)
            )));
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
                        row.child(action(
                            ("backup-snapshot", index),
                            if selected {
                                "Selected"
                            } else {
                                "Select snapshot"
                            },
                            p,
                            selected,
                            move |this, _, _, cx| {
                                this.saved_backup.selected = Some(id.clone());
                                this.saved_backup.notice = None;
                                this.saved_backup.verified = None;
                                cx.notify();
                            },
                            cx,
                        ))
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
    let ready =
        !model.pending && model.refreshing.is_none() && !this.picker_open && !model.store_pending;
    let editable = ready && !model.store_form;
    let mut paths = div().flex().flex_wrap().gap_3();
    for (store, title, location, id, button) in [
        (
            false,
            "Indexed folder",
            model.root.as_deref(),
            "catalog-root",
            "Choose indexed folder",
        ),
        (
            true,
            "Private store",
            model.store.as_deref(),
            "catalog-store",
            "Choose private store",
        ),
    ] {
        paths = paths.child(
            panel(p)
                .flex_1()
                .min_w(px(225.))
                .child(heading(title, p))
                .child(
                    label(
                        location
                            .map(typography::path_label)
                            .unwrap_or_else(|| "Not selected".into()),
                        p.muted,
                    )
                    .truncate(),
                )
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
                                false,
                                move |this, _, _, cx| this.choose_catalog_location(store, cx),
                                cx,
                            ))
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
                }),
        );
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
        return body.child(panel(p).child(label(
            "Choose an indexed folder, then choose an existing private store or create an empty one.",
            p.muted,
        )));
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
                if !model.pending && model.refreshing.is_none() {
                    model.category = category;
                    model.result = None;
                    cx.notify();
                }
            },
            cx,
        ));
    }
    body = body.child(panel(p).child(heading("Search saved files", p))
        .child(model.query.clone())
        .child(filters)
        .child(div().flex().flex_wrap().gap_2()
            .child(action("catalog-persian", if model.persian { "Persian matching: on" } else { "Persian matching: off" }, p, false,
                |this, _, _, cx| {
                    let model = &mut this.saved_catalog;
                    if !model.pending && model.refreshing.is_none() {
                        model.persian = !model.persian;
                        model.result = None;
                        cx.notify();
                    }
                }, cx))
            .when(ready, |row| row.child(action("catalog-search", "Search catalog", p, true, |this, _, _, cx| this.query_saved_catalog(cx), cx)))
            .when(model.pending, |row| row.child(label("Reading saved index…", p.muted))))
        .child(label("Read-only search. Results are from the last refresh, not live file metadata. Up to 50 results by size.", p.muted)));
    let mut refresh = panel(p).child(heading("Refresh this index", p)).child(label(
        "Scans the selected folder only when you confirm. Saves relative names, categories and sizes in the private store, not file contents.",
        p.muted,
    ));
    if let Some(cancel) = &model.refreshing {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            refresh = refresh.child(label("Cancelling…", p.muted));
        } else {
            refresh = refresh
                .child(label("Scanning selected folder…", p.muted))
                .child(action(
                    "catalog-refresh-stop",
                    "Cancel refresh",
                    p,
                    false,
                    |this, _, _, cx| this.stop_catalog_refresh(cx),
                    cx,
                ));
        }
    } else if ready && model.refresh_confirm {
        refresh = refresh
            .child(label(
                "The previous index is replaced only when a complete scan succeeds.",
                p.text,
            ))
            .child(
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
                            this.saved_catalog.refresh_confirm = false;
                            cx.notify();
                        },
                        cx,
                    )),
            );
    } else if ready {
        refresh = refresh.child(action(
            "catalog-refresh-review",
            "Review refresh",
            p,
            false,
            |this, _, _, cx| {
                this.saved_catalog.refresh_confirm = true;
                this.saved_catalog.refresh_result = None;
                cx.notify();
            },
            cx,
        ));
    }
    if let Some(outcome) = &model.refresh_result {
        refresh = refresh.child(match outcome {
            Ok(summary) => label(format!("Index updated · {} files", summary.entries), p.text),
            Err(error) => label(error.clone(), p.text),
        });
    }
    body = body.child(refresh);
    match &model.result {
        None => body,
        Some(Err(error)) => body.child(
            panel(p)
                .child(heading("Could not search the saved index", p))
                .child(label(error.clone(), p.muted)),
        ),
        Some(Ok((root, result))) => {
            let summary = &result.summary;
            let mut list = panel(p)
                .child(heading(
                    format!(
                        "{} shown · {} indexed",
                        result.matches.len(),
                        summary.entries
                    ),
                    p,
                ))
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
            if result.matches.is_empty() {
                list = list.child(label("No saved files match this search.", p.muted));
            }
            for (i, hit) in result.matches.iter().enumerate() {
                list = list.child(
                    div()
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
                                row.child(action(
                                    ("catalog-copy", i),
                                    "Copy path",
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

fn scan_coverage(scan: &Scan, p: Palette, show_complete: bool) -> Option<Div> {
    use pira_core::scan::IssueKind;

    let mut reasons = Vec::new();
    if scan.cancelled {
        reasons.push("scan stopped".to_owned());
    }
    if scan.truncated {
        reasons.push("file limit reached".to_owned());
    }
    let denied = scan.coverage.permission_denied;
    if denied > 0 {
        reasons.push(format!("Permission denied: {denied}"));
    }
    // Legacy/deserialized scans have the old error count but no typed details.
    let other = scan.error_count.saturating_sub(denied);
    if other > 0 {
        reasons.push(format!("Other or unclassified errors: {other}"));
    }
    if reasons.is_empty() && !show_complete {
        return None;
    }
    let partial = !reasons.is_empty();
    let mut block = panel(p)
        .child(heading(
            if partial {
                "Partial scan"
            } else {
                "Scan coverage"
            },
            p,
        ))
        .child(label(
            if partial {
                format!(
                    "{} · Files and totals reflect only available data.",
                    reasons.join(" · ")
                )
            } else {
                "The last scan reported no read errors within its scope.".to_owned()
            },
            p.muted,
        ));
    if show_complete {
        block = block.child(label(
            format!(
                "Excluded directories: {} · Skipped symbolic links: {}. This is scan coverage, not a permissions audit.",
                scan.excluded_directories, scan.skipped_links
            ),
            p.dim,
        ));
    }
    if !scan.coverage.samples.is_empty() {
        block = block.child(label(
            format!(
                "Showing {} of {} errors in the selected folder",
                scan.coverage.samples.len(),
                scan.error_count
            ),
            p.dim,
        ));
        for issue in &scan.coverage.samples {
            let reason = match issue.kind {
                IssueKind::PermissionDenied => "Permission denied",
                IssueKind::ChangedDuringScan => "Path changed during scan",
                IssueKind::Other => "Could not read path",
            };
            let path = match &issue.relative_path {
                Some(path) if path.as_os_str().is_empty() => "Scanned root".to_owned(),
                Some(path) => typography::path_label(path),
                None => "Path not reported".to_owned(),
            };
            block = block.child(
                label(format!("{reason} · {path}"), p.muted)
                    .min_w_0()
                    .truncate(),
            );
        }
    }
    Some(block)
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

fn folder_toolbar(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .when(this.folder_trail.can_step(FolderStep::Back), |row| {
            row.child(action(
                "files-folder-back",
                "Back",
                p,
                false,
                |this, _, window, cx| step_file_history(this, FolderStep::Back, window, cx),
                cx,
            ))
        })
        .when(this.folder_trail.can_step(FolderStep::Forward), |row| {
            row.child(action(
                "files-folder-forward",
                "Forward",
                p,
                false,
                |this, _, window, cx| step_file_history(this, FolderStep::Forward, window, cx),
                cx,
            ))
        })
}

fn folder_browser(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let Some(path) = &this.folder_path else {
        return folder_toolbar(this, p, cx).child(action(
            "browse-folders",
            "Browse folders",
            p,
            false,
            |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.set_files_folder(Some(Default::default()), cx);
            },
            cx,
        ));
    };
    let current = if path.as_os_str().is_empty() {
        "Scanned root".into()
    } else {
        typography::path_label(path)
    };
    let children = this
        .files_in_folder()
        .map_or(0, |folder| folder.children.len());
    div()
        .on_action(cx.listener(|this, _: &GoToParentFolder, window, cx| {
            // Scope buttons/rows can disappear after moving to their parent.
            // Only intercept the shortcut in this subtree: search and other
            // stable controls handle it at the workspace without losing focus.
            if this.folder_path.as_deref().and_then(Path::parent).is_some() {
                window.focus(&this.focus, cx);
                this.files_folder_up(cx);
            }
            cx.stop_propagation();
        }))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            folder_toolbar(this, p, cx)
                .child(action(
                    "all-scanned-files",
                    "All files",
                    p,
                    false,
                    |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        this.set_files_folder(None, cx);
                    },
                    cx,
                ))
                .when(!path.as_os_str().is_empty(), |row| {
                    row.child(action(
                        "files-folder-up",
                        "Up",
                        p,
                        false,
                        |this, _, window, cx| {
                            window.focus(&this.focus, cx);
                            this.files_folder_up(cx);
                        },
                        cx,
                    ))
                    .child(action(
                        "files-folder-root",
                        "Root",
                        p,
                        false,
                        |this, _, window, cx| {
                            window.focus(&this.focus, cx);
                            this.set_files_folder(Some(Default::default()), cx);
                        },
                        cx,
                    ))
                })
                .child(label(current, p.text).min_w_0().truncate()),
        )
        .when(children > 0, |browser| {
            browser.child(
                uniform_list(
                    "indexed-folders",
                    children,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        let Some(folder) = this.files_in_folder() else {
                            return Vec::new();
                        };
                        range
                            .filter_map(|i| folder.children.get(i).map(|path| (i, path)))
                            .map(|(i, path)| {
                                let title = typography::path_label(
                                    path.file_name().map(Path::new).unwrap_or(path),
                                );
                                let data = this.folders.as_ref().and_then(|index| index.get(path));
                                let target = path.clone();
                                div()
                                    .id(("indexed-folder", i))
                                    .tab_index(0)
                                    .h(px(30.))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2()
                                    .border_1()
                                    .rounded(px(6.))
                                    .border_color(transparent_black())
                                    .focus_visible(move |style| style.border_color(rgb(p.focus)))
                                    .cursor_pointer()
                                    .hover(move |style| style.bg(rgb(p.active)))
                                    .child(label("Folder", p.muted))
                                    .child(label(title, p.text).flex_1().min_w_0().truncate())
                                    .when_some(data, |row, folder| {
                                        row.child(
                                            label(human_bytes(folder.total.bytes), p.muted)
                                                .flex_none(),
                                        )
                                    })
                                    .child(label("›", p.muted))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        // The row is removed when opening its child scope.
                                        window.focus(&this.focus, cx);
                                        this.set_files_folder(Some(target.clone()), cx);
                                    }))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&this.folder_scroll)
                .h(px((children.min(4) * 30) as f32))
                .w_full(),
            )
        })
        .child(label("Only folders with indexed files are shown.", p.muted))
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
        .when(this.folder_path.is_some(), |bar| {
            bar.child(div().flex().child(subfolder_toggle(this, p, cx)))
        })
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

fn close_file_details(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if let Some(details) = this.file_inspection.take() {
        window.focus(details.return_focus.as_ref().unwrap_or(&this.focus), cx);
        cx.notify();
    }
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

fn file_details(
    this: &Workspace,
    details: &FileInspection,
    p: Palette,
    compact: bool,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let entry = &details.entry;
    let clipboard_path = entry.path.to_str().map(str::to_owned);
    let metadata = |name, value: String| {
        div().flex_1().min_w_0().child(label(name, p.dim)).child(
            label(value, p.text)
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(typography::tabular()),
        )
    };
    let close = div()
        .id("close-file-details")
        .track_focus(&this.inspector_close_focus)
        .tab_index(0)
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |s| s.border_color(rgb(p.focus)))
        .hover(move |s| s.bg(rgb(p.active)))
        .cursor_pointer()
        .rounded(px(6.))
        .px_3()
        .py_1()
        .text_size(px(13.))
        .on_click(cx.listener(|this, _, window, cx| close_file_details(this, window, cx)))
        .child("Close");
    panel(p)
        .id("file-inspector")
        .gap_2()
        .when(compact, |panel| panel.p_2().gap_1())
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(reveal(
                    heading("File details", p),
                    ("file-inspector-heading", this.inspector_epoch),
                    this.motion && !cx.reduce_motion(),
                    150,
                    4.0,
                ))
                .child(close),
        )
        .child(label(
            "From last scan · category based on extension",
            p.muted,
        ))
        .child(
            div()
                .flex()
                .gap_2()
                .items_center()
                .child(path_cell(&entry.path, p))
                .when_some(clipboard_path, |row, value| {
                    row.child(action(
                        "copy-inspected-path",
                        if details.copied {
                            "Copied"
                        } else {
                            "Copy path"
                        },
                        p,
                        false,
                        move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                            if let Some(details) = this.file_inspection.as_mut() {
                                details.copied = true;
                            }
                            cx.notify();
                        },
                        cx,
                    ))
                }),
        )
        .child(
            div()
                .flex()
                .gap_3()
                .child(metadata(
                    "Category",
                    table_order::category_label(entry.category).to_owned(),
                ))
                .child(metadata("Logical size", format!("{} bytes", entry.bytes)))
                .child(metadata(
                    "Allocated on disk",
                    entry
                        .allocated
                        .map_or_else(|| "Unavailable".into(), human_bytes),
                ))
                .child(metadata("Modified", indexed_modified(entry.modified_secs))),
        )
}

fn sort_header<C: Copy + Eq + 'static>(
    columns: [(C, &'static str, Option<f32>); 3],
    id: &'static str,
    order: &TableOrder<C>,
    p: Palette,
    change_sort: fn(&mut Workspace, C, &mut Context<Workspace>),
    cx: &Context<Workspace>,
) -> Div {
    let mut header = div()
        .flex()
        .gap_3()
        .pb_1()
        .border_b_1()
        .border_color(rgb(p.border));
    for (index, (column, title, width)) in columns.into_iter().enumerate() {
        let selected = order.column == column;
        let arrow = match (selected, order.direction) {
            (false, _) => "↕",
            (true, Direction::Ascending) => "↑",
            (true, Direction::Descending) => "↓",
        };
        let mut cell = div()
            .id((id, index))
            .tab_index(0)
            .border_1()
            .border_color(transparent_black())
            .focus_visible(move |style| style.border_color(rgb(p.focus)))
            .rounded(px(5.))
            .flex()
            .items_center()
            .gap_1()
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
            .on_click(cx.listener(move |workspace, _, _, cx| change_sort(workspace, column, cx)));
        cell = if let Some(width) = width {
            cell.w(px(width)).flex_none()
        } else {
            cell.flex_1().min_w_0()
        };
        if index == columns.len() - 1 {
            cell = cell.justify_end();
        }
        header = header.child(cell);
    }
    header
}

fn compare_row(row: &pira_core::compare::Entry, p: Palette) -> Div {
    let state = table_order::difference_label(&row.difference);
    let size = |bytes: Option<u64>| bytes.map(human_bytes).unwrap_or_else(|| "—".into());
    let sizes = format!("{} / {}", size(row.left_bytes), size(row.right_bytes));
    div()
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
                .font_features(typography::tabular())
                .child(label(sizes, p.dim)),
        )
}

fn compare_results(this: &Workspace, count: usize, p: Palette, cx: &mut Context<Workspace>) -> Div {
    let base = panel(p)
        .child(heading(format!("{count} file paths"), p))
        .child(label(
            "Metadata only. Equal size does not prove equal contents.",
            p.muted,
        ));
    if count == 0 {
        return base.child(label("Neither folder contains comparable files.", p.dim));
    }
    let render_rows = cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
        let Some(rows) = &this.comparison else {
            return Vec::new();
        };
        range
            .filter_map(|i| {
                this.compare_order
                    .visible_index(i)
                    .and_then(|index| rows.get(index))
            })
            .map(|row| compare_row(row, p))
            .collect()
    });
    let list = uniform_list("compare-rows", count, render_rows)
        .track_scroll(&this.compare_scroll)
        .flex_1()
        .w_full();
    base.h(px(360.))
        .child(sort_header(
            [
                (CompareColumn::Path, "RELATIVE PATH", None),
                (CompareColumn::Status, "STATUS", Some(150.)),
                (CompareColumn::Sizes, "FIRST / SECOND", Some(156.)),
            ],
            "compare-sort",
            &this.compare_order,
            p,
            Workspace::sort_comparison,
            cx,
        ))
        .when(this.compare_order.pending, |panel| {
            panel.child(label("Sorting…", p.dim))
        })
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

const STORAGE_PAGES: [Page; 5] = [
    Page::Overview,
    Page::Files,
    Page::Cleanup,
    Page::Duplicates,
    Page::Health,
];
const MORE_PAGES: [Page; 7] = [
    Page::Compare,
    Page::History,
    Page::Catalog,
    Page::Backups,
    Page::Remote,
    Page::Organizer,
    Page::Tools,
];

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        for (name, pages) in [
            ("STORAGE", STORAGE_PAGES.as_slice()),
            ("MORE TOOLS", MORE_PAGES.as_slice()),
        ] {
            links = links.child(div().flex_none().pt_1().child(caption(name, p)));
            for &page in pages {
                links = links.child(
                    div()
                        .id(("nav", page as usize))
                        .flex_none()
                        .tab_index(0)
                        .border_1()
                        .border_color(transparent_black())
                        .focus_visible(move |style| style.border_color(rgb(p.focus)))
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py(px(if compact { 5. } else { 8. }))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .bg(rgb(if self.page == page { p.active } else { p.side }))
                        .hover(move |s| s.bg(rgb(p.active)))
                        .when(self.page == page, |row| {
                            row.child(
                                div()
                                    .absolute()
                                    .left(px(2.))
                                    .top(px(9.))
                                    .bottom(px(9.))
                                    .w(px(2.))
                                    .rounded(px(2.))
                                    .bg(rgb(p.muted)),
                            )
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
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.page != page && !this.add_server_open() {
                                #[cfg(target_os = "linux")]
                                if this.organizer.actions.committing || this.manual_hold.committing
                                {
                                    return;
                                }
                                if this.page == Page::Remote {
                                    this.remote.leave(window, cx);
                                }
                                if this.page == Page::Catalog {
                                    this.saved_catalog.refresh_confirm = false;
                                    this.saved_catalog.close_store_form();
                                }
                                if this.page == Page::Backups {
                                    this.saved_backup.dismiss_review();
                                }
                                if this.page == Page::Organizer {
                                    this.organizer.clear_preview();
                                    #[cfg(target_os = "linux")]
                                    this.organizer.actions.leave();
                                }
                                #[cfg(target_os = "linux")]
                                if this.page == Page::Cleanup {
                                    this.manual_hold.leave();
                                }
                                if this.page == Page::History {
                                    this.space_history.invalidate();
                                }
                                #[cfg(windows)]
                                if this.page == Page::Health {
                                    this.windows_health.leave();
                                }
                                #[cfg(target_os = "macos")]
                                if this.page == Page::Health {
                                    this.macos_health.leave();
                                }
                                #[cfg(target_os = "linux")]
                                if this.page == Page::Health {
                                    this.smart_review.reset_inventory();
                                    this.smart_discovery.leave();
                                    this.smart_manual = false;
                                }
                                #[cfg(target_os = "linux")]
                                if this.page == Page::Duplicates {
                                    this.duplicate_review.reset();
                                }
                                this.largest_file_menu = None;
                                this.page = page;
                                #[cfg(target_os = "linux")]
                                if page == Page::Health {
                                    this.find_smart_devices(cx);
                                }
                                this.file_inspection = None;
                                this.categories_open = false;
                                this.motion_epoch = this.motion_epoch.wrapping_add(1);
                                cx.notify();
                            }
                        })),
                );
            }
        }
        let nav = nav.child(links).child(appearance_controls::render(
            self,
            if self.page == Page::Remote {
                "READ-ONLY SFTP"
            } else {
                "LOCAL & PRIVATE"
            },
            p,
            cx,
        ));
        let mut body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_4()
            .p(px(if compact { 20. } else { 28. }))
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
                            .child(caption(
                                if self.page == Page::Remote {
                                    "SFTP / WORKSPACE"
                                } else {
                                    "LOCAL STORAGE / WORKSPACE"
                                },
                                p,
                            ))
                            .child(reveal(
                                div()
                                    .text_size(px(if compact { 29. } else { 36. }))
                                    .line_height(px(if compact { 35. } else { 42. }))
                                    .font_weight(FontWeight::BOLD)
                                    .child(self.page.title()),
                                ("page-heading", self.motion_epoch),
                                self.motion && !cx.reduce_motion(),
                                210,
                                7.0,
                            ))
                            .child(
                                label(self.page.description(), p.muted)
                                    .text_size(px(14.))
                                    .line_height(px(21.)),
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
                            && self.cancel.is_none()
                            && !self.picker_open,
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
                    .when(self.cancel.is_some() && self.page != Page::Remote, |d| {
                        d.child(action(
                            "cancel",
                            "Cancel",
                            p,
                            false,
                            |this, _, _, cx| this.stop(cx),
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
                    ),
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
                        let frac = **bytes as f32 / s.logical_bytes.max(1) as f32;
                        band = band.child(div().h_full().w(relative(frac)).bg(rgb(shades[i % 6])));
                        legend = legend.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().size(px(8.)).bg(rgb(shades[i % 6])))
                                .child(label(format!("{c:?}  {}", human_bytes(**bytes)), p.muted)),
                        );
                    }
                    body = body.child(
                        panel(p)
                            .child(heading("Storage composition", p))
                            .child(label("Logical size by file category", p.dim))
                            .child(band)
                            .child(legend),
                    );
                    body = body.child(overview_files::largest(self, s, p, compact, cx));
                    body = body.children(overview_files::coverage_footer(self, s, p, cx));
                } else {
                    body = body.child(empty(
                        "Select a local folder to see its storage breakdown.",
                        p,
                    ));
                }
            }
            Page::Files => {
                if let Some(s) = &self.scan {
                    if let Some(warning) = scan_coverage(s, p, false) {
                        body = body.child(warning);
                    }
                    if let Some(details) = &self.file_inspection {
                        body = body.child(file_details(self, details, p, compact, cx));
                    }
                    let count = self.visible_file_count(s);
                    let filtered = self.matched_files.is_some() || self.filter_pending;
                    let available = self.files_in_folder().map_or(s.files.len(), |folder| {
                        if self.include_subfolders {
                            usize::try_from(folder.total.files).unwrap_or(s.files.len())
                        } else {
                            folder.files.len()
                        }
                    });
                    body = body.child(
                        panel(p)
                            .h(px(if self.folder_path.is_some() {
                                574.
                            } else {
                                476.
                            }))
                            .child(heading(
                                if filtered {
                                    format!("{count} of {available} files")
                                } else {
                                    format!("{} files", s.files.len())
                                },
                                p,
                            ))
                            .child(folder_browser(self, p, cx))
                            .child(files_toolbar(self, p, cx))
                            .when(self.filter_pending, |panel| {
                                panel.child(label("Updating file results…", p.dim))
                            })
                            .when(!s.files.is_empty(), |panel| {
                                panel.child(
                                    sort_header(
                                        [
                                            (FileColumn::Path, "NAME / PATH", None),
                                            (FileColumn::Category, "CATEGORY", Some(105.)),
                                            (FileColumn::Size, "LOGICAL SIZE", Some(104.)),
                                        ],
                                        "files-sort",
                                        &self.file_order,
                                        p,
                                        Workspace::sort_files,
                                        cx,
                                    )
                                    .child(div().w(px(32.)).flex_none()),
                                )
                            })
                            .when(self.file_order.pending, |panel| {
                                panel.child(label("Sorting…", p.dim))
                            })
                            .when(count == 0, |panel| {
                                panel.child(label(
                                    if self.filter_pending {
                                        "Preparing results…"
                                    } else if available == 0 && self.folder_path.is_some() {
                                        if self.include_subfolders {
                                            "No indexed files in this folder or its subfolders."
                                        } else {
                                            "No indexed files directly in this folder."
                                        }
                                    } else if s.files.is_empty() {
                                        "No files were indexed in this snapshot."
                                    } else {
                                        "No matches among indexed files. Try a different name, path or category."
                                    },
                                    p.muted,
                                ))
                            })
                            .when(count != 0, |panel| {
                                panel.child(
                                    uniform_list(
                                        "files",
                                        count,
                                        cx.processor(
                                            move |this, range: std::ops::Range<usize>, _, cx| {
                                                let Some(s) = &this.scan else {
                                                    return Vec::new();
                                                };
                                                range
                                                    .filter_map(|i| {
                                                        this.visible_file_index(i)
                                                            .and_then(|index| s.files.get(index))
                                                    })
                                                    .map(|e| {
                                                        file_row(
                                                            e.path
                                                                .strip_prefix(&s.root)
                                                                .unwrap_or(&e.path),
                                                            table_order::category_label(e.category)
                                                                .to_owned(),
                                                            e.bytes,
                                                            p,
                                                        )
                                                        .child(file_details_button(
                                                            e,
                                                            this.file_inspection
                                                                .as_ref()
                                                                .is_some_and(|d| {
                                                                    d.entry.path == e.path
                                                                }),
                                                            p,
                                                            cx,
                                                        ))
                                                    })
                                                    .collect::<Vec<_>>()
                                            },
                                        ),
                                    )
                                    .track_scroll(&self.files_scroll)
                                    .flex_1()
                                    .w_full(),
                                )
                            }),
                    );
                } else {
                    body = body.child(empty("Scan a folder first.", p));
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
                    body = body.child(cleanup_panel::suggestions(self, p, cx));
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
                #[cfg(target_os = "linux")]
                let results = duplicate_panel::render(self, p, cx);
                #[cfg(not(target_os = "linux"))]
                let results = duplicate_results(self, p, cx);
                body = body.child(results.unwrap_or_else(|| {
                    empty(
                        if self.scan.is_some() {
                            if self.cancel.is_some() {
                                "Checking file content…"
                            } else {
                                "Start the read-only duplicate search."
                            }
                        } else {
                            "Scan a folder before looking for duplicates."
                        },
                        p,
                    )
                }));
            }
            Page::Compare => {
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
                    body = body.child(compare_results(self, rows.len(), p, cx));
                } else if self.root.is_none() {
                    body = body.child(empty("Choose a folder to start the comparison.", p));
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
                if let Some(coverage) = self
                    .scan
                    .as_ref()
                    .and_then(|scan| scan_coverage(scan, p, false))
                {
                    body = body.child(coverage);
                }
            }
            Page::History => body = body.child(space_history_panel(self, p, cx)),
            Page::Organizer => body = body.child(organizer_panel(self, p, cx)),
            Page::Remote => body = body.child(remote_panel::render(self, p, cx)),
            Page::Backups => body = body.child(saved_backup_panel(self, p, cx)),
            Page::Catalog => body = body.child(saved_catalog_panel(self, p, cx)),
            Page::Tools => {
                body = body.child(
                    panel(p)
                        .child(heading(format!("{} available tools", self.tools.len()), p))
                        .children(self.tools.iter().map(|tool| {
                            div()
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
                        })),
                );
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
        let workspace_scroll = div()
            .id(("workspace-scroll", self.page as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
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
                if this.add_server_open()
                    && event.keystroke.key == "escape"
                    && event.keystroke.modifiers.number_of_modifiers() == 0
                {
                    cx.stop_propagation();
                    this.close_add_server(window, cx);
                }
                if this.page == Page::Overview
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
            .key_context(if trash_open {
                "PiraOverviewTrash"
            } else {
                match (
                    self.page == Page::Files && self.scan.is_some(),
                    self.categories_open,
                    self.file_inspection.is_some(),
                ) {
                    (true, true, true) => "Pira PiraFiles CategoryChooser FileDetails",
                    (true, true, false) => "Pira PiraFiles CategoryChooser",
                    (true, false, true) => "Pira PiraFiles FileDetails",
                    (true, false, false) => "Pira PiraFiles",
                    _ if self.page == Page::Overview && self.file_inspection.is_some() => {
                        "Pira PiraOverview FileDetails"
                    }
                    _ if self.page == Page::Overview => "Pira PiraOverview",
                    _ => "Pira",
                }
            })
            .on_action(cx.listener(|this, _: &GoToParentChart, window, cx| {
                crate::folder_rings::drill_up(this, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusFileSearch, window, cx| {
                window.focus(&this.file_query.read(cx).focus_handle(cx), cx);
            }))
            .on_action(cx.listener(|this, _: &GoToParentFolder, _, cx| {
                this.files_folder_up(cx);
            }))
            .on_action(cx.listener(|this, _: &GoBackInFiles, window, cx| {
                step_file_history(this, FolderStep::Back, window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoForwardInFiles, window, cx| {
                step_file_history(this, FolderStep::Forward, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseCategoryChooser, window, cx| {
                this.categories_open = false;
                window.focus(&this.category_focus, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CloseFileDetails, window, cx| {
                close_file_details(this, window, cx)
            }))
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .on_action(cx.listener(|this, _: &NextControl, window, cx| {
                if this.add_server_open() {
                    cx.stop_propagation();
                    this.focus_add_server_control(false, window, cx);
                } else {
                    window.focus_next(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PreviousControl, window, cx| {
                if this.add_server_open() {
                    cx.stop_propagation();
                    this.focus_add_server_control(true, window, cx);
                } else {
                    window.focus_prev(cx);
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
                    .child(workspace_scroll.child(body))
                    .child(
                        div()
                            .h(px(35.))
                            .flex()
                            .items_center()
                            .px_4()
                            .border_t_1()
                            .border_color(rgb(p.border))
                            .child(div().flex_1().min_w_0().truncate().child(label(
                                if self.page == Page::Remote {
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
                                },
                                p.muted,
                            )))
                            .child(label(
                                if self.page == Page::Remote {
                                    "READ-ONLY SFTP"
                                } else {
                                    "LOCAL PREVIEW"
                                },
                                p.dim,
                            )),
                    ),
            )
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

#[cfg(test)]
mod file_detail_tests {
    use super::indexed_modified;

    #[test]
    fn indexed_modification_is_utc_or_unavailable() {
        assert_eq!(indexed_modified(Some(0)), "1970-01-01 00:00 UTC");
        assert_eq!(indexed_modified(Some(1712345678)), "2024-04-05 19:34 UTC");
        assert_eq!(indexed_modified(Some(u64::MAX)), "Unavailable");
        assert_eq!(indexed_modified(None), "Unavailable");
    }
}
