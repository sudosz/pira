use crate::{
    folders::{Folder, Folders},
    ring_math::{Arc, ring_at, ring_bands, spans},
    typography,
    workspace::{Page, Workspace},
};
use gpui::{
    Anchor, Bounds, ClickEvent, ClipboardItem, Context, DispatchPhase, Edges, FocusHandle,
    FontWeight, KeyDownEvent, MouseExitEvent, MouseMoveEvent, PathBuilder, Pixels, Point, Window,
    anchored, canvas, div, point, prelude::*, px, rgb, size, transparent_black,
};
use pira_core::human_bytes;
use std::{
    cell::Cell,
    f64::consts::TAU,
    path::{Path, PathBuf},
    rc::Rc,
};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy)]
enum Kind {
    Folder,
    Direct,
    Other,
}

#[derive(Clone)]
struct Segment {
    ring: usize,
    arc: Arc,
    color: u32,
    kind: Kind,
    scope: PathBuf,
    path: Option<PathBuf>,
    bytes: u64,
    scope_bytes: u64,
}

impl Segment {
    fn denominator(&self) -> &'static str {
        if self.ring != 0 {
            "parent folder"
        } else if self.scope.as_os_str().is_empty() {
            "scanned folder"
        } else {
            "current folder"
        }
    }

    fn full_path(&self, root: &Path) -> PathBuf {
        let relative = self.path.as_deref().unwrap_or(&self.scope);
        if relative.as_os_str().is_empty() {
            root.to_owned()
        } else {
            root.join(relative)
        }
    }

    fn accessible_name(&self, root: &Path) -> String {
        let path = self.full_path(root);
        let prefix = match self.kind {
            Kind::Folder => "",
            Kind::Direct => "Files directly in ",
            Kind::Other => "Other folders in ",
        };
        format!("{prefix}{}", typography::path_label(&path))
    }

    fn share(&self) -> String {
        let percent = 100. * self.bytes as f64 / self.scope_bytes.max(1) as f64;
        if percent < 0.1 {
            "<0.1%".into()
        } else {
            format!("{percent:.1}%")
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum TipTarget {
    Pointer(usize),
    Keyboard(usize),
}

#[derive(Clone, Copy, Default)]
struct Tips {
    visible: Option<TipTarget>,
    dismissed: Option<TipTarget>,
    pointer_candidate: Option<usize>,
}

impl Tips {
    fn dismiss(&mut self) -> bool {
        // Switching from mouse to keyboard can trigger a prepaint before
        // Escape bubbles to Overview. Retain the previously shown pointer
        // tip while the pointer is still on that same segment.
        if let Some(tip) = self
            .visible
            .take()
            .or(self.pointer_candidate.map(TipTarget::Pointer))
            .filter(|tip| Some(*tip) != self.dismissed)
        {
            self.dismissed = Some(tip);
            true
        } else {
            false
        }
    }

    fn move_pointer(&mut self, next: Option<usize>) {
        if self.pointer_candidate != next {
            self.pointer_candidate = None;
        }
        if let Some(TipTarget::Pointer(index)) = self.dismissed
            && next != Some(index)
        {
            self.dismissed = None;
        }
    }

    fn reset_keyboard(&mut self) {
        if matches!(self.dismissed, Some(TipTarget::Keyboard(_))) {
            self.dismissed = None;
        }
    }
}

pub(crate) struct Navigation {
    pub(crate) focus: FocusHandle,
    pub(crate) treemap: bool,
    scope: PathBuf,
    epoch: u64,
    choice: usize,
    pub(crate) folder_list_open: bool,
    pub(crate) folder_list_page: usize,
    pub(crate) folder_list_first: FocusHandle,
    active_pointer: Rc<Cell<bool>>,
    tips: Rc<Cell<Tips>>,
}

impl Navigation {
    pub(crate) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            treemap: false,
            scope: PathBuf::new(),
            epoch: 0,
            choice: 0,
            folder_list_open: false,
            folder_list_page: 0,
            folder_list_first: cx.focus_handle().tab_stop(true),
            active_pointer: Rc::new(Cell::new(false)),
            tips: Rc::default(),
        }
    }
    pub(crate) fn scope(&self) -> &Path {
        &self.scope
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    pub(crate) fn reset(&mut self) {
        self.folder_list_open = false;
        self.load_scope(PathBuf::new(), 0);
    }

    fn load_scope(&mut self, scope: PathBuf, epoch: u64) {
        self.scope = scope;
        self.epoch = epoch;
        self.choice = 0;
        self.folder_list_page = 0;
        self.active_pointer.set(false);
        self.tips.set(Tips::default());
    }

    pub(crate) fn clear_tips(&self) {
        self.active_pointer.set(false);
        self.tips.set(Tips::default());
    }

    pub(crate) fn dismiss_tip(&self) -> bool {
        let mut tips = self.tips.get();
        let changed = tips.dismiss();
        self.tips.set(tips);
        changed
    }
}

fn ring_segments(
    folder: &Folder,
    scope: &Path,
    ring: usize,
    extent: Arc,
    folder_color: impl Fn(usize) -> u32,
    direct: u32,
    other: u32,
) -> Vec<Segment> {
    let mut weights: Vec<_> = folder.largest.iter().map(|(_, size)| size.bytes).collect();
    let listed = weights
        .iter()
        .copied()
        .fold(folder.direct.bytes, u64::saturating_add);
    weights.push(folder.direct.bytes);
    weights.push(folder.total.bytes.saturating_sub(listed));
    spans(&weights, extent)
        .into_iter()
        .zip(weights)
        .enumerate()
        .filter(|(_, (arc, _))| arc.end > arc.start)
        .map(|(index, (arc, bytes))| {
            let (kind, color, path) = if let Some((path, _)) = folder.largest.get(index) {
                (Kind::Folder, folder_color(index), Some(path.clone()))
            } else if index == folder.largest.len() {
                (Kind::Direct, direct, None)
            } else {
                (Kind::Other, other, None)
            };
            Segment {
                ring,
                arc,
                color,
                kind,
                scope: scope.to_owned(),
                path,
                bytes,
                scope_bytes: folder.total.bytes,
            }
        })
        .collect()
}

fn segments(
    root: &Folder,
    scope: &Path,
    folders: &Folders,
    shades: [u32; 6],
    direct: u32,
    other: u32,
) -> Vec<Segment> {
    let mut result = ring_segments(
        root,
        scope,
        0,
        Arc { start: 0., end: 1. },
        |n| shades[n],
        direct,
        other,
    );
    let next_level = |parents: &[Segment], ring| {
        parents
            .iter()
            .filter_map(|parent| {
                let path = parent.path.as_deref()?;
                let folder = folders.get(path)?;
                if ring == 2
                    && (parent.arc.end - parent.arc.start < MIN_GRANDCHILD_BRANCH
                        || !folder.largest.iter().any(|(_, size)| size.bytes > 0))
                {
                    return None;
                }
                Some(ring_segments(
                    folder,
                    path,
                    ring,
                    parent.arc,
                    |n| tint(parent.color, if n % 2 == 0 { 0xeeeeee } else { 0x131313 }),
                    direct,
                    other,
                ))
            })
            .flatten()
            .collect::<Vec<_>>()
    };
    let outer = next_level(&result, 1);
    let deepest = next_level(&outer, 2);
    result.extend(outer);
    result.extend(deepest);
    result
}

// Don't add a third row of almost invisible wedges to very small branches.
// Narrow paths remain reachable by drilling into their parent.
const MIN_GRANDCHILD_BRANCH: f64 = 0.02;

fn bands(sectors: &[Segment]) -> &'static [(f64, f64)] {
    ring_bands(sectors.last().is_some_and(|sector| sector.ring == 2))
}

