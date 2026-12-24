//! Short, one-shot native visual feedback. Modal and navigation controls keep
//! their final geometry, focus and accessibility state throughout the effect.
use crate::workspace::Workspace;
use gpui::{
    Animation, AnimationExt, AnyElement, Context, IntoElement, Styled, div, ease_in_out, px, rgb,
};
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
