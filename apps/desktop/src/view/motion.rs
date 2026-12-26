//! Short, one-shot native visual feedback. Modal and navigation controls keep
//! their final geometry, focus and accessibility state throughout the effect.
use crate::workspace::Workspace;
use gpui::{
    Animation, AnimationExt, AnyElement, Context, IntoElement, Styled, div, ease_in_out, px, rgb,
};
// The verified removal dialogs currently exist only on Linux.
#[cfg(target_os = "linux")]
use gpui::{InteractiveElement, ParentElement, PathBuilder, canvas, point};
use std::time::Duration;

mod curve;

pub(super) const STANDARD_MS: u64 = curve::DURATION_MS;

pub(super) fn transition() -> Animation {
    transition_for(STANDARD_MS)
}

/// Existing smaller reveals may use their own short duration while sharing
/// the same easing and frame cap.
pub(super) fn transition_for(duration_ms: u64) -> Animation {
    Animation::new(Duration::from_millis(duration_ms.clamp(80, 180)))
        .with_easing(ease_in_out)
        .with_max_fps(curve::MAX_FPS)
}

pub(super) fn entry_opacity(progress: f32) -> f32 {
    curve::modal_opacity(progress)
}

fn enabled(workspace: &Workspace, cx: &Context<Workspace>) -> bool {
    workspace.motion && !cx.reduce_motion()
}

/// The absolute, occluding overlay is mounted immediately. Opacity is the
/// only animated property; neither the panel nor its controls move or scale.
pub(super) fn modal<E: IntoElement + Styled + 'static>(
    element: E,
    name: &'static str,
    workspace: &Workspace,
    cx: &Context<Workspace>,
) -> AnyElement {
    if !enabled(workspace, cx) {
        return element.into_any_element();
    }
    element
        .with_animation(
            (name, workspace.modal_motion_epoch),
            transition(),
            |element, progress| element.opacity(entry_opacity(progress)),
        )
        .into_any_element()
}

/// Context actions reveal once per new selection, with final geometry and
/// focus targets available immediately. Additional members do not restart it.
pub(super) fn selection_controls<E: IntoElement + Styled + 'static>(
    element: E,
    workspace: &Workspace,
    cx: &Context<Workspace>,
) -> AnyElement {
    if !enabled(workspace, cx) || workspace.file_selection_epoch == 0 {
        return element.into_any_element();
    }
    element
        .with_animation(
            ("file-selection-controls", workspace.file_selection_epoch),
            transition_for(120),
            |element, progress| element.opacity(0.72 + 0.28 * progress),
        )
        .into_any_element()
}

/// Animate only the thin decorative accent, not the selected navigation
/// control. The label, keyboard focus ring and click target remain still.
pub(super) fn active_marker(
    workspace: &Workspace,
    color: u32,
    cx: &Context<Workspace>,
) -> AnyElement {
    let marker = div()
        .absolute()
        .left(px(2.))
        .top(px(9.))
        .bottom(px(9.))
        .w(px(2.))
        .rounded(px(2.))
        .bg(rgb(color));
    if !enabled(workspace, cx) || workspace.motion_epoch == 0 {
        return marker.into_any_element();
    }
    marker
        .with_animation(
            ("navigation-active-marker", workspace.motion_epoch),
            transition(),
            |marker, progress| {
                let inset = px(curve::marker_inset(progress));
                marker
                    .top(inset)
                    .bottom(inset)
                    .opacity(curve::marker_opacity(progress))
            },
        )
        .into_any_element()
}

/// A spoiler-inspired, one-shot acknowledgement after a verified backend
/// result. The check remains static and the particles are decorative; no file
/// row vanishes, no index is modified, and no success is inferred from motion.
#[cfg(target_os = "linux")]
pub(super) fn removal_receipt(
    name: &'static str,
    generation: u64,
    color: u32,
    background: u32,
    workspace: &Workspace,
    cx: &Context<Workspace>,
) -> AnyElement {
    let badge = div()
        .id((name, generation))
        .relative()
        .size(px(36.))
        .flex_none()
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(24.))
                .rounded(px(8.))
                .bg(rgb(background))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            let at = |x, y| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
                            let mut ink = PathBuilder::stroke(px(1.5));
                            ink.move_to(at(3., 8.));
                            ink.line_to(at(6.5, 11.));
                            ink.line_to(at(13., 4.));
                            if let Ok(path) = ink.build() {
                                window.paint_path(path, rgb(color));
                            }
                        },
                    )
                    .size(px(16.))
                    .flex_none(),
                ),
        );
    if !enabled(workspace, cx) {
        return badge.into_any_element();
    }
    const IDS: [&str; curve::RECEIPT_PARTICLES] = [
        "receipt-fragment-0",
        "receipt-fragment-1",
        "receipt-fragment-2",
        "receipt-fragment-3",
        "receipt-fragment-4",
        "receipt-fragment-5",
    ];
    badge
        .children(IDS.into_iter().enumerate().map(|(index, id)| {
            let (x, y, opacity) = curve::receipt_fragment(index, 0.0);
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .size(px(3.))
                .rounded(px(1.))
                .bg(rgb(color))
                .opacity(opacity)
                .with_animation(
                    (id, generation),
                    Animation::new(Duration::from_millis(curve::RECEIPT_MS))
                        .with_easing(ease_in_out)
                        .with_max_fps(30.0),
                    move |fragment, progress| {
                        let (x, y, opacity) = curve::receipt_fragment(index, progress);
                        fragment.left(px(x)).top(px(y)).opacity(opacity)
                    },
                )
        }))
        .into_any_element()
}