fn tint(a: u32, b: u32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let component = |value: u32| (value >> shift) & 255;
        color | (((3 * component(a) + component(b)) / 4) << shift)
    })
}

fn hit(sectors: &[Segment], bounds: Bounds<Pixels>, mouse: Point<Pixels>) -> Option<usize> {
    let r = radius(bounds);
    if r <= 0.0 {
        return None;
    }
    let offset = mouse - bounds.center();
    let (ring, turn) = ring_at(
        bands(sectors),
        f64::from(f32::from(offset.x)) / r,
        f64::from(f32::from(offset.y)) / r,
    )?;
    sectors.iter().position(|sector| {
        let arc = inset(sector.arc);
        ring == sector.ring && turn >= arc.start && turn < arc.end
    })
}

fn spot(center: Point<Pixels>, r: f64, turn: f64) -> Point<Pixels> {
    let angle = (turn - 0.25) * TAU;
    point(
        center.x + px((r * angle.cos()) as f32),
        center.y + px((r * angle.sin()) as f32),
    )
}

// Wrap long labels at user-perceived character boundaries, preserving the leaf
// end when abridged. The tooltip remains a bounded, passive overlay.
fn wrap_path(path: &Path, columns: usize, lines: usize) -> String {
    let lossy = path.to_string_lossy();
    let escaped = lossy
        .replace('\u{2028}', "<U+2028>")
        .replace('\u{2029}', "<U+2029>");
    let chars: Vec<_> = escaped.graphemes(true).collect();
    let max = columns * lines;
    let parts: Vec<_> = if chars.len() > max {
        chars[..columns - 1]
            .iter()
            .copied()
            .chain(["…"])
            .chain(chars[chars.len() - (max - columns)..].iter().copied())
            .collect()
    } else {
        chars
    };
    parts
        .chunks(columns)
        .map(|line| typography::path_label(Path::new(&line.concat())))
        .collect::<Vec<_>>()
        .join("\n")
}

