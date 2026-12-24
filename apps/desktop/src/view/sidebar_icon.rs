//! Decorative 16 px navigation glyphs. The parent row owns focus and its label.
use super::Page;
use gpui::{
    LineCap, LineJoin, PathBuilder, PathStyle, StrokeOptions, canvas, point, prelude::*, px, rgb,
};

pub(super) fn icon(page: Page, color: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let at = |x, y| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            let mut ink =
                PathBuilder::stroke(px(1.25)).with_style(PathStyle::Stroke(StrokeOptions {
                    line_width: 1.25,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Default::default()
                }));
            let line = |pen: &mut PathBuilder, points: &[(f32, f32)]| {
                let (&(x, y), rest) = points.split_first().unwrap();
                pen.move_to(at(x, y));
                for &(x, y) in rest {
                    pen.line_to(at(x, y));
                }
            };
            let rect = |pen: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32| {
                pen.move_to(at(x + 1., y));
                pen.line_to(at(x + w - 1., y));
                pen.curve_to(at(x + w, y + 1.), at(x + w, y));
                pen.line_to(at(x + w, y + h - 1.));
                pen.curve_to(at(x + w - 1., y + h), at(x + w, y + h));
                pen.line_to(at(x + 1., y + h));
                pen.curve_to(at(x, y + h - 1.), at(x, y + h));
                pen.line_to(at(x, y + 1.));
                pen.curve_to(at(x + 1., y), at(x, y));
                pen.close();
            };
            let arc = |pen: &mut PathBuilder, r: f32, x: f32, y: f32| {
                pen.arc_to(point(px(r), px(r)), px(0.), true, true, at(x, y))
            };
            match page {
                Page::Overview => {
                    ink.move_to(at(6.5, 2.));
                    ink.arc_to(point(px(6.), px(6.)), px(0.), true, false, at(14., 9.5));
                    ink.line_to(at(6.5, 9.5));
                    ink.close();
                    ink.move_to(at(9., 1.5));
                    ink.curve_to(at(14.5, 7.), at(14., 2.));
                    ink.line_to(at(9., 7.));
                    ink.close();
                }
                Page::Files => {
                    line(&mut ink, &[(1.5, 6.), (1.5, 3.75)]);
                    ink.curve_to(at(2.75, 2.5), at(1.5, 2.5));
                    ink.line_to(at(6., 2.5));
                    ink.line_to(at(7.75, 4.25));
                    ink.line_to(at(13.25, 4.25));
                    ink.curve_to(at(14.5, 5.5), at(14.5, 4.25));
                    ink.line_to(at(14.5, 12.));
                    ink.curve_to(at(13., 13.5), at(14.5, 13.5));
                    ink.line_to(at(3., 13.5));
                    ink.curve_to(at(1.5, 12.), at(1.5, 13.5));
                    ink.close();
                    line(&mut ink, &[(1.5, 6.75), (14.5, 6.75)]);
                }
                Page::Cleanup => {
                    ink.move_to(at(6.5, 3.));
                    for (x, y) in [(12., 8.5), (6.5, 14.), (1., 8.5), (6.5, 3.)] {
                        ink.curve_to(at(x, y), at(6.5, 8.5));
                    }
                    ink.close();
                    line(&mut ink, &[(12.5, 1.5), (12.5, 5.5)]);
                    line(&mut ink, &[(10.5, 3.5), (14.5, 3.5)]);
                }
                Page::Duplicates => {
                    rect(&mut ink, 5.5, 5.5, 8.5, 9.);
                    line(
                        &mut ink,
                        &[(3., 10.5), (2., 10.5), (2., 1.5), (10.5, 1.5), (10.5, 3.)],
                    );
                }
                Page::Compare => {
                    line(&mut ink, &[(2., 5.), (14., 5.), (11., 2.)]);
                    line(&mut ink, &[(14., 11.), (2., 11.), (5., 14.)]);
                }
                Page::Tools => {
                    line(&mut ink, &[(14., 4.5), (11., 7.5), (8.5, 5.), (11.5, 2.)]);
                    ink.arc_to(point(px(4.), px(4.)), px(0.), false, false, at(6.25, 7.5));
                    ink.line_to(at(1.75, 12.));
                    ink.curve_to(at(4., 14.25), at(1., 15.));
                    ink.line_to(at(8.5, 9.75));
                    ink.curve_to(at(14., 4.5), at(15., 11.));
                }
                Page::Health => line(
                    &mut ink,
                    &[
                        (1., 8.5),
                        (4., 8.5),
                        (6.5, 1.75),
                        (9.5, 14.25),
                        (12., 7.5),
                        (15., 7.5),
                    ],
                ),
                Page::Catalog => {
                    for (x, y) in [(2., 2.), (9., 2.), (2., 9.)] {
                        rect(&mut ink, x, y, 4.5, 4.5);
                    }
                    ink.move_to(at(9., 11.));
                    arc(&mut ink, 2., 13., 11.);
                    arc(&mut ink, 2., 9., 11.);
                    line(&mut ink, &[(12.5, 12.5), (14.5, 14.5)]);
                }
                Page::Backups => {
                    rect(&mut ink, 1.5, 2.5, 13., 3.5);
                    line(
                        &mut ink,
                        &[(2.75, 6.), (2.75, 13.5), (13.25, 13.5), (13.25, 6.)],
                    );
                    line(&mut ink, &[(6.5, 9.), (9.5, 9.)]);
                }
                Page::Remote => {
                    for y in [2., 9.] {
                        rect(&mut ink, 1.75, y, 12.5, 5.);
                        line(&mut ink, &[(4., y + 2.5), (5., y + 2.5)]);
                    }
                }
                Page::Organizer => {
                    rect(&mut ink, 5.5, 1.5, 5., 4.);
                    for x in [1.5, 10.] {
                        rect(&mut ink, x, 10.5, 4.5, 4.);
                    }
                    line(&mut ink, &[(8., 5.5), (8., 8.)]);
                    line(
                        &mut ink,
                        &[(3.75, 10.5), (3.75, 8.), (12.25, 8.), (12.25, 10.5)],
                    );
                }
                Page::History => {
                    line(&mut ink, &[(1.5, 2.5), (1.5, 6.), (5., 6.)]);
                    ink.move_to(at(1.75, 6.));
                    arc(&mut ink, 6.25, 2.5, 11.);
                    line(&mut ink, &[(8., 4.75), (8., 8.), (10.5, 9.75)]);
                }
            }
            if let Ok(path) = ink.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .size(px(16.))
    .flex_none()
}

