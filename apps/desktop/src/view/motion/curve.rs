//! Shared bounded transition timing and decorative geometry.
pub(super) const DURATION_MS: u64 = 160;
pub(super) const MAX_FPS: f32 = 45.0;

/// Finite critically damped spring envelope. It settles exactly at 1 without
/// bounce or moving controls; the normalized endpoint avoids a late snap.
pub(super) fn settle(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    if t == 1.0 {
        return 1.0;
    }
    let k = 6.0_f32;
    let x = k * t;
    ((1.0 - (1.0 + x) * (-x).exp()) / (1.0 - (1.0 + k) * (-k).exp())).clamp(0.0, 1.0)
}

pub(super) fn modal_opacity(progress: f32) -> f32 {
    0.76 + 0.24 * progress.clamp(0.0, 1.0)
}

pub(super) fn marker_inset(progress: f32) -> f32 {
    9.0 + 4.0 * (1.0 - progress.clamp(0.0, 1.0))
}

pub(super) fn marker_opacity(progress: f32) -> f32 {
    0.65 + 0.35 * progress.clamp(0.0, 1.0)
}

// Six tiny particles dissolve around a fixed acknowledgement glyph. They never
// represent a file's bytes, obscure text, or extend outside the 36px badge.
#[cfg(any(target_os = "linux", test))]
pub(super) const RECEIPT_MS: u64 = 260;
#[cfg(any(target_os = "linux", test))]
pub(super) const RECEIPT_PARTICLES: usize = 6;
#[cfg(any(target_os = "linux", test))]
const FRAGMENT_VECTORS: [(f32, f32); RECEIPT_PARTICLES] = [
    (-1.0, -0.35),
    (-0.55, -0.85),
    (0.55, -0.85),
    (1.0, -0.35),
    (0.6, 0.8),
    (-0.6, 0.8),
];

#[cfg(any(target_os = "linux", test))]
pub(super) fn receipt_fragment(index: usize, progress: f32) -> (f32, f32, f32) {
    let t = progress.clamp(0.0, 1.0);
    let (dx, dy) = FRAGMENT_VECTORS[index];
    let distance = 8.0 + 6.5 * t;
    (16.5 + dx * distance, 16.5 + dy * distance, 0.55 * (1.0 - t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_settles_without_overshoot_or_reversal() {
        assert_eq!(settle(0.0), 0.0);
        assert_eq!(settle(1.0), 1.0);
        let mut previous = 0.0;
        for frame in 0..=1000 {
            let value = settle(frame as f32 / 1000.0);
            assert!((previous..=1.0).contains(&value));
            previous = value;
        }
        assert!(settle(0.5) > 0.7);
    }

    #[test]
    fn transition_is_short_and_bounded() {
        assert!((80..=180).contains(&DURATION_MS));
        const { assert!(MAX_FPS <= 60.0) };
    }

    #[test]
    fn modal_and_marker_reach_unmodified_final_style() {
        assert_eq!(modal_opacity(1.0), 1.0);
        assert_eq!(marker_opacity(1.0), 1.0);
        assert_eq!(marker_inset(1.0), 9.0);
        // In the compact 32px navigation row the marker remains inside.
        let mut old = (modal_opacity(0.0), marker_opacity(0.0), marker_inset(0.0));
        for frame in 1..=100 {
            let progress = frame as f32 / 100.0;
            let next = (
                modal_opacity(progress),
                marker_opacity(progress),
                marker_inset(progress),
            );
            assert!((0.76..=1.0).contains(&next.0));
            assert!((0.65..=1.0).contains(&next.1));
            assert!((9.0..=13.0).contains(&next.2));
            assert!(next.0 >= old.0 && next.1 >= old.1 && next.2 <= old.2);
            assert!(32.0 - 2.0 * next.2 > 0.0);
            old = next;
        }
    }

    #[test]
    fn receipt_fragments_stay_inside_badge_and_dissolve_once() {
        assert_eq!(RECEIPT_PARTICLES, 6);
        assert!((200..=300).contains(&RECEIPT_MS));
        for index in 0..RECEIPT_PARTICLES {
            let mut previous_opacity = 1.0;
            for frame in 0..=100 {
                let (x, y, opacity) = receipt_fragment(index, frame as f32 / 100.0);
                assert!((0.0..=33.0).contains(&x));
                assert!((0.0..=33.0).contains(&y));
                assert!((0.0..=previous_opacity).contains(&opacity));
                previous_opacity = opacity;
            }
            assert_eq!(receipt_fragment(index, 1.0).2, 0.0);
            assert_eq!(receipt_fragment(index, 2.0), receipt_fragment(index, 1.0));
        }
    }

    #[test]
    fn out_of_bounds_progress_is_clamped() {
        assert_eq!(modal_opacity(-1.0), modal_opacity(0.0));
        assert_eq!(modal_opacity(2.0), modal_opacity(1.0));
        assert_eq!(marker_opacity(-1.0), marker_opacity(0.0));
        assert_eq!(marker_opacity(2.0), marker_opacity(1.0));
        assert_eq!(marker_inset(-1.0), marker_inset(0.0));
        assert_eq!(marker_inset(2.0), marker_inset(1.0));
    }
}
