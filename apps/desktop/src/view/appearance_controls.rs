//! Compact, keyboard-operable appearance controls for the workspace sidebar.
use super::{FullPathTip, Palette, caption, label};
use crate::{appearance::ThemeMode, workspace::Workspace};
use gpui::{
    Context, Div, FontWeight, KeyDownEvent, LineCap, LineJoin, PathBuilder, PathStyle, Role,
    StrokeOptions, Toggled, canvas, div, point, prelude::*, px, rgb, transparent_black,
};

#[derive(Clone, Copy)]
enum Icon {
    Sun,
    Moon,
    Display,
    Motion,
}

fn icon(kind: Icon, color: u32) -> impl IntoElement {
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
            match kind {
                Icon::Sun => {
                    ink.move_to(at(10.75, 8.));
                    ink.arc_to(point(px(2.75), px(2.75)), px(0.), false, true, at(5.25, 8.));
                    ink.arc_to(
                        point(px(2.75), px(2.75)),
                        px(0.),
                        false,
                        true,
                        at(10.75, 8.),
                    );
                    ink.close();
                    for (x, y, a, b) in [
                        (8., 1.2, 8., 2.65),
                        (8., 13.35, 8., 14.8),
                        (1.2, 8., 2.65, 8.),
                        (13.35, 8., 14.8, 8.),
                        (3.15, 3.15, 4.25, 4.25),
                        (11.75, 11.75, 12.85, 12.85),
                        (3.15, 12.85, 4.25, 11.75),
                        (11.75, 4.25, 12.85, 3.15),
                    ] {
                        ink.move_to(at(x, y));
                        ink.line_to(at(a, b));
                    }
                }
                Icon::Moon => {
                    ink.move_to(at(13.68, 10.3));
                    ink.cubic_bezier_to(at(3.4, 12.63), at(12.3, 14.45), at(6.65, 15.5));
                    ink.cubic_bezier_to(at(6.1, 2.25), at(0.15, 9.75), at(1.35, 3.85));
                    ink.cubic_bezier_to(at(13.68, 10.3), at(5.36, 7.6), at(9., 11.23));
                    ink.close();
                }
                Icon::Display => {
                    ink.move_to(at(2.9, 2.7));
                    ink.line_to(at(13.1, 2.7));
                    ink.curve_to(at(14.2, 3.8), at(14.2, 2.7));
                    ink.line_to(at(14.2, 10.15));
                    ink.curve_to(at(13.1, 11.25), at(14.2, 11.25));
                    ink.line_to(at(2.9, 11.25));
                    ink.curve_to(at(1.8, 10.15), at(1.8, 11.25));
                    ink.line_to(at(1.8, 3.8));
                    ink.curve_to(at(2.9, 2.7), at(1.8, 2.7));
                    ink.close();
                    ink.move_to(at(8., 11.25));
                    ink.line_to(at(8., 13.85));
                    ink.move_to(at(5., 13.85));
                    ink.line_to(at(11., 13.85));
                }
                Icon::Motion => {
                    ink.move_to(at(1.3, 8.3));
                    ink.line_to(at(4.3, 8.3));
                    ink.line_to(at(6.4, 4.25));
                    ink.line_to(at(9.1, 11.55));
                    ink.line_to(at(11.15, 7.45));
                    ink.line_to(at(14.65, 7.45));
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

const MODES: [(ThemeMode, Icon, &str, &str); 3] = [
    (ThemeMode::Light, Icon::Sun, "Light", "Light appearance"),
    (ThemeMode::Dark, Icon::Moon, "Dark", "Dark appearance"),
    (
        ThemeMode::System,
        Icon::Display,
        "System",
        "Follow system appearance",
    ),
];

fn theme_picker(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> impl IntoElement {
    let mut group = div()
        .id("appearance-picker")
        .role(Role::RadioGroup)
        .aria_label("Appearance")
        .aria_description("Use the left and right arrows to choose a theme.")
        .flex()
        .gap_1()
        .p(px(3.))
        .border_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.bg))
        .rounded(px(9.));
    for (i, (mode, glyph, title, help)) in MODES.into_iter().enumerate() {
        let active = this.theme_mode == mode;
        let ink = if active { p.text } else { p.muted };
        group = group.child(
            div()
                .id(("appearance-mode", i))
                .role(Role::RadioButton)
                .aria_label(help)
                .aria_toggled(if active {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .tab_index(0)
                .relative()
                .flex()
                .flex_1()
                .min_w_0()
                .h(px(43.))
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(3.))
                .rounded(px(6.))
                .border_1()
                .border_color(transparent_black())
                .when(active, |cell| cell.bg(rgb(p.active)))
                .hover(move |style| style.bg(rgb(p.active)))
                .focus_visible(move |style| style.border_color(rgb(p.focus)))
                .cursor_pointer()
                .child(icon(glyph, ink))
                .child(
                    label(title, ink)
                        .text_size(px(10.5))
                        .line_height(px(13.))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        }),
                )
                .when(active, |cell| {
                    cell.child(
                        div()
                            .absolute()
                            .top(px(5.))
                            .right(px(5.))
                            .size(px(4.))
                            .rounded_full()
                            .bg(rgb(p.text)),
                    )
                })
                .tooltip(move |_, cx| {
                    cx.new(|_| FullPathTip {
                        value: help.into(),
                        palette: p,
                    })
                    .into()
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_theme_mode(mode, window, cx);
                }))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    let count = MODES.len();
                    if event.keystroke.modifiers.number_of_modifiers() != 0 {
                        return;
                    }
                    let next = match event.keystroke.key.as_str() {
                        "left" => (i + count - 1) % count,
                        "right" => (i + 1) % count,
                        _ => return,
                    };
                    // The buttons are consecutive tab stops inside this row.
                    // Move to the actual selected radio, including on wrap.
                    for _ in 0..i.abs_diff(next) {
                        if next > i {
                            window.focus_next(cx);
                        } else {
                            window.focus_prev(cx);
                        }
                    }
                    this.set_theme_mode(MODES[next].0, window, cx);
                    cx.stop_propagation();
                })),
        );
    }
    group
}

