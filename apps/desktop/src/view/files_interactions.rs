use super::{Palette, explorer_name_cell, file_row_with_name_width, label, overview_files};
use crate::{table_order, workspace::Workspace};
use gpui::{
    Bounds, Context, DispatchPhase, Div, Focusable, HitboxBehavior, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Role, ScrollHandle, Toggled, canvas, div, fill, point,
    prelude::*, px, rgb, size,
};
use pira_core::scan::Entry;
use std::{cell::Cell, collections::BTreeSet, rc::Rc};

const SELECTION_LIMIT: usize = 4096;
pub(super) const RAIL_WIDTH: f32 = 12.;
#[derive(Clone, Copy)]
pub(super) struct ColumnMetrics {
    pub file_type: f32,
    pub category: f32,
    pub size: f32,
    pub modified: f32,
    pub gap: f32,
}
impl ColumnMetrics {
    pub fn for_compact(compact: bool) -> Self {
        // Reserve room for a real filename even when the selection checkbox
        // is present. Keep all five sort controls visible in both layouts.
        if compact {
            Self {
                file_type: 60.,
                category: 88.,
                size: 92.,
                modified: 94.,
                gap: 6.,
            }
        } else {
            Self {
                file_type: 72.,
                category: 132.,
                size: 104.,
                modified: 110.,
                gap: 12.,
            }
        }
    }
}
// Keep one virtual-list measurement for file/folder, hover, selection and
// focus. The state surface is inset within the pitch rather than changing it.
const ROW_PITCH: f32 = 38.;
const ROW_INSET_Y: f32 = 2.;
const ROW_INSET_X: f32 = 4.;
const ROW_PADDING_X: f32 = 5.;
const ROW_BORDER: f32 = 1.;
const ROW_SURFACE_HEIGHT: f32 = ROW_PITCH - ROW_INSET_Y * 2.;
pub(super) const ROW_CONTENT_INSET: f32 = ROW_INSET_X + ROW_PADDING_X + ROW_BORDER;

pub(super) fn indexed_row_surface(
    name: impl IntoElement,
    file_type: String,
    kind: String,
    bytes: u64,
    metrics: ColumnMetrics,
    p: Palette,
) -> Div {
    let name_and_type = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .items_center()
        .gap(px(metrics.gap))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .child(name),
        )
        .child(
            div()
                .w(px(metrics.file_type))
                .flex_none()
                .text_size(px(12.))
                .text_color(rgb(p.dim))
                .truncate()
                .child(file_type),
        );
    file_row_with_name_width(
        name_and_type,
        kind,
        bytes,
        (metrics.category, metrics.size, metrics.gap),
        p,
    )
    .h(px(ROW_SURFACE_HEIGHT))
    .px(px(ROW_PADDING_X))
    .rounded(px(7.))
    .border_1()
    .border_color(gpui::transparent_black())
}

pub(super) fn indexed_row_frame(surface: impl IntoElement) -> Div {
    div()
        .w_full()
        .h(px(ROW_PITCH))
        .flex()
        .flex_col()
        .px(px(ROW_INSET_X))
        .py(px(ROW_INSET_Y))
        .child(surface)
}

#[derive(Default)]
pub(crate) struct Selection {
    // Indices are stable within an immutable scan. Invalidate on query/scope
    // changes rather than leaving invisible files in an active selection.
    // In all-mode, items contains only deselected IDs. Select-all is O(1)
    // even for huge indexes; membership belongs to the current visible scope.
    items: BTreeSet<usize>,
    all_count: Option<usize>,
    anchor: Option<usize>,
}

impl Selection {
    fn insert(&mut self, index: usize) {
        self.items.insert(index);
    }

    fn toggle(&mut self, row: usize, id: usize) {
        if !self.items.remove(&id) {
            self.insert(id);
        }
        if self.len() == 0 {
            *self = Self::default();
        } else {
            self.anchor = Some(row);
        }
    }

    #[cfg(test)]
    fn replace(&mut self, row: usize, id: usize) {
        self.all_count = None;
        self.items.clear();
        self.insert(id);
        self.anchor = Some(row);
    }

