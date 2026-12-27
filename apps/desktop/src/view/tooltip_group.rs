//! Native grouped tooltips: a deliberate first hover, immediate sibling
//! hints, and one finite grace period. GPUI owns cancellation/visibility.
use super::{FullPathTip, Palette};
use gpui::{Div, Stateful, prelude::*};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const INITIAL_DELAY: Duration = Duration::from_millis(400);
const GRACE: Duration = Duration::from_millis(220);

#[derive(Clone, Copy, Debug, Default)]
struct Timing {
    revealed: bool,
    left_at: Option<Instant>,
}

impl Timing {
    fn delay(self, now: Instant) -> Duration {
        if self.revealed
            && self
                .left_at
                .is_none_or(|left| now.saturating_duration_since(left) < GRACE)
        {
            Duration::ZERO
        } else {
            INITIAL_DELAY
        }
    }

    fn enter(&mut self, now: Instant) {
        if self.delay(now) == INITIAL_DELAY {
            self.revealed = false;
        }
        self.left_at = None;
    }

    fn exit(&mut self, now: Instant) {
        self.left_at = Some(now);
    }
}

#[derive(Clone, Default)]
pub(crate) struct TooltipGroup(Rc<Cell<Timing>>);

impl TooltipGroup {
    pub(super) fn track(&self, parent: Stateful<Div>) -> Stateful<Div> {
        let group = self.clone();
        parent.on_hover(move |inside, window, cx| {
            let mut state = group.0.get();
            let now = Instant::now();
            if *inside {
                state.enter(now);
                group.0.set(state);
                window.refresh();
            } else {
                state.exit(now);
                group.0.set(state);
                if !state.revealed {
                    return;
                }
                // No repeating timers or animations. Reset only if this exact
                // leave is still current when the grace period completes.
                let group = group.clone();
                window
                    .spawn(cx, async move |cx| {
                        cx.background_executor().timer(GRACE).await;
                        let mut state = group.0.get();
                        if state.left_at == Some(now) {
                            state.revealed = false;
                            group.0.set(state);
                            cx.update(|window, _| window.refresh()).ok();
                        }
                    })
                    .detach();
            }
        })
    }

    pub(super) fn tip(
        &self,
        button: Stateful<Div>,
        text: &'static str,
        p: Palette,
    ) -> Stateful<Div> {
        let group = self.clone();
        button
            .tooltip_show_delay(self.0.get().delay(Instant::now()))
            .tooltip(move |window, cx| {
                let mut state = group.0.get();
                state.revealed = true;
                group.0.set(state);
                // Native tooltip builder has no entry animation; after the
                // first reveal GPUI can transition to adjacent hints directly.
                window.refresh();
                cx.new(|_| FullPathTip {
                    value: text.into(),
                    palette: p,
                })
                .into()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_first_hover_is_deliberate_then_siblings_are_instant() {
        let start = Instant::now();
        let mut state = Timing::default();
        state.enter(start);
        assert_eq!(state.delay(start), INITIAL_DELAY);
        state.revealed = true;
        assert_eq!(state.delay(start + INITIAL_DELAY), Duration::ZERO);
        assert_eq!(state.delay(start + Duration::from_secs(5)), Duration::ZERO);
    }

    #[test]
    fn a_brief_gap_does_not_reset_but_a_long_exit_does() {
        let start = Instant::now();
        let mut state = Timing {
            revealed: true,
            left_at: None,
        };
        state.exit(start);
        state.enter(start + GRACE / 2);
        assert_eq!(state.delay(start + GRACE / 2), Duration::ZERO);
        state.exit(start + GRACE);
        state.enter(start + GRACE * 2);
        assert_eq!(state.delay(start + GRACE * 2), INITIAL_DELAY);
    }

    #[test]
    fn leaving_before_a_tooltip_is_shown_never_warms_the_group() {
        let start = Instant::now();
        let mut state = Timing::default();
        state.enter(start);
        state.exit(start + GRACE / 2);
        state.enter(start + GRACE);
        assert_eq!(state.delay(start + GRACE), INITIAL_DELAY);
    }
}