fn motion_switch(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> impl IntoElement {
    let reduced = !this.motion;
    let help = if cx.reduce_motion() {
        "Pira preference. Your system also requests reduced motion."
    } else {
        "Reduce transitions in Pira."
    };
    div()
        .id("appearance-reduce-motion")
        .role(Role::Switch)
        .aria_label("Reduce motion")
        .aria_toggled(if reduced {
            Toggled::True
        } else {
            Toggled::False
        })
        .aria_description(help)
        .tab_index(0)
        .h(px(32.))
        .px_1()
        .flex()
        .items_center()
        .gap_2()
        .border_1()
        .border_color(transparent_black())
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(p.active)))
        .focus_visible(move |style| style.border_color(rgb(p.focus)))
        .child(icon(Icon::Motion, p.muted))
        .child(label("Reduce motion", p.muted).flex_1().text_size(px(12.)))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .when_else(
                    reduced,
                    |track| track.justify_end(),
                    |track| track.justify_start(),
                )
                .w(px(26.))
                .h(px(15.))
                .px(px(2.))
                .rounded_full()
                .border_1()
                .border_color(rgb(if reduced { p.text } else { p.dim }))
                .bg(rgb(if reduced { p.button } else { p.active }))
                .child(div().size(px(9.)).rounded_full().bg(rgb(if reduced {
                    p.button_text
                } else {
                    p.muted
                }))),
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_motion(cx)))
}

pub(super) fn render(
    this: &Workspace,
    context: &'static str,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    div()
        .flex_none()
        .border_t_1()
        .border_color(rgb(p.border))
        .pt_3()
        .flex()
        .flex_col()
        .gap(px(7.))
        .child(caption(context, p))
        .child(theme_picker(this, p, cx))
        .child(motion_switch(this, p, cx))
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .items_center()
                .gap_x_2()
                .child(
                    label("Preview-first alpha", p.dim)
                        .text_size(px(10.))
                        .line_height(px(15.)),
                )
                .child(
                    label(concat!("v", env!("CARGO_PKG_VERSION")), p.dim)
                        .text_size(px(10.))
                        .line_height(px(15.)),
                ),
        )
}
