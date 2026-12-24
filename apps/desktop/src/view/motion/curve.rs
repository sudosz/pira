//! Shared bounded transition timing and decorative geometry.
pub(super) const DURATION_MS: u64 = 160;
pub(super) const MAX_FPS: f32 = 45.0;

pub(super) fn modal_opacity(progress: f32) -> f32 {
    0.76 + 0.24 * progress.clamp(0.0, 1.0)
}

pub(super) fn marker_inset(progress: f32) -> f32 {
    9.0 + 4.0 * (1.0 - progress.clamp(0.0, 1.0))
}

pub(super) fn marker_opacity(progress: f32) -> f32 {
    0.65 + 0.35 * progress.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn out_of_bounds_progress_is_clamped() {
        assert_eq!(modal_opacity(-1.0), modal_opacity(0.0));
        assert_eq!(modal_opacity(2.0), modal_opacity(1.0));
        assert_eq!(marker_opacity(-1.0), marker_opacity(0.0));
        assert_eq!(marker_opacity(2.0), marker_opacity(1.0));
        assert_eq!(marker_inset(-1.0), marker_inset(0.0));
        assert_eq!(marker_inset(2.0), marker_inset(1.0));
    }
}
