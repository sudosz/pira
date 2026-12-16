use std::f64::consts::TAU;

const SHALLOW_RINGS: [(f64, f64); 2] = [(0.36, 0.64), (0.67, 1.0)];
const DEEP_RINGS: [(f64, f64); 3] = [(0.33, 0.53), (0.55, 0.75), (0.77, 1.0)];

pub(crate) fn ring_bands(deep: bool) -> &'static [(f64, f64)] {
    if deep { &DEEP_RINGS } else { &SHALLOW_RINGS }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Arc {
    pub start: f64,
    pub end: f64,
}

pub(crate) fn spans(weights: &[u64], parent: Arc) -> Vec<Arc> {
    let total: u128 = weights.iter().map(|&weight| u128::from(weight)).sum();
    let mut sum = 0_u128;
    weights
        .iter()
        .map(|&weight| {
            let edge = |units| {
                if total == 0 {
                    parent.start
                } else if units == total {
                    parent.end
                } else {
                    parent.start + (parent.end - parent.start) * units as f64 / total as f64
                }
            };
            let start = edge(sum);
            sum += u128::from(weight);
            Arc {
                start,
                end: edge(sum),
            }
        })
        .collect()
}

pub(crate) fn ring_at(bands: &[(f64, f64)], x: f64, y: f64) -> Option<(usize, f64)> {
    let radius = x.hypot(y);
    let ring = bands
        .iter()
        .position(|&(inner, outer)| radius >= inner && radius < outer)?;
    Some((ring, (y.atan2(x) / TAU + 0.25).rem_euclid(1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_preserve_parent_and_zero_weights_without_overflow() {
        let parent = Arc {
            start: 0.25,
            end: 0.75,
        };
        assert_eq!(
            spans(&[u64::MAX, 0, u64::MAX], parent),
            [
                Arc {
                    start: 0.25,
                    end: 0.5
                },
                Arc {
                    start: 0.5,
                    end: 0.5
                },
                Arc {
                    start: 0.5,
                    end: 0.75
                },
            ],
        );
        assert_eq!(
            spans(&[0], parent),
            [Arc {
                start: 0.25,
                end: 0.25
            }]
        );
    }

    #[test]
    fn hit_test_respects_hole_gap_and_north_clockwise_order() {
        let hit = |x, y| ring_at(ring_bands(false), x, y);
        assert_eq!(hit(0., 0.), None);
        assert_eq!(hit(0., -0.655), None);
        assert_eq!(hit(0., -0.5), Some((0, 0.)));
        assert_eq!(hit(0.8, 0.), Some((1, 0.25)));
        assert_eq!(hit(0., 0.8), Some((1, 0.5)));
        assert_eq!(hit(-0.8, 0.), Some((1, 0.75)));
        assert_eq!(hit(1.01, 0.), None);
        let deep = |x, y| ring_at(ring_bands(true), x, y);
        assert_eq!(deep(0., -0.45), Some((0, 0.)));
        assert_eq!(deep(0., -0.54), None);
        assert_eq!(deep(0., -0.65), Some((1, 0.)));
        assert_eq!(deep(0., -0.76), None);
        assert_eq!(deep(0., -0.88), Some((2, 0.)));
    }
}
