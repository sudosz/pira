//! Shared Properties for indexed folders and files.
mod archive_preview;
#[cfg(target_os = "linux")]
mod archive_verification;
mod checksum_preview;
mod facts;
use super::{FullPathTip, Palette, heading, health_capacity, indexed_modified, label, panel};
use crate::{
    table_order, typography,
    workspace::{Page, Workspace},
};
use gpui::{
    ClipboardItem, Context, Div, FocusHandle, FontWeight, Role, Window, div, prelude::*, px, rgb,
    transparent_black,
};
use pira_core::{file_preview, human_bytes, scan::Entry};
use std::path::{Path, PathBuf};

pub(crate) struct FileInspection {
    pub(crate) item: Item,
    return_focus: Option<FocusHandle>,
    copied: bool,
    preview: FilePreview,
    archive: archive_preview::State,
    #[cfg(target_os = "linux")]
    archive_verify: archive_verification::State,
    checksum: checksum_preview::State,
    tab: Tab,
    metadata: Option<Option<facts::Facts>>,
}

pub(crate) enum Item {
    File(Entry),
    Folder {
        path: PathBuf,
        bytes: u64,
        allocated: Option<u64>,
        files: u64,
        folders: u64,
        partial: bool,
    },
}

impl Item {
    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::File(entry) => &entry.path,
            Self::Folder { path, .. } => path,
        }
    }

    fn is_folder(&self) -> bool {
        matches!(self, Self::Folder { .. })
    }
}

enum FilePreview {
    Idle,
    Loading,
    Finished(Result<file_preview::TextPreview, file_preview::Unavailable>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    General = 0,
    Permissions = 1,
}

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Permissions => "Permissions",
        }
    }
}

pub(super) fn open(
    this: &mut Workspace,
    entry: Entry,
    return_focus: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    open_item(this, Item::File(entry), return_focus, window, cx);
}

fn open_folder(
    this: &mut Workspace,
    relative: &Path,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(scan) = this.scan.as_ref() else {
        return;
    };
    let Some(folder) = this
        .folders
        .as_ref()
        .and_then(|folders| folders.get(relative))
    else {
        return;
    };
    let root = relative.as_os_str().is_empty();
    let item = Item::Folder {
        path: if root {
            scan.root.clone()
        } else {
            scan.root.join(relative)
        },
        bytes: folder.total.bytes,
        allocated: root.then_some(scan.allocated_bytes).flatten(),
        files: folder.total.files,
        folders: folder.descendants,
        partial: scan.cancelled
            || scan.truncated
            || scan.error_count > 0
            || scan.excluded_directories > 0,
    };
    open_item(
        this,
        item,
        Some(this.folder_properties_focus.clone()),
        window,
        cx,
    );
}

pub(super) fn folder_button(
    this: &Workspace,
    relative: &Path,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let relative = relative.to_path_buf();
    let page = this.page;
    let expected_location = super::file_location_menu::location_path(this);
    let text = if page == Page::Files && this.folder_path.is_none() {
        "Root properties"
    } else {
        "Properties"
    };
    super::chart_button(
        "indexed-folder-properties",
        p,
        move |this, _, window, cx| {
            if this.page == page
                && (page != Page::Files
                    || (this.file_location_menu_open
                        && super::file_location_menu::location_path(this) == expected_location))
            {
                this.file_location_menu_open = false;
                open_folder(this, &relative, window, cx);
            }
        },
        cx,
    )
    .when(page == Page::Files, |button| {
        button
            .h(px(34.))
            .track_focus(&this.file_location_action_focus[0])
    })
    .when(page != Page::Files, |button| {
        button.track_focus(&this.folder_properties_focus)
    })
    .aria_label(if text == "Properties" {
        "Folder properties"
    } else {
        text
    })
    .border_color(rgb(p.border))
    .hover(move |style| style.bg(rgb(p.active)))
    .child(label(text, p.text))
}