    fn range(&mut self, row: usize, find: impl Fn(usize) -> Option<usize>) {
        let anchor = self.anchor.unwrap_or(row);
        self.all_count = None;
        self.items.clear();
        let (first, last) = (anchor.min(row), anchor.max(row));
        let first = if row >= anchor {
            first
        } else {
            first.max(last.saturating_sub(SELECTION_LIMIT - 1))
        };
        let last = if row >= anchor {
            last.min(first.saturating_add(SELECTION_LIMIT - 1))
        } else {
            last
        };
        for index in (first..=last).filter_map(find) {
            self.insert(index);
        }
        self.anchor = Some(anchor);
    }

    fn len(&self) -> usize {
        self.all_count.map_or(self.items.len(), |count| {
            count.saturating_sub(self.items.len())
        })
    }

    fn contains(&self, id: usize) -> bool {
        self.items.contains(&id) != self.all_count.is_some()
    }

    fn header_state(&self, total: usize) -> Toggled {
        match self.len() {
            0 => Toggled::False,
            n if n == total => Toggled::True,
            _ => Toggled::Mixed,
        }
    }

    fn toggle_all(&mut self, total: usize) {
        let clear = self.header_state(total) == Toggled::True || total == 0;
        *self = Self::default();
        if !clear {
            self.all_count = Some(total);
        }
    }

    fn single(&self, this: &Workspace) -> Option<usize> {
        if self.len() != 1 {
            return None;
        }
        if let Some(total) = self.all_count {
            (0..total)
                .filter_map(|i| this.visible_file_index(i))
                .find(|&id| self.contains(id))
        } else {
            self.items.first().copied()
        }
    }

    pub(crate) fn multiple(&self) -> bool {
        self.len() > 1
    }

    pub(crate) fn active(&self) -> bool {
        self.len() != 0
    }
}

fn toggle_visible(this: &mut Workspace, cx: &mut Context<Workspace>) {
    if this.filter_pending || this.file_order.pending || this.page != crate::workspace::Page::Files
    {
        return;
    }
    let Some(scan) = this.scan.as_ref() else {
        return;
    };
    let count = this.visible_file_count(scan);
    let was_active = this.file_selection.active();
    this.file_selection.toggle_all(count);
    if !was_active && this.file_selection.active() {
        this.file_selection_epoch = this.file_selection_epoch.wrapping_add(1);
    }
    cx.notify();
}

pub(super) fn select_all(
    this: &Workspace,
    count: usize,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let state = this.file_selection.header_state(count);
    let enabled = count > 0 && !this.filter_pending && !this.file_order.pending;
    let focus = this.file_select_all_focus.clone();
    let click_focus = focus.clone();
    let a11y_focus = focus.clone();
    let entity = cx.weak_entity();
    div()
        .id("indexed-select-all")
        .role(Role::CheckBox)
        .aria_label("Select all files")
        .aria_description("Select all files in the current results, or clear the selection.")
        .aria_toggled(state)
        .track_focus(&focus)
        .key_context("PiraSortHeader")
        .tab_index(0)
        .size(px(26.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(rgb(p.focus)))
        .when(enabled, |s| {
            s.cursor_pointer().hover(move |s| s.bg(rgb(p.active)))
        })
        .when(!enabled, |s| s.opacity(0.4))
        .child(
            div()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(if state == Toggled::False {
                    p.border
                } else {
                    p.focus
                }))
                .when(state != Toggled::False, |mark| {
                    mark.bg(rgb(p.button))
                        .text_color(rgb(p.button_text))
                        .text_size(px(11.))
                        .child(if state == Toggled::True { "✓" } else { "−" })
                }),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            if enabled {
                window.focus(&click_focus, cx);
                toggle_visible(this, cx);
            }
            cx.stop_propagation();
        }))
        .on_action(
            cx.listener(move |this, _: &super::ActivateTableSort, _, cx| {
                toggle_visible(this, cx);
                cx.stop_propagation();
            }),
        )
        .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, app| {
            let _ = entity.update(app, |this, cx| {
                window.focus(&a11y_focus, cx);
                toggle_visible(this, cx);
            });
        })
}

