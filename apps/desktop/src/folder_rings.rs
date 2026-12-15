use crate::{
    folders::{Folder, Folders},
    ring_math::{Arc, INNER, ring_at, spans},
    workspace::{Page, Workspace},
};
use gpui::{
    Bounds, ClickEvent, Context, PathBuilder, Pixels, canvas, div, point, prelude::*, px, rgb,
};
use std::{
    cell::Cell,
    f64::consts::TAU,
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Clone)]
struct Segment {
    ring: usize,
    arc: Arc,
    color: u32,
    path: Option<PathBuf>,
}

fn sizes(folder: &Folder) -> Vec<u64> {
    let mut sizes: Vec<_> = folder.largest.iter().map(|(_, size)| size.bytes).collect();
    let listed = sizes
        .iter()
        .fold(folder.direct.bytes, |sum, &size| sum.saturating_add(size));
    sizes.push(folder.direct.bytes);
    sizes.push(folder.total.bytes.saturating_sub(listed));
    sizes
}

fn segments(
    root: &Folder,
    folders: &Folders,
    shades: [u32; 6],
    direct: u32,
    other: u32,
) -> Vec<Segment> {
    let mut result = Vec::new();
    for (index, arc) in spans(&sizes(root), Arc { start: 0., end: 1. })
        .into_iter()
        .enumerate()
        .filter(|(_, arc)| arc.end > arc.start)
    {
        let child = root.largest.get(index);
        let color = if child.is_some() {
            shades[index]
        } else if index == root.largest.len() {
            direct
        } else {
            other
        };
        result.push(Segment {
            ring: 0,
            arc,
            color,
            path: child.map(|(path, _)| path.clone()),
        });
        if let Some(folder) = child.and_then(|(path, _)| folders.get(path)) {
            for (n, child_arc) in spans(&sizes(folder), arc)
                .into_iter()
                .enumerate()
                .filter(|(_, arc)| arc.end > arc.start)
            {
                let child = folder.largest.get(n);
                result.push(Segment {
                    ring: 1,
                    arc: child_arc,
                    color: if child.is_some() {
                        tint(color, if n % 2 == 0 { 0xeeeeee } else { 0x131313 })
                    } else if n == folder.largest.len() {
                        direct
                    } else {
                        other
                    },
                    // Direct bytes occupy the outer ring but do not imply a child folder.
                    path: child.map(|(path, _)| path.clone()),
                });
            }
        }
    }
    result
}

fn tint(a: u32, b: u32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let component = |value: u32| (value >> shift) & 255;
        color | (((3 * component(a) + component(b)) / 4) << shift)
    })
}

pub(crate) fn chart(
    root: &Folder,
    folders: &Folders,
    shades: [u32; 6],
    direct: u32,
    other: u32,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let segments = Rc::new(segments(root, folders, shades, direct, other));
    let for_paint = Rc::clone(&segments);
    let bounds = Rc::new(Cell::<Option<Bounds<Pixels>>>::new(None));
    let for_layout = Rc::clone(&bounds);
    div()
        .id("folder-rings")
        .w_full()
        .h(px(224.))
        .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
            if matches!(click, ClickEvent::Keyboard(_)) {
                return;
            }
            let Some(bounds) = bounds.get() else {
                return;
            };
            let offset = click.position() - bounds.center();
            let radius = radius(bounds);
            if radius <= 0. {
                return;
            }
            let Some((ring, turn)) = ring_at(
                f64::from(f32::from(offset.x)) / radius,
                f64::from(f32::from(offset.y)) / radius,
            ) else {
                return;
            };
            let selected = segments.iter().find_map(|sector| {
                let arc = inset(sector.arc);
                (ring == sector.ring && turn >= arc.start && turn < arc.end)
                    .then_some(sector.path.as_deref())
                    .flatten()
            });
            if let Some(path) = selected {
                open_in_files(this, path, cx);
            }
        }))
        .child(
            canvas(
                move |bounds, _, _| for_layout.set(Some(bounds)),
                move |bounds, (), window, _| {
                    let r = radius(bounds);
                    if r <= 0. {
                        return;
                    }
                    let center = bounds.center();
                    for sector in for_paint.iter() {
                        let arc = inset(sector.arc);
                        let (inner, outer) = INNER[sector.ring];
                        let slices = (((arc.end - arc.start) * 96.).ceil() as usize).max(1);
                        let at = |radius: f64, n: usize| {
                            let turn = arc.start + (arc.end - arc.start) * n as f64 / slices as f64;
                            let angle = (turn - 0.25) * TAU;
                            point(
                                center.x + px((radius * r * angle.cos()) as f32),
                                center.y + px((radius * r * angle.sin()) as f32),
                            )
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
                            window.paint_path(path, rgb(sector.color));
                        }
                    }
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

pub(crate) fn open_in_files(this: &mut Workspace, path: &Path, cx: &mut Context<Workspace>) {
    this.page = Page::Files;
    this.set_files_folder(Some(path.to_owned()), cx);
    cx.notify();
}