struct TipStyle {
    dark: bool,
    keyboard: bool,
    partial: bool,
}

fn tooltip(segment: &Segment, root: &Path, style: TipStyle) -> impl IntoElement {
    let path = segment.full_path(root);
    let title = match segment.kind {
        Kind::Folder => wrap_path(
            Path::new(path.file_name().unwrap_or(path.as_os_str())),
            23,
            2,
        ),
        Kind::Direct => "Files directly here".into(),
        Kind::Other => "Other folders".into(),
    };
    let denominator = segment.denominator();
    let dark = style.dark;
    div()
        .w(px(302.))
        .p_3()
        .flex()
        .flex_col()
        .gap_1()
        .border_1()
        .border_color(rgb(if dark { 0x51545a } else { 0xbabcc1 }))
        .bg(rgb(if dark { 0x222327 } else { 0xffffff }))
        .text_color(rgb(if dark { 0xf4f4f5 } else { 0x232429 }))
        .rounded(px(9.))
        .shadow_md()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .size(px(9.))
                        .flex_none()
                        .rounded(px(2.))
                        .bg(rgb(segment.color)),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                ),
        )
        .child(div().text_size(px(12.)).child(wrap_path(&path, 25, 3)))
        .child(
            div()
                .mt_1()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!(
                    "{}  •  {} of {denominator}",
                    human_bytes(segment.bytes),
                    segment.share()
                )),
        )
        .when(style.partial, |tip| {
            tip.child(
                div()
                    .text_size(px(11.))
                    .child("Partial scan · unindexed sizes unknown"),
            )
        })
        .when(style.keyboard, |tip| {
            tip.child(
                div()
                    .text_size(px(11.))
                    .child(if cfg!(target_os = "macos") {
                        "⌘C copies full path"
                    } else {
                        "Ctrl+C copies full path"
                    }),
            )
        })
}

pub(crate) struct ChartColors {
    pub shades: [u32; 6],
    pub direct: u32,
    pub other: u32,
    pub dark: bool,
}