pub(super) fn toolbar(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> impl IntoElement {
    let count = this.file_selection.len();
    let message = format!("{count} selected");
    let mut bar = div().flex().flex_wrap().items_center().gap_1().child(
        label(message.clone(), p.text)
            .id("indexed-file-selection-count")
            .role(Role::Status)
            .aria_label(message),
    );
    // Only expose a single-target command for exactly one still-selected
    // indexed item. Group deletion is deliberately not implied by this strip.
    if count == 1
        && !this.filter_pending
        && !this.file_order.pending
        && let Some(id) = this.file_selection.single(this)
        && let Some(entry) = this.scan.as_ref().and_then(|scan| scan.files.get(id))
    {
        let path = entry.path.clone();
        bar = bar.child(
            super::chart_button(
                "selected-file-properties",
                p,
                move |this, _, window, cx| {
                    if let Some(entry) = selected_entry(this, id) {
                        super::file_properties::open(this, entry, window.focused(cx), window, cx);
                    }
                },
                cx,
            )
            .aria_label("Selected file properties")
            .h(px(30.))
            .hover(move |button| button.bg(rgb(p.active)))
            .child("Properties"),
        );
        if super::file_properties::can_copy(&path) {
            bar = bar.child(
                super::chart_button(
                    "selected-file-copy-path",
                    p,
                    move |this, _, _, cx| {
                        if let Some(entry) = selected_entry(this, id)
                            && super::file_properties::copy_path(&entry.path, cx)
                        {
                            this.message = "File path copied.".into();
                            cx.notify();
                        }
                    },
                    cx,
                )
                .aria_label("Copy selected file path")
                .h(px(30.))
                .hover(move |button| button.bg(rgb(p.active)))
                .child("Copy path"),
            );
        }
    }
    let bar = bar.child(
        super::chart_button(
            "clear-files-selection",
            p,
            |this, _, window, cx| {
                // Context controls disappear immediately on clearing. Land on
                // the stable indexed search field instead of a dead focus node.
                window.focus(&this.file_query.read(cx).focus_handle(cx), cx);
                this.file_selection = Selection::default();
                cx.notify();
            },
            cx,
        )
        .aria_label("Clear selection")
        .h(px(30.))
        .hover(move |button| button.bg(rgb(p.active)))
        .child("Clear selection"),
    );
    super::motion::selection_controls(bar, this, cx)
}

fn selected_entry(this: &Workspace, id: usize) -> Option<Entry> {
    if this.page != crate::workspace::Page::Files
        || this.filter_pending
        || this.file_order.pending
        || this.file_selection.len() != 1
        || !this.file_selection.contains(id)
    {
        return None;
    }
    this.scan.as_ref()?.files.get(id).cloned()
}

pub(super) fn row(
    this: &Workspace,
    id: usize,
    index: usize,
    entry: &Entry,
    metrics: ColumnMetrics,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let relative = this
        .scan
        .as_ref()
        .and_then(|scan| entry.path.strip_prefix(&scan.root).ok())
        .unwrap_or(&entry.path);
    let selected = this.file_selection.contains(id);
    let multi = this.file_selection.active();
    let name = div()
        .id(("indexed-file-selection", id))
        .role(Role::Button)
        .aria_label(format!(
            "Select {}",
            crate::typography::path_label(relative)
        ))
        .aria_toggled(if selected {
            Toggled::True
        } else {
            Toggled::False
        })
        .tab_index(0)
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .rounded(px(5.))
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.bg(rgb(p.border)).border_color(rgb(p.focus)))
        .when(multi, |cell| {
            let mark = div()
                .id(("indexed-file-checkbox", id))
                .role(Role::CheckBox)
                .aria_label(if selected {
                    "Deselect file"
                } else {
                    "Add file to selection"
                })
                .aria_toggled(if selected {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .tab_index(0)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.filter_pending
                        && !this.file_order.pending
                        && this.visible_file_index(index) == Some(id)
                    {
                        this.file_selection.toggle(index, id);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }))
                .focus_visible(move |s| s.border_color(rgb(p.focus)))
                .flex_none()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(if selected { p.focus } else { p.border }))
                .when(selected, |mark| {
                    mark.bg(rgb(p.button))
                        .text_color(rgb(p.button_text))
                        .text_size(px(11.))
                        .child("✓")
                });
            cell.child(mark)
        })
        .child(explorer_name_cell(relative, false, p))
        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
            if this.filter_pending
                || this.file_order.pending
                || this.visible_file_index(index) != Some(id)
            {
                return;
            }
            let was_active = this.file_selection.active();
            let modifiers = event.modifiers();
            if modifiers.shift {
                let mut selection = std::mem::take(&mut this.file_selection);
                selection.range(index, |row| this.visible_file_index(row));
                this.file_selection = selection;
            } else {
                // Plain name clicks have the same behavior as the checkbox;
                // Shift still selects a contiguous range.
                this.file_selection.toggle(index, id);
            }
            if !was_active && this.file_selection.active() {
                this.file_selection_epoch = this.file_selection_epoch.wrapping_add(1);
            }
            cx.notify();
        }));
    let path = entry.path.clone();
    let surface = indexed_row_surface(
        name,
        table_order::extension_label(&entry.path),
        table_order::category_label(entry.category).to_owned(),
        entry.bytes,
        metrics,
        p,
    )
    .id(("indexed-file-row", id))
    .when(selected, |row| {
        row.bg(rgb(p.active)).border_color(rgb(p.focus))
    })
    .hover(move |row| row.bg(rgb(p.active)))
    .on_mouse_down(
        MouseButton::Right,
        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
            if !this.filter_pending
                && !this.file_order.pending
                && this.visible_file_index(index) == Some(id)
            {
                this.largest_file_menu = Some((path.clone(), window.focused(cx)));
                cx.stop_propagation();
                cx.notify();
            }
        }),
    )
    .child(super::indexed_modified_cell(
        ("file-modified", id),
        entry.modified_secs,
        metrics.modified,
        p,
    ))
    .child(
        div()
            .w(px(72.))
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .child(super::file_details_button(
                entry,
                this.file_inspection
                    .as_ref()
                    .is_some_and(|details| details.item.path() == entry.path),
                p,
                cx,
            ))
            .child(overview_files::options(this, id, entry, p, cx)),
    );
    indexed_row_frame(surface)
}