fn open_item(
    this: &mut Workspace,
    item: Item,
    return_focus: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let path = item.path().to_owned();
    let folder = item.is_folder();
    this.file_inspection = Some(FileInspection {
        item,
        return_focus,
        copied: false,
        preview: FilePreview::Idle,
        archive: Default::default(),
        #[cfg(target_os = "linux")]
        archive_verify: archive_verification::State::new(cx),
        checksum: checksum_preview::State::new(cx),
        tab: Tab::General,
        metadata: None,
    });
    this.inspector_epoch = this.inspector_epoch.wrapping_add(1);
    let epoch = this.inspector_epoch;
    let metadata = cx.background_spawn(async move { facts::read(&path, folder) });
    cx.spawn(async move |weak, cx| {
        let result = metadata.await;
        let _ = weak.update(cx, |this, cx| {
            if this.inspector_epoch == epoch
                && let Some(details) = this.file_inspection.as_mut()
            {
                details.metadata = Some(result);
                cx.notify();
            }
        });
    })
    .detach();
    window.focus(&this.inspector_close_focus, cx);
    cx.notify();
}

pub(super) fn close(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if let Some(details) = this.file_inspection.take() {
        window.focus(details.return_focus.as_ref().unwrap_or(&this.focus), cx);
        cx.notify();
    }
}

fn exact_clipboard_text(path: &Path) -> Option<String> {
    path.to_str().map(str::to_owned)
}

pub(super) fn can_copy(path: &Path) -> bool {
    path.to_str().is_some()
}

pub(super) fn copy_path(path: &Path, cx: &mut Context<Workspace>) -> bool {
    if let Some(text) = exact_clipboard_text(path) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    } else {
        false
    }
}

fn preview(this: &mut Workspace, cx: &mut Context<Workspace>) {
    let Some(details) = this.file_inspection.as_mut() else {
        return;
    };
    let Item::File(entry) = &details.item else {
        return;
    };
    if !matches!(details.preview, FilePreview::Idle) || file_preview::eligibility(entry).is_err() {
        return;
    }
    let entry = entry.clone();
    details.preview = FilePreview::Loading;
    let epoch = this.inspector_epoch;
    let read = cx.background_spawn(async move { file_preview::read(&entry) });
    cx.spawn(async move |weak, cx| {
        let result = read.await;
        let _ = weak.update(cx, |this, cx| {
            if this.inspector_epoch == epoch
                && let Some(details) = this.file_inspection.as_mut()
            {
                details.preview = FilePreview::Finished(result);
                cx.notify();
            }
        });
    })
    .detach();
    cx.notify();
}

fn allow_preview_control(details: &FileInspection) -> bool {
    details.tab == Tab::General
        && matches!(details.preview, FilePreview::Idle)
        && matches!(&details.item, Item::File(entry) if file_preview::eligibility(entry).is_ok())
}

pub(super) fn cycle_focus(
    this: &Workspace,
    previous: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(details) = this.file_inspection.as_ref() else {
        return;
    };
    let mut controls = Vec::with_capacity(5);
    controls.push(&this.inspector_close_focus);
    controls.extend(&this.inspector_tab_focus);
    if details.tab == Tab::General && can_copy(details.item.path()) {
        controls.push(&this.inspector_copy_focus);
    }
    if allow_preview_control(details)
        || (details.tab == Tab::General
            && matches!(&details.item, Item::File(entry) if details.archive.can_inspect(entry)))
    {
        controls.push(&this.inspector_preview_focus);
    }
    if details.tab == Tab::General {
        let (previous, next) = details.archive.controls();
        if previous {
            controls.push(&this.inspector_archive_page_focus[0]);
        }
        if next {
            controls.push(&this.inspector_archive_page_focus[1]);
        }
    }
    #[cfg(target_os = "linux")]
    if details.tab == Tab::General {
        controls.extend(details.archive_verify.controls(details));
    }
    if details.tab == Tab::General
        && let Item::File(entry) = &details.item
    {
        #[cfg(target_os = "linux")]
        let checksum_visible = !details.archive_verify.active();
        #[cfg(not(target_os = "linux"))]
        let checksum_visible = true;
        if checksum_visible {
            controls.extend(details.checksum.controls(entry).into_iter().flatten());
        }
    }
    let next = match controls.iter().position(|handle| handle.is_focused(window)) {
        Some(index) if previous => (index + controls.len() - 1) % controls.len(),
        Some(index) => (index + 1) % controls.len(),
        None if previous => controls.len() - 1,
        None => 0,
    };
    window.focus(controls[next], cx);
}