pub(crate) fn chart(
    root_path: &Path,
    root: &Folder,
    folders: &Folders,
    colors: ChartColors,
    workspace: &Workspace,
    partial: bool,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let ChartColors {
        shades,
        direct,
        other,
        dark,
    } = colors;
    let nav = &workspace.ring_navigation;
    let modal_open = workspace.modal_open();
    let sectors = Rc::new(segments(root, nav.scope(), folders, shades, direct, other));
    let count = sectors.len();
    let ring_bands = bands(&sectors);
    let focus = nav.focus.clone();
    let keyboard_choice = nav.choice.min(count.saturating_sub(1));
    let pointer = nav.active_pointer.clone();
    let tips = nav.tips.clone();
    let bounds = Rc::new(Cell::<Option<Bounds<Pixels>>>::new(None));
    let for_layout = bounds.clone();
    let for_paint = sectors.clone();
    let for_tip = sectors.clone();
    let for_keys = sectors.clone();
    let path = root_path.to_owned();
    let for_keys_root = path.clone();
    let accessible_status = sectors.get(keyboard_choice).map_or_else(
        || "No folder data".to_owned(),
        |sector| {
            let scope = sector.denominator();
            format!(
                "{}; {}; {} of {scope}",
                sector.accessible_name(root_path),
                human_bytes(sector.bytes),
                sector.share()
            )
        },
    );
    div()
        .id("folder-rings")
        .role(gpui::Role::Group)
        .aria_label("Folder usage chart")
        .aria_description(format!(
            "{accessible_status}. {}Use arrows to inspect, Enter to drill into a folder, Escape to dismiss details.",
            if partial { "Partial scan. Unindexed sizes unknown. " } else { "" }
        ))
        .w_full()
        .h(px(224.))
        .border_1()
        .border_color(transparent_black())
        .rounded(px(7.))
        .focus_visible(move |s| s.border_color(rgb(if dark { 0xa8a8a0 } else { 0x575754 })))
        .track_focus(&focus)
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            if count == 0 || this.modal_open() {
                return;
            }
            match event.keystroke.key.as_str() {
                "left" | "up" | "right" | "down"
                    if event.keystroke.modifiers.number_of_modifiers() == 0 =>
                {
                    let reverse = matches!(event.keystroke.key.as_str(), "left" | "up");
                    this.ring_navigation.choice =
                        (keyboard_choice + if reverse { count - 1 } else { 1 }) % count;
                    let mut tips = this.ring_navigation.tips.get();
                    tips.reset_keyboard();
                    this.ring_navigation.tips.set(tips);
                }
                "enter" | "space" => {
                    if let Some(path) = for_keys[keyboard_choice].path.as_deref() {
                        drill_into(this, path, window, cx);
                    }
                }
                "c" if event.keystroke.modifiers.control || event.keystroke.modifiers.platform => {
                    let sector = &for_keys[keyboard_choice];
                    let full = sector.full_path(&for_keys_root);
                    if let Some(text) = full.to_str() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
        }))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            if this.modal_open() || matches!(event, ClickEvent::Keyboard(_)) {
                return;
            }
            if let Some(index) = bounds
                .get()
                .and_then(|b| hit(&sectors, b, event.position()))
                && let Some(path) = sectors[index].path.as_deref()
            {
                drill_into(this, path, window, cx);
            }
        }))
        .child(
            canvas(
                move |bounds, window, cx| {
                    for_layout.set(Some(bounds));
                    let clip = window.content_mask().bounds;
                    let mouse = window.mouse_position();
                    let focused = focus.is_focused(window);
                    let keyboard = !modal_open && focused && window.last_input_was_keyboard();
                    let mut tip_state = tips.get();
                    tip_state.visible = None;
                    if !focused {
                        tip_state.reset_keyboard();
                    }
                    let pointer_at = (!modal_open
                        && window.is_window_active()
                        && pointer.get()
                        && !window.last_input_was_touch()
                        && clip.contains(&mouse))
                    .then(|| hit(&for_tip, bounds, mouse))
                    .flatten();
                    if tip_state.pointer_candidate != pointer_at {
                        tip_state.pointer_candidate = None;
                    }
                    let hover = if window.last_input_was_keyboard() {
                        None
                    } else {
                        pointer_at
                    };
                    let selected = if keyboard && keyboard_choice < for_tip.len() {
                        Some(keyboard_choice)
                    } else {
                        hover
                    };
                    if let Some(index) = selected {
                        let segment = &for_tip[index];
                        let anchor = if keyboard {
                            let (inner, outer) = ring_bands[segment.ring];
                            spot(
                                bounds.center(),
                                radius(bounds) * (inner + outer) / 2.,
                                (segment.arc.start + segment.arc.end) / 2.,
                            )
                        } else {
                            mouse
                        };
                        let target = if keyboard {
                            TipTarget::Keyboard(index)
                        } else {
                            TipTarget::Pointer(index)
                        };
                        if clip.contains(&anchor) && tip_state.dismissed != Some(target) {
                            tip_state.visible = Some(target);
                            if let TipTarget::Pointer(index) = target {
                                tip_state.pointer_candidate = Some(index);
                            }
                            let margin = Edges::all(px(10.));
                            let mut overlay = anchored()
                                .attach(
                                    Bounds::new(anchor, size(px(1.), px(1.))),
                                    Anchor::BottomRight,
                                )
                                .offset(point(px(13.), px(13.)))
                                .snap_to_window_with_margin(margin)
                                .child(tooltip(segment, &path, TipStyle { dark, keyboard, partial }))
                                .into_any_element();
                            overlay.layout_as_root(gpui::AvailableSpace::min_size(), window, cx);
                            window.defer_draw(overlay, Point::default(), 1, None);
                        }
                    }
                    tips.set(tip_state);
                    (clip, hover, selected, pointer.clone(), tips.clone())
                },
                move |bounds, (clip, hover, selected, pointer, tips), window, _| {
                    let r = radius(bounds);
                    if r <= 0. {
                        return;
                    }
                    for (index, sector) in for_paint.iter().enumerate() {
                        let arc = inset(sector.arc);
                        let (inner, outer) = ring_bands[sector.ring];
                        let slices = (((arc.end - arc.start) * 96.).ceil() as usize).max(1);
                        let at = |radius: f64, n: usize| {
                            let turn = arc.start + (arc.end - arc.start) * n as f64 / slices as f64;
                            spot(bounds.center(), radius * r, turn)
                        };
                        let mut path = PathBuilder::fill();
                        path.move_to(at(outer, 0));
                        for n in 1..=slices {
                            path.line_to(at(outer, n));
                        }
                        for n in (0..=slices).rev() {
                            path.line_to(at(inner, n));
                        }
                        path.close();
                        if let Ok(path) = path.build() {
                            let color = if selected == Some(index) {
                                tint(sector.color, if dark { 0xffffff } else { 0x000000 })
                            } else {
                                sector.color
                            };
                            window.paint_path(path, rgb(color));
                        }
                    }
                    // Do not register global pointer capture while a modal is
                    // blocking this chart. Prepaint also disables tooltip
                    // deferred draws, even when the pointer is geometrically
                    // within a covered sector.
                    if modal_open {
                        return;
                    }
                    let move_pointer = pointer.clone();
                    let move_tips = tips.clone();
                    let for_hit = for_paint.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                        if phase == DispatchPhase::Capture {
                            move_pointer.set(true);
                            let next = clip
                                .contains(&event.position)
                                .then(|| hit(&for_hit, bounds, event.position))
                                .flatten();
                            let mut state = move_tips.get();
                            state.move_pointer(next);
                            move_tips.set(state);
                            if next != hover {
                                window.refresh();
                            }
                        }
                    });
                    window.on_mouse_event(move |_: &MouseExitEvent, phase, window, _| {
                        if phase == DispatchPhase::Capture {
                            pointer.set(false);
                            let mut state = tips.get();
                            state.move_pointer(None);
                            tips.set(state);
                            if hover.is_some() {
                                window.refresh();
                            }
                        }
                    });
                },
            )
            .size_full(),
        )
}