fn scrollbar_geometry(height: Pixels, maximum: Pixels, offset: Pixels) -> Option<(Pixels, Pixels)> {
    if height <= px(0.) || maximum <= px(0.) {
        return None;
    }
    let grip = (height * (height / (height + maximum)))
        .max(px(28.))
        .min(height);
    let progress = ((-offset) / maximum).clamp(0., 1.);
    Some(((height - grip) * progress, grip))
}

fn thumb_grab(y: Pixels, top: Pixels, grip: Pixels) -> (Pixels, bool) {
    let within = (top..top + grip).contains(&y);
    (if within { y - top } else { grip / 2. }, within)
}

fn scroll_offset(height: Pixels, max: Pixels, grip: Pixels, target: Pixels) -> Option<Pixels> {
    let travel = height - grip;
    (travel > px(0.) && max > px(0.)).then(|| -max * (target / travel).clamp(0., 1.))
}

fn seek(
    handle: &ScrollHandle,
    bounds: Bounds<Pixels>,
    y: Pixels,
    grab: Pixels,
    window: &mut gpui::Window,
) {
    let max = handle.max_offset().y;
    let Some((_, grip)) = scrollbar_geometry(bounds.size.height, max, handle.offset().y) else {
        return;
    };
    if let Some(offset) = scroll_offset(bounds.size.height, max, grip, y - bounds.origin.y - grab)
        && offset != handle.offset().y
    {
        handle.set_offset(point(handle.offset().x, offset));
        window.refresh();
    }
}

pub(super) fn scrollbar(handle: ScrollHandle, p: Palette) -> impl IntoElement {
    named_scrollbar("files-scrollbar", handle, p)
}