fn control(
    id: impl Into<gpui::ElementId>,
    text: &'static str,
    focus: &FocusHandle,
    p: Palette,
    cx: &Context<Workspace>,
    handler: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut Window, &mut Context<Workspace>) + 'static,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(text)
        .flex_none()
        .track_focus(focus)
        .tab_index(0)
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |s| s.border_color(rgb(p.focus)))
        .cursor_pointer()
        .rounded(px(7.))
        .px_3()
        .py_2()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(p.active))
        .text_color(rgb(p.text))
        .hover(|s| s.opacity(0.88))
        .active(|s| s.opacity(0.72))
        .on_click(cx.listener(handler))
        .child(text)
}

fn fact(name: &'static str, value: impl Into<gpui::SharedString>, p: Palette) -> Div {
    div()
        .flex()
        .items_baseline()
        .gap_2()
        .child(label(name, p.muted).w(px(112.)).flex_none())
        .child(
            label(value, p.text)
                .flex_1()
                .min_w_0()
                .font(typography::mono())
                .font_features(typography::tabular()),
        )
}

fn bytes_label(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} bytes")
    } else {
        format!("{} · {bytes} bytes", human_bytes(bytes))
    }
}

fn named_path(path: &Path, p: Palette) -> impl IntoElement {
    let full = typography::path_label(path);
    let tip = full.clone();
    super::path_text(path, false, p)
        .id("inspected-path")
        .role(gpui::Role::Group)
        .aria_label(full)
        .min_w_0()
        .flex_1()
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: tip.clone(),
                palette: p,
            })
            .into()
        })
}

fn tabs(
    this: &Workspace,
    details: &FileInspection,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    div()
        .id("item-properties-tabs")
        .role(Role::TabList)
        .aria_label("Properties sections")
        .flex()
        .items_center()
        .gap_1()
        .p_1()
        .rounded(px(8.))
        .bg(rgb(p.active))
        .children([Tab::General, Tab::Permissions].into_iter().map(|tab| {
            let selected = tab == details.tab;
            div()
                .id(("properties-tab", tab as usize))
                .role(Role::Tab)
                .aria_selected(selected)
                .aria_label(tab.label())
                .track_focus(&this.inspector_tab_focus[tab as usize])
                .tab_index(0)
                .px_3()
                .py_1()
                .rounded(px(6.))
                .border_1()
                .border_color(if selected {
                    rgb(p.border).into()
                } else {
                    transparent_black()
                })
                .when(selected, |tab| tab.bg(rgb(p.panel)))
                .hover(move |style| style.bg(rgb(p.panel)))
                .focus_visible(move |style| style.border_color(rgb(p.focus)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| select_tab(this, tab, window, cx)))
                .on_key_down(
                    cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                        let next = match event.keystroke.key.as_str() {
                            "left" | "right" => {
                                if tab == Tab::General {
                                    Tab::Permissions
                                } else {
                                    Tab::General
                                }
                            }
                            "home" => Tab::General,
                            "end" => Tab::Permissions,
                            _ => return,
                        };
                        if event.keystroke.modifiers.number_of_modifiers() == 0 {
                            cx.stop_propagation();
                            select_tab(this, next, window, cx);
                        }
                    }),
                )
                .child(
                    label(tab.label(), if selected { p.text } else { p.muted }).font_weight(
                        if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        },
                    ),
                )
        }))
}

fn select_tab(this: &mut Workspace, tab: Tab, window: &mut Window, cx: &mut Context<Workspace>) {
    if let Some(details) = this.file_inspection.as_mut() {
        #[cfg(target_os = "linux")]
        if details.tab != tab {
            details.archive_verify.cancel();
        }
        details.tab = tab;
        window.focus(&this.inspector_tab_focus[tab as usize], cx);
        cx.notify();
    }
}