fn radius(bounds: Bounds<Pixels>) -> f64 {
    (f64::from(f32::from(bounds.size.width).min(f32::from(bounds.size.height))) / 2. - 4.).max(0.)
}

fn inset(arc: Arc) -> Arc {
    let gap = ((arc.end - arc.start) / 8.).min(0.002);
    Arc {
        start: arc.start + gap,
        end: arc.end - gap,
    }
}

/// Keep breadcrumbs bounded at any depth; Up can visit every omitted ancestor.
pub(crate) fn chart_ancestors(scope: &Path) -> (Vec<PathBuf>, bool) {
    let mut near: Vec<_> = scope
        .ancestors()
        .skip(1)
        .take(3)
        .map(Path::to_owned)
        .collect();
    let omitted = near.last().is_some_and(|path| !path.as_os_str().is_empty());
    if omitted {
        near.pop();
        near.push(PathBuf::new());
    }
    near.reverse();
    (near, omitted)
}

pub(crate) fn drill_into(
    this: &mut Workspace,
    path: &Path,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if this.page != Page::Overview || this.ring_navigation.scope() == path {
        return;
    }
    let Some(folder) = this.folders.as_ref().and_then(|folders| folders.get(path)) else {
        return;
    };
    // Stay in the in-memory index. Don't focus a chart that isn't rendered
    // (a folder containing only zero-length files has no non-zero sectors).
    let focus = if folder.total.bytes > 0 {
        &this.ring_navigation.focus
    } else {
        &this.focus
    };
    window.focus(focus, cx);
    let epoch = this.ring_navigation.epoch().wrapping_add(1);
    this.ring_navigation.load_scope(path.to_owned(), epoch);
    cx.notify();
}