pub(super) fn named_scrollbar(
    id: &'static str,
    handle: ScrollHandle,
    p: Palette,
) -> impl IntoElement {
    div().id(id).flex_none().w(px(RAIL_WIDTH)).h_full().child(
        canvas(
            |bounds, window, cx| {
                let state = window
                    .use_keyed_state("thumb-grab", cx, |_, _| Rc::new(Cell::new(None::<Pixels>)));
                let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                (state.read(cx).clone(), hitbox)
            },
            move |bounds, (grab, hitbox), window, _| {
                let dragging = grab.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        grab.set(None);
                    }
                });
                let Some((top, grip)) = scrollbar_geometry(
                    bounds.size.height,
                    handle.max_offset().y,
                    handle.offset().y,
                ) else {
                    return;
                };
                let clicking = dragging.clone();
                let scroll = handle.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && hitbox.is_hovered(window)
                    {
                        let (offset, inside) =
                            thumb_grab(event.position.y - bounds.origin.y, top, grip);
                        clicking.set(Some(offset));
                        if !inside {
                            seek(&scroll, bounds, event.position.y, offset, window);
                        }
                        cx.stop_propagation();
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if event.pressed_button != Some(MouseButton::Left) {
                        dragging.set(None);
                    } else if let Some(offset) = dragging.get() {
                        seek(&handle, bounds, event.position.y, offset, window);
                    }
                });
                let x = bounds.origin.x + px(3.);
                window.paint_quad(fill(
                    Bounds::new(point(x, bounds.origin.y), size(px(6.), bounds.size.height)),
                    rgb(p.border),
                ));
                window.paint_quad(fill(
                    Bounds::new(point(x, bounds.origin.y + top), size(px(6.), grip)),
                    rgb(p.muted),
                ));
            },
        )
        .size_full(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_columns_reclaim_name_space_without_hiding_type() {
        let c = ColumnMetrics::for_compact(true);
        let w = ColumnMetrics::for_compact(false);
        let fixed = |m: ColumnMetrics| m.file_type + m.category + m.size + m.modified + 5. * m.gap;
        assert!(fixed(w) - fixed(c) >= 80.);
        assert!(c.file_type >= 56. && c.modified >= 85.);
    }

    #[test]
    fn indexed_row_insets_preserve_the_pitch_and_action_height() {
        assert_eq!(ROW_PITCH, 38.);
        assert_eq!(ROW_SURFACE_HEIGHT, 34.);
        assert_eq!(ROW_CONTENT_INSET, 10.);
        // Stable transparent border and the 30 px action targets both fit.
        assert_eq!(ROW_SURFACE_HEIGHT - 2. * ROW_BORDER, 32.);
        assert_eq!(ROW_SURFACE_HEIGHT + 2. * ROW_INSET_Y, ROW_PITCH);
    }

    #[test]
    fn selection_toggle_and_range_use_stable_ids() {
        let mut s = Selection::default();
        s.replace(2, 24);
        s.range(4, |i| [12, 17, 24, 87, 9].get(i).copied());
        assert_eq!(s.items, [9, 24, 87].into());
        s.toggle(3, 87);
        assert_eq!(s.items, [9, 24].into());
        s.range(1, |i| [12, 17, 24, 87, 9].get(i).copied());
        assert_eq!(s.items, [17, 24, 87].into());
    }

    #[test]
    fn select_all_tracks_partial_manual_and_large_scopes() {
        let mut s = Selection::default();
        assert_eq!(s.header_state(2), Toggled::False);
        s.toggle(0, 10);
        assert_eq!(s.header_state(2), Toggled::Mixed);
        s.toggle(1, 20);
        assert_eq!(s.header_state(2), Toggled::True);
        s.toggle_all(2);
        assert!(!s.active());
        s.toggle(0, 10);
        s.toggle_all(1_000_000);
        assert_eq!(s.len(), 1_000_000);
        assert!(s.items.is_empty());
        s.toggle(0, 10);
        assert!(!s.contains(10));
        assert!(s.contains(20));
        assert_eq!(s.header_state(1_000_000), Toggled::Mixed);
        s.toggle_all(1_000_000);
        assert!(s.contains(10));
        s.toggle_all(1_000_000);
        assert!(!s.active());
    }

    #[test]
    fn grabbing_the_thumb_edge_preserves_the_view_until_dragging() {
        let (height, max, initial) = (px(100.), px(900.), px(-450.));
        let (top, grip) = scrollbar_geometry(height, max, initial).unwrap();
        let pointer = top + px(3.);
        let (grab, inside) = thumb_grab(pointer, top, grip);
        assert!(inside);
        assert_eq!(grab, px(3.));
        assert_eq!(
            scroll_offset(height, max, grip, pointer - grab),
            Some(initial)
        );
        assert!(scroll_offset(height, max, grip, pointer - grab + px(5.)).unwrap() < initial);
        let (grab, inside) = thumb_grab(px(99.), top, grip);
        assert!(!inside);
        assert_eq!(grab, grip / 2.);
        assert_eq!(scroll_offset(height, max, grip, px(99.) - grab), Some(-max));
    }

    #[test]
    fn huge_range_and_scrollbar_geometry_stay_bounded() {
        let mut s = Selection::default();
        s.replace(100000, 100000);
        s.range(0, Some);
        assert_eq!(s.items.len(), SELECTION_LIMIT);
        assert!(s.items.contains(&100000));
        assert_eq!(scrollbar_geometry(px(100.), px(0.), px(0.)), None);
        assert_eq!(
            scrollbar_geometry(px(100.), px(100.), px(-100.)),
            Some((px(50.), px(50.)))
        );
        assert_eq!(
            scrollbar_geometry(px(100.), px(900.), px(-900.)),
            Some((px(72.), px(28.)))
        );
    }
}