pub(super) fn dialog(
    this: &Workspace,
    details: &FileInspection,
    window_height: gpui::Pixels,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let path = details.item.path();
    let name = typography::path_label(path.file_name().map(Path::new).unwrap_or(path));
    let folder = details.item.is_folder();
    let subtitle = if folder {
        "Folder properties"
    } else {
        "File properties"
    };
    div()
        .id("file-properties-layer")
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgb(0x000000).alpha(if this.dark { 0.63 } else { 0.40 }))
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .child(
            div()
                .id("file-properties-dialog")
                .role(Role::Dialog)
                .aria_label(subtitle)
                .w_full()
                .max_w(px(580.))
                .max_h((window_height - px(32.)).max(px(1.)))
                .overflow_y_scroll()
                .child(super::reveal(
                    panel(p)
                        .w_full()
                        .shadow_lg()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(39.))
                                                .rounded(px(9.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .border_1()
                                                .border_color(rgb(p.border))
                                                .bg(rgb(p.active))
                                                .child(item_icon(folder, p)),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .child(label(subtitle, p.muted))
                                                .child(heading(name, p).truncate()),
                                        ),
                                )
                                .child(control(
                                    "close-file-details",
                                    "Close",
                                    &this.inspector_close_focus,
                                    p,
                                    cx,
                                    |this, _, window, cx| close(this, window, cx),
                                )),
                        )
                        .child(tabs(this, details, p, cx))
                        .child(match details.tab {
                            Tab::General => general(this, details, p, cx),
                            Tab::Permissions => permissions(details, p),
                        }),
                    ("properties-dialog-entrance", this.inspector_epoch),
                    this.motion && !cx.reduce_motion(),
                    140,
                    0.0,
                )),
        )
}

// Native, decorative line geometry; the name adjacent to this icon describes the item.
fn item_icon(folder: bool, p: Palette) -> impl IntoElement {
    use gpui::{PathBuilder, canvas, point};
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let at = |x, y| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            let mut path = PathBuilder::stroke(px(1.4));
            let strokes: &[&[(f32, f32)]] = if folder {
                &[&[
                    (2., 6.),
                    (2., 16.),
                    (18., 16.),
                    (18., 6.),
                    (10., 6.),
                    (8., 4.),
                    (2., 4.),
                    (2., 6.),
                ]]
            } else {
                &[
                    &[
                        (4., 2.),
                        (12., 2.),
                        (17., 7.),
                        (17., 18.),
                        (4., 18.),
                        (4., 2.),
                    ],
                    &[(12., 2.), (12., 7.), (17., 7.)],
                    &[(7., 11.), (14., 11.)],
                    &[(7., 14.), (13., 14.)],
                ]
            };
            for stroke in strokes {
                let ((x, y), tail) = stroke.split_first().unwrap();
                path.move_to(at(*x, *y));
                for &(x, y) in tail {
                    path.line_to(at(x, y));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(p.text));
            }
        },
    )
    .size(px(20.))
}

