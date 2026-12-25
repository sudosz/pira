//! Activity for genuinely pending operations. Unknown work has no percentage.
//! Only known work exposes a numeric accessibility value.
use super::Palette;
use gpui::{Animation, AnimationExt, Div, Role, SharedString, div, prelude::*, px, relative, rgb};
use std::time::Duration;

fn track(p: Palette) -> Div {
    div()
        .relative()
        .w_full()
        .h(px(4.))
        .rounded(px(2.))
        .overflow_hidden()
        .bg(rgb(p.border))
}

pub(super) fn unknown(
    id: &'static str,
    name: impl Into<SharedString>,
    p: Palette,
    animate: bool,
) -> gpui::Stateful<Div> {
    // Unanchored moving marker means activity, not "24% done". Keep the
    // marker centered and still when motion is reduced or cancellation settles.
    let marker = div()
        .absolute()
        .top_0()
        .h_full()
        .w(relative(0.24))
        .rounded(px(2.))
        .bg(rgb(p.muted));
    let marker = if animate {
        marker
            .with_animation(
                (id, 0usize),
                Animation::new(Duration::from_millis(1680))
                    .repeat()
                    .with_max_fps(20.0),
                |marker, phase| {
                    marker.left(relative(
                        0.38 * (1.0 - (phase * std::f32::consts::TAU).cos()),
                    ))
                },
            )
            .into_any_element()
    } else {
        marker.left(relative(0.38)).into_any_element()
    };
    track(p)
        .id(id)
        .role(Role::ProgressIndicator)
        .aria_label(name)
        .aria_description("Work in progress; completion amount unknown")
        .child(marker)
}

fn fraction(done: u64, total: u64) -> Option<f64> {
    (total != 0).then(|| done.min(total) as f64 / total as f64)
}

pub(super) fn known(
    id: &'static str,
    name: impl Into<SharedString>,
    done: u64,
    total: u64,
    p: Palette,
) -> gpui::Stateful<Div> {
    let Some(ratio) = fraction(done, total) else {
        return unknown(id, name, p, false);
    };
    track(p)
        .id(id)
        .role(Role::ProgressIndicator)
        .aria_label(name)
        .aria_min_numeric_value(0.)
        .aria_max_numeric_value(100.)
        .aria_numeric_value(ratio * 100.)
        .aria_description(format!("{} of {total}", done.min(total)))
        .child(
            div()
                .h_full()
                .w(relative(ratio as f32))
                .rounded(px(2.))
                .bg(rgb(p.text)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_total_cannot_be_a_fraction() {
        assert_eq!(fraction(0, 0), None);
        assert_eq!(fraction(15, 0), None);
    }

    #[test]
    fn measured_fraction_is_bounded_and_monotone() {
        assert_eq!(fraction(0, 10), Some(0.));
        assert_eq!(fraction(5, 10), Some(0.5));
        assert_eq!(fraction(10, 10), Some(1.));
        assert_eq!(fraction(11, 10), Some(1.));
        assert_eq!(fraction(u64::MAX, u64::MAX), Some(1.));
    }
}