/// Quiet, monochrome document glyph for file-list rows.
pub(super) fn document(color: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let at = |x, y| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            let mut mark = PathBuilder::stroke(px(1.25));
            mark.move_to(at(4., 1.75));
            for (x, y) in [(9.25, 1.75), (12.5, 5.), (12.5, 14.25), (4., 14.25)] {
                mark.line_to(at(x, y));
            }
            mark.close();
            mark.move_to(at(9.25, 1.75));
            mark.line_to(at(9.25, 5.));
            mark.line_to(at(12.5, 5.));
            if let Ok(path) = mark.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .size(px(16.))
    .flex_none()
}

// Matching 16 px, round-stroked purpose glyphs. These are decorative; the
// enclosing read-only row exposes the role name and exact byte count.
pub(super) fn purpose(role: pira_core::storage_roles::StorageRole, color: u32) -> impl IntoElement {
    use pira_core::storage_roles::StorageRole::*;
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let at = |x, y| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            let mut pen =
                PathBuilder::stroke(px(1.25)).with_style(PathStyle::Stroke(StrokeOptions {
                    line_width: 1.25,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Default::default()
                }));
            let line = |path: &mut PathBuilder, points: &[(f32, f32)]| {
                if let Some((&(x, y), rest)) = points.split_first() {
                    path.move_to(at(x, y));
                    for &(x, y) in rest {
                        path.line_to(at(x, y));
                    }
                }
            };
            let rectangle = |path: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32| {
                line(path, &[(x, y), (x + w, y), (x + w, y + h), (x, y + h)]);
                path.close();
            };
            match role {
                Trash => {
                    line(&mut pen, &[(2., 4.5), (14., 4.5)]);
                    line(
                        &mut pen,
                        &[(5.5, 4.5), (5.5, 2.25), (10.5, 2.25), (10.5, 4.5)],
                    );
                    line(
                        &mut pen,
                        &[(3.5, 6.5), (4.5, 13.5), (11.5, 13.5), (12.5, 6.5)],
                    );
                    line(&mut pen, &[(6.5, 7.), (6.75, 11.)]);
                    line(&mut pen, &[(9.5, 7.), (9.25, 11.)]);
                }
                SystemLocation => {
                    rectangle(&mut pen, 3.75, 3.75, 8.5, 8.5);
                    rectangle(&mut pen, 6.25, 6.25, 3.5, 3.5);
                    for y in [6., 10.] {
                        line(&mut pen, &[(1.5, y), (3.75, y)]);
                        line(&mut pen, &[(12.25, y), (14.5, y)]);
                    }
                    for x in [6., 10.] {
                        line(&mut pen, &[(x, 1.5), (x, 3.75)]);
                        line(&mut pen, &[(x, 12.25), (x, 14.5)]);
                    }
                }
                AppLocation => {
                    for (x, y) in [(2., 2.), (9., 2.), (2., 9.), (9., 9.)] {
                        rectangle(&mut pen, x, y, 5., 5.);
                    }
                }
                AppDataLocation => {
                    pen.move_to(at(2.5, 4.));
                    pen.curve_to(at(8., 1.6), at(5., 1.6));
                    pen.curve_to(at(13.5, 4.), at(11., 1.6));
                    pen.curve_to(at(8., 6.4), at(11., 6.4));
                    pen.curve_to(at(2.5, 4.), at(5., 6.4));
                    pen.move_to(at(2.5, 4.));
                    pen.line_to(at(2.5, 12.));
                    pen.curve_to(at(8., 14.4), at(5., 14.4));
                    pen.curve_to(at(13.5, 12.), at(11., 14.4));
                    pen.line_to(at(13.5, 4.));
                    pen.move_to(at(2.5, 8.));
                    pen.curve_to(at(8., 10.4), at(5., 10.4));
                    pen.curve_to(at(13.5, 8.), at(11., 10.4));
                }
                CacheLocation => {
                    line(
                        &mut pen,
                        &[(1.75, 5.5), (8., 2.), (14.25, 5.5), (8., 9.), (1.75, 5.5)],
                    );
                    line(&mut pen, &[(2.25, 9.), (8., 12.25), (13.75, 9.)]);
                    line(&mut pen, &[(2.25, 12.), (8., 15.), (13.75, 12.)]);
                }
                DeveloperArtifact => {
                    line(&mut pen, &[(5., 4.), (1.5, 8.), (5., 12.)]);
                    line(&mut pen, &[(11., 4.), (14.5, 8.), (11., 12.)]);
                    line(&mut pen, &[(9.5, 2.75), (6.5, 13.25)]);
                }
                DeveloperDataLocation => {
                    rectangle(&mut pen, 2., 3., 12., 10.);
                    line(&mut pen, &[(5., 6.), (7., 8.), (5., 10.)]);
                    line(&mut pen, &[(9., 10.), (11., 10.)]);
                }
                PersonalFiles => {
                    line(
                        &mut pen,
                        &[
                            (1.5, 4.),
                            (1.5, 13.5),
                            (14.5, 13.5),
                            (14.5, 5.5),
                            (7.5, 5.5),
                            (5.75, 3.),
                            (2.5, 3.),
                            (1.5, 4.),
                        ],
                    );
                    line(&mut pen, &[(1.5, 7.5), (14.5, 7.5)]);
                }
                BrowserNamed => {
                    rectangle(&mut pen, 1.5, 2.75, 13., 10.5);
                    line(&mut pen, &[(1.5, 6.), (14.5, 6.)]);
                    line(&mut pen, &[(4., 4.5), (4.25, 4.5)]);
                    line(&mut pen, &[(6.5, 4.5), (6.75, 4.5)]);
                }
                VersionControlNamed => {
                    rectangle(&mut pen, 2.5, 2., 3., 3.);
                    rectangle(&mut pen, 2.5, 11., 3., 3.);
                    rectangle(&mut pen, 10.5, 2., 3., 3.);
                    line(&mut pen, &[(4., 5.), (4., 11.)]);
                    line(&mut pen, &[(12., 5.), (12., 8.), (4., 8.)]);
                }
                OtherProtected => {
                    rectangle(&mut pen, 3., 7., 10., 7.);
                    line(&mut pen, &[(5., 7.), (5., 2.5), (11., 2.5), (11., 7.)]);
                    line(&mut pen, &[(8., 10.), (8., 11.5)]);
                }
                Other => {
                    rectangle(&mut pen, 2.25, 2.25, 11.5, 11.5);
                    pen.move_to(at(6., 6.25));
                    pen.curve_to(at(8., 4.75), at(6.5, 4.75));
                    pen.curve_to(at(10., 6.75), at(10., 4.75));
                    pen.curve_to(at(8., 9.), at(10., 7.75));
                    pen.line_to(at(8., 9.5));
                    line(&mut pen, &[(8., 11.5), (8., 11.75)]);
                }
            }
            if let Ok(path) = pen.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .size(px(16.))
    .flex_none()
}