fn general(
    this: &Workspace,
    details: &FileInspection,
    p: Palette,
    cx: &Context<Workspace>,
) -> gpui::Stateful<Div> {
    let path = details.item.path();
    let folder = details.item.is_folder();
    let (kind, logical, allocated) = match &details.item {
        Item::File(entry) => (
            format!("File · {}", table_order::category_label(entry.category)),
            entry.bytes,
            entry.allocated,
        ),
        Item::Folder {
            bytes, allocated, ..
        } => ("Folder".into(), *bytes, *allocated),
    };
    let item = div()
        .id("properties-general")
        .role(Role::TabPanel)
        .aria_label("General")
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(fact("Kind", kind, p))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(label("Location", p.muted).w(px(112.)).flex_none())
                        .child(named_path(path, p))
                        .when(can_copy(path), |row| {
                            row.child(control(
                                "copy-inspected-path",
                                if details.copied {
                                    "Copied"
                                } else {
                                    "Copy path"
                                },
                                &this.inspector_copy_focus,
                                p,
                                cx,
                                |this, _, _, cx| {
                                    if let Some(details) = this.file_inspection.as_mut() {
                                        details.copied = copy_path(details.item.path(), cx);
                                        cx.notify();
                                    }
                                },
                            ))
                        }),
                )
                .when(!can_copy(path), |section| {
                    section.child(label(
                        "This path cannot be copied exactly as Unicode text.",
                        p.muted,
                    ))
                })
                .child(fact("Logical size", bytes_label(logical), p))
                .child(fact(
                    "Size on disk",
                    allocated.map_or_else(|| "Unavailable".into(), bytes_label),
                    p,
                ))
                .when(folder && allocated.is_none(), |section| {
                    section.child(label(
                        "Unique allocated bytes are not indexed for this folder.",
                        p.dim,
                    ))
                })
                .when_some(
                    match &details.item {
                        Item::Folder { files, folders, .. } => Some(format!(
                            "{files} {} · {folders} {}",
                            if *files == 1 { "file" } else { "files" },
                            if *folders == 1 {
                                "subfolder"
                            } else {
                                "subfolders"
                            },
                        )),
                        Item::File(_) => None,
                    },
                    |section, content| section.child(fact("Indexed content", content, p)),
                ),
        )
        .when(!folder, |content| {
            content.child(label("Sizes are from the last scan.", p.dim))
        })
        .when(folder, |content| {
            let partial = matches!(&details.item, Item::Folder { partial: true, .. });
            content.child(label(
                if partial {
                    "Partial scan. Empty and unindexed branches are not counted."
                } else {
                    "Scan totals exclude empty branches and links."
                },
                p.dim,
            ))
        });
    let mut times = section(p).child(label("Timestamps", p.text).font_weight(FontWeight::SEMIBOLD));
    match &details.metadata {
        None => {
            times = times.child(label("Reading current metadata…", p.muted));
            if let Item::File(entry) = &details.item {
                times = times.child(fact(
                    "Modified (indexed)",
                    indexed_modified(entry.modified_secs),
                    p,
                ));
            }
        }
        Some(None) => {
            times = times.child(label("Current metadata unavailable.", p.muted));
            if let Item::File(entry) = &details.item {
                times = times.child(fact(
                    "Modified (indexed)",
                    indexed_modified(entry.modified_secs),
                    p,
                ));
            }
        }
        Some(Some(meta)) => {
            times = times
                .child(fact("Created", indexed_modified(meta.created), p))
                .child(fact("Modified", indexed_modified(meta.modified), p))
                .child(fact("Accessed", indexed_modified(meta.accessed), p));
        }
    }
    item.child(times)
        .when(folder, |item| item.child(volume(details, p)))
        .when_some(
            match &details.item {
                Item::File(entry) => Some(entry),
                Item::Folder { .. } => None,
            },
            |item, entry| {
                let item = if pira_core::zip_inventory::zip_extension(&entry.path) {
                    item.child(archive_preview::render(this, details, entry, p, cx))
                } else {
                    item.child(preview_panel(this, details, entry, p, cx))
                };
                #[cfg(target_os = "linux")]
                let item = if details.archive_verify.active() {
                    item.child(label(
                        "Dismiss the member check to calculate a separate file checksum.",
                        p.muted,
                    ))
                } else {
                    item.child(checksum_preview::render(details, entry, p, cx))
                };
                #[cfg(not(target_os = "linux"))]
                let item = item.child(checksum_preview::render(details, entry, p, cx));
                item
            },
        )
}

fn section(p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .pt_3()
        .border_t_1()
        .border_color(rgb(p.border))
}

fn volume(details: &FileInspection, p: Palette) -> Div {
    let row = section(p).child(label("Volume space", p.text).font_weight(FontWeight::SEMIBOLD));
    match &details.metadata {
        None => row.child(label("Reading the folder’s filesystem…", p.muted)),
        Some(meta) => match meta.as_ref().and_then(|facts| facts.volume.as_ref()) {
            Some(sample) => row.child(health_capacity::space_summary(sample, p)),
            None => row.child(label(
                "Volume space unavailable for this location.",
                p.muted,
            )),
        },
    }
}

#[cfg(unix)]
fn access_bits(bits: u32) -> String {
    [(4, 'r'), (2, 'w'), (1, 'x')]
        .into_iter()
        .map(|(bit, symbol)| if bits & bit == 0 { '-' } else { symbol })
        .collect()
}

