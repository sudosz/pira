//! Bounded folder-level layout over the same read-only index as Rings.
use crate::folders::Folder;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug)]
pub(crate) enum Kind {
    Folder(PathBuf, usize),
    Direct,
    Other,
}

#[derive(Clone, Debug)]
pub(crate) struct Tile {
    pub kind: Kind,
    pub bytes: u64,
    pub rect: Rect,
}

pub(crate) fn tiles(folder: &Folder) -> Vec<Tile> {
    let mut result: Vec<_> = folder
        .largest
        .iter()
        .enumerate()
        .map(|(i, (path, summary))| (Kind::Folder(path.clone(), i), summary.bytes))
        .collect();
    let listed = result.iter().fold(folder.direct.bytes, |n, (_, weight)| {
        n.saturating_add(*weight)
    });
    result.push((Kind::Direct, folder.direct.bytes));
    result.push((Kind::Other, folder.total.bytes.saturating_sub(listed)));
    let mut result: Vec<_> = result
        .into_iter()
        .filter(|(_, bytes)| *bytes > 0)
        .map(|(kind, bytes)| Tile {
            kind,
            bytes,
            rect: Rect::default(),
        })
        .collect();
    partition(
        &mut result,
        Rect {
            x: 0.,
            y: 0.,
            w: 1.,
            h: 1.,
        },
    );
    result
}

fn partition(parts: &mut [Tile], rect: Rect) {
    match parts {
        [] => return,
        [tile] => {
            tile.rect = rect;
            return;
        }
        _ => {}
    }
    let total: u128 = parts.iter().map(|p| u128::from(p.bytes)).sum();
    let half = total / 2;
    let mut weight = u128::from(parts[0].bytes);
    let mut pivot = 1;
    while pivot < parts.len() - 1 {
        let next = weight + u128::from(parts[pivot].bytes);
        if next.abs_diff(half) > weight.abs_diff(half) {
            break;
        }
        weight = next;
        pivot += 1;
    }
    let share = (weight as f64 / total as f64) as f32;
    let (a, b) = if rect.w >= rect.h {
        let w = rect.w * share;
        (
            Rect { w, ..rect },
            Rect {
                x: rect.x + w,
                w: rect.w - w,
                ..rect
            },
        )
    } else {
        let h = rect.h * share;
        (
            Rect { h, ..rect },
            Rect {
                y: rect.y + h,
                h: rect.h - h,
                ..rect
            },
        )
    };
    let (first, rest) = parts.split_at_mut(pivot);
    partition(first, a);
    partition(rest, b);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folders::SizeSummary;

    #[test]
    fn tile_areas_reconcile_indexed_folders_direct_and_other() {
        let unit = |bytes| SizeSummary { bytes, files: 1 };
        let folder = Folder {
            largest: vec![
                ("نمونه".into(), unit(50)),
                ("video".into(), unit(30)),
                ("empty".into(), unit(0)),
            ],
            direct: unit(10),
            total: unit(100),
            ..Folder::default()
        };
        let marks = tiles(&folder);
        assert!(matches!(marks[0].kind, Kind::Folder(_, 0)));
        assert!(matches!(marks[2].kind, Kind::Direct));
        assert!(matches!(marks[3].kind, Kind::Other));
        assert_eq!(
            marks.iter().map(|tile| tile.bytes).collect::<Vec<_>>(),
            [50, 30, 10, 10]
        );
        for (i, tile) in marks.iter().enumerate() {
            let r = tile.rect;
            assert!((r.w * r.h - tile.bytes as f32 / 100.).abs() < 0.00001);
            assert!(r.x >= 0. && r.y >= 0. && r.x + r.w <= 1.00001 && r.y + r.h <= 1.00001);
            for peer in marks.iter().skip(i + 1) {
                let p = peer.rect;
                assert!(
                    (r.x + r.w).min(p.x + p.w) - r.x.max(p.x) < 0.00001
                        || (r.y + r.h).min(p.y + p.h) - r.y.max(p.y) < 0.00001
                );
            }
        }
        assert!(tiles(&Folder::default()).is_empty());
    }
}