pub(crate) fn drill_up(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if let Some(parent) = this.ring_navigation.scope().parent().map(Path::to_owned) {
        drill_into(this, &parent, window, cx);
    }
}

pub(crate) fn open_in_files(
    this: &mut Workspace,
    path: &Path,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    window.focus(&this.focus, cx);
    this.page = Page::Files;
    this.set_files_folder(Some(path.to_owned()), cx);
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::*;
    use pira_core::scan::{ScanOptions, scan};
    use std::{fs, sync::atomic::AtomicBool};

    #[test]
    fn chart_breadcrumbs_keep_root_and_nearest_ancestors_without_blowing_up_layout() {
        assert_eq!(chart_ancestors(Path::new("")), (vec![], false));
        let root = PathBuf::new();
        let a = PathBuf::from("Alpha");
        let b = a.join("گزارش‌های 2026");
        let c = b.join("Charlie");
        assert_eq!(
            chart_ancestors(&c),
            (vec![root.clone(), a, b.clone()], false)
        );
        assert_eq!(chart_ancestors(&c.join("Delta")), (vec![root, b, c], true));
    }

    #[test]
    fn escape_suppresses_current_pointer_sector_until_reentry_and_preserves_keyboard_selection() {
        let mut tips = Tips {
            visible: Some(TipTarget::Pointer(2)),
            dismissed: None,
            pointer_candidate: Some(2),
        };
        tips.visible = None; // prepaint already switched to keyboard modality
        assert!(tips.dismiss());
        assert!(!tips.dismiss());
        tips.move_pointer(Some(2));
        assert!(matches!(tips.dismissed, Some(TipTarget::Pointer(2))));
        tips.move_pointer(None);
        assert!(tips.dismissed.is_none());

        tips.visible = Some(TipTarget::Keyboard(3));
        assert!(tips.dismiss());
        tips.move_pointer(None);
        assert!(matches!(tips.dismissed, Some(TipTarget::Keyboard(3))));
        tips.reset_keyboard();
        assert!(tips.dismissed.is_none());
    }

    #[test]
    fn tooltip_shares_use_each_ring_scope_and_hits_ignore_gaps() {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("Alpha/Inner/a", 6),
            ("Alpha/direct", 2),
            ("Beta/z", 1),
            ("root", 1),
        ] {
            let file = dir.path().join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, vec![b'x'; bytes]).unwrap();
        }
        let scan = scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let folders = Folders::from_scan(&scan);
        let root = folders.get(Path::new("")).unwrap();
        let rows = segments(root, Path::new(""), &folders, [0; 6], 0, 0);
        let bounds = Bounds::new(Point::default(), size(px(300.), px(220.)));
        let at = |part, turn| spot(bounds.center(), radius(bounds) * part, turn);
        let scope = Path::new("Alpha");
        let zoomed = segments(folders.get(scope).unwrap(), scope, &folders, [0; 6], 0, 0);
        let child = &zoomed[0];
        assert_eq!(child.scope, scope);
        assert_eq!(child.share(), "75.0%");
        assert_eq!(child.denominator(), "current folder");
        assert_eq!(
            child.full_path(&scan.root),
            scan.root.join("Alpha").join("Inner")
        );
        let direct = zoomed
            .iter()
            .find(|sector| sector.ring == 0 && matches!(sector.kind, Kind::Direct))
            .unwrap();
        assert_eq!(direct.full_path(&scan.root), scan.root.join(scope));
        let alpha = &rows[hit(&rows, bounds, at(0.5, 0.25)).unwrap()];
        assert_eq!(alpha.path.as_deref(), Some(Path::new("Alpha")));
        assert_eq!(alpha.share(), "80.0%");
        let inner = &rows[hit(&rows, bounds, at(0.82, 0.25)).unwrap()];
        assert_eq!(
            inner.path.as_deref(),
            Some(Path::new("Alpha").join("Inner").as_path())
        );
        assert_eq!(inner.scope, Path::new("Alpha"));
        assert_eq!(inner.bytes, 6);
        assert_eq!(inner.share(), "75.0%");
        let direct = &rows[hit(&rows, bounds, at(0.82, 0.7)).unwrap()];
        assert!(matches!(direct.kind, Kind::Direct));
        assert_eq!(direct.share(), "25.0%");
        for (part, turn) in [
            (0.0, 0.0),
            (0.65, 0.25),
            (0.5, 0.0),
            (0.82, 0.6),
            (0.82, 0.95),
            (1.01, 0.1),
        ] {
            assert_eq!(hit(&rows, bounds, at(part, turn)), None, "{part}, {turn}");
        }
    }

    #[test]
    fn third_ring_preserves_branch_extent_and_local_shares() {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("Alpha/Inner/Deep/z", 30),
            ("Alpha/Inner/local", 30),
            ("Alpha/direct", 20),
            ("Tiny/Inner/Deep/z", 1),
            ("root", 19),
        ] {
            let file = dir.path().join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, vec![b'x'; bytes]).unwrap();
        }
        let scan = scan(dir.path(), &ScanOptions::default(), &AtomicBool::new(false)).unwrap();
        let folders = Folders::from_scan(&scan);
        let root = folders.get(Path::new("")).unwrap();
        let rows = segments(root, Path::new(""), &folders, [0; 6], 0, 0);
        assert_eq!(bands(&rows).len(), 3);
        let bounds = Bounds::new(Point::default(), size(px(300.), px(220.)));
        let at = |part, turn| spot(bounds.center(), radius(bounds) * part, turn);
        let third = &rows[hit(&rows, bounds, at(0.88, 0.15)).unwrap()];
        assert_eq!(third.ring, 2);
        assert_eq!(third.scope, Path::new("Alpha").join("Inner"));
        assert_eq!(third.path, Some(third.scope.join("Deep")));
        assert_eq!(third.denominator(), "parent folder");
        assert_eq!(third.share(), "50.0%");
        assert_eq!(
            third.arc,
            Arc {
                start: 0.,
                end: 0.3
            }
        );
        assert_eq!(hit(&rows, bounds, at(0.76, 0.15)), None);
        assert_eq!(hit(&rows, bounds, at(0.88, 0.805)), None);
        assert_eq!(hit(&rows, bounds, at(0.88, 0.95)), None);
    }

    #[test]
    fn wrapped_paths_keep_the_recognizable_suffix_and_escape_controls() {
        let path = wrap_path(Path::new("/somedir/test\u{202e}/یک‌نام.txt"), 10, 2);
        assert_eq!(path.lines().count(), 2);
        assert!(path.contains('…'));
        assert!(path.contains(".txt"));
        assert!(!path.contains('\u{202e}'));
        assert!(wrap_path(Path::new("x\u{2028}y"), 60, 2).contains("<U+2028>"));
    }
}