fn permissions(details: &FileInspection, p: Palette) -> gpui::Stateful<Div> {
    let row = div()
        .id("properties-permissions")
        .role(Role::TabPanel)
        .aria_label("Permissions")
        .flex()
        .flex_col()
        .gap_3();
    match &details.metadata {
        None => row.child(label("Reading current permissions…", p.muted)),
        Some(None) => row.child(label("Permissions unavailable for this item.", p.muted)),
        Some(Some(meta)) => match meta.permissions {
            #[cfg(unix)]
            facts::Permissions::Unix { mode, uid, gid } => row
                .child(fact(
                    "Owner",
                    format!("{} · UID {uid}", access_bits(mode >> 6)),
                    p,
                ))
                .child(fact(
                    "Group",
                    format!("{} · GID {gid}", access_bits(mode >> 3)),
                    p,
                ))
                .child(fact("Others", access_bits(mode), p))
                .child(fact("Mode", format!("{mode:04o}"), p))
                .child(label(
                    if details.item.is_folder() {
                        "r read · w write · x traverse"
                    } else {
                        "r read · w write · x execute"
                    },
                    p.dim,
                ))
                .child(label(
                    "Mode bits only. ACLs and effective access are not checked.",
                    p.muted,
                )),
            #[cfg(not(unix))]
            facts::Permissions::ReadOnlyAttribute(set) => row
                .child(fact(
                    "Read-only attribute",
                    if set { "Set" } else { "Not set" },
                    p,
                ))
                .child(label(
                    "Access-control lists and effective access are not checked.",
                    p.muted,
                )),
        },
    }
}

fn preview_panel(
    this: &Workspace,
    details: &FileInspection,
    entry: &Entry,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    let section = div()
        .flex()
        .flex_col()
        .gap_2()
        .pt_3()
        .border_t_1()
        .border_color(rgb(p.border))
        .child(label("Preview", p.text).font_weight(FontWeight::SEMIBOLD));
    match &details.preview {
        FilePreview::Idle => match file_preview::eligibility(entry) {
            Ok(()) => section
                .child(label(
                    "Read this file only when you request a preview.",
                    p.muted,
                ))
                .child(div().flex().child(control(
                    "load-file-preview",
                    "Load text preview",
                    &this.inspector_preview_focus,
                    p,
                    cx,
                    |this, _, window, cx| {
                        window.focus(&this.inspector_close_focus, cx);
                        preview(this, cx);
                    },
                ))),
            Err(reason) => section.child(label(reason.message(), p.muted)),
        },
        FilePreview::Loading => section.child(label("Loading text preview…", p.muted)),
        FilePreview::Finished(Err(reason)) => section.child(label(reason.message(), p.muted)),
        FilePreview::Finished(Ok(output)) if output.text.is_empty() => {
            section.child(label("This file is empty.", p.muted))
        }
        FilePreview::Finished(Ok(output)) => section
            .child(
                div()
                    .id("file-preview-text")
                    .max_h(px(166.))
                    .overflow_y_scroll()
                    .p_2()
                    .rounded(px(7.))
                    .bg(rgb(p.active))
                    .child(
                        label(output.text.clone(), p.text)
                            .text_size(px(13.))
                            .line_height(px(19.)),
                    ),
            )
            .when(output.abbreviated, |section| {
                section.child(label("Preview shortened for display.", p.muted))
            }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_modification_is_utc_or_unavailable() {
        assert_eq!(indexed_modified(Some(0)), "1970-01-01 00:00 UTC");
        assert_eq!(indexed_modified(Some(1712345678)), "2024-04-05 19:34 UTC");
        assert_eq!(indexed_modified(Some(u64::MAX)), "Unavailable");
        assert_eq!(indexed_modified(None), "Unavailable");
    }

    #[test]
    fn clipboard_path_keeps_exact_unicode_and_rejects_lossy_conversion() {
        let s = "/synthetic/کوییز-۱-Cafe\u{301}-測.txt";
        assert_eq!(
            exact_clipboard_text(Path::new(s)).unwrap().as_bytes(),
            s.as_bytes()
        );
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let invalid = std::ffi::OsStr::from_bytes(b"/synthetic/\xff");
            assert!(exact_clipboard_text(Path::new(invalid)).is_none());
        }
    }
}
