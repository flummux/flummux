//! `highlight-pane`: pulsing a pane's border to draw the eye to it.

use flummux_protocol::HIGHLIGHT_MS_RANGE;

use super::State;
use crate::command::{CommandError, Outcome};
use crate::model::{Cause, PaneId};
use crate::render::ticks_for;

/// How long a highlight pulses when it names no time, in milliseconds.
pub(crate) const DEFAULT_HIGHLIGHT_MS: u32 = 3_000;

impl State {
    /// Pulses `pane`'s border for `duration_ms` milliseconds, the default
    /// time for `None`, in the colour of a requested highlight. A highlight
    /// that still runs on the pane starts again.
    ///
    /// # Errors
    ///
    /// [`CommandError::HighlightTimeOutOfRange`] for a time outside
    /// [`HIGHLIGHT_MS_RANGE`] and [`CommandError::PaneNotFound`] for an
    /// unknown pane. Neither changes anything.
    pub(super) fn highlight_pane(
        &mut self,
        pane: PaneId,
        duration_ms: Option<u32>,
    ) -> Result<Outcome, CommandError> {
        let ms = duration_ms.unwrap_or(DEFAULT_HIGHLIGHT_MS);
        if !HIGHLIGHT_MS_RANGE.contains(&ms) {
            return Err(CommandError::HighlightTimeOutOfRange { ms });
        }
        if self.pane(pane).is_none() {
            return Err(CommandError::PaneNotFound(pane));
        }
        self.start_mark(pane, Cause::Asked, ticks_for(ms));
        Ok(Outcome::PaneHighlighted)
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{Attrs, Color};

    use flummux_config::InputMode;
    use flummux_protocol::Size;

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, Policy, WindowId, agent, denied_kind, human,
    };
    use super::*;
    use crate::command::{Axis, CommandError, CommandKind, Outcome};
    use crate::model::{Cause, PaneId, SessionId};
    use crate::outbox::OutboxReceiver;
    use crate::render::{BorderStyle, PULSE_TICKS, Pulse, PulseOptions, ticks_for};
    use crate::testing::config_from;

    /// The requested-highlight options under the default look.
    fn asked() -> PulseOptions {
        PulseOptions {
            highlight: Color::Indexed(5),
            ..PulseOptions::default()
        }
    }

    /// Client 1 viewing a person's `%0 | %1` with nothing waiting to be drawn.
    fn pair() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        h.take_dirty(0);
        (h, rx)
    }

    fn ticks(h: &mut Harness, count: u64) {
        for _ in 0..count {
            h.state.tick();
        }
    }

    #[test]
    fn a_requested_highlight_pulses_in_its_colour_then_ends_on_a_persons_pane() {
        let (mut h, _rx) = pair();
        h.state.start_mark(P1, Cause::Asked, 5);
        assert_eq!(
            h.border(P1),
            Some(Pulse {
                options: asked(),
                age: 0,
                length: 5
            })
        );
        ticks(&mut h, 4);
        h.take_dirty(0);
        h.state.tick();
        assert!(h.take_dirty(0), "the tick that ends it is drawn");
        assert_eq!(h.border(P1), None);
        assert!(!h.state.is_animating());
    }

    #[test]
    fn a_requested_highlight_on_an_agents_pane_returns_to_its_steady_mark() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        ticks(&mut h, PULSE_TICKS);
        h.state.start_mark(P1, Cause::Asked, 5);
        ticks(&mut h, 5);
        let steady = h.border(P1).unwrap().style(BorderStyle::PLAIN);
        assert_eq!((steady.fg, steady.attrs), (Color::Indexed(3), Attrs::EMPTY));
    }

    #[test]
    fn activity_wins_over_a_requested_highlight_and_it_resumes() {
        let (mut h, _rx) = pair();
        h.state.start_mark(P1, Cause::Asked, 50);
        ticks(&mut h, 2);
        h.state.restart_pulse(P1);
        assert_eq!(
            h.border(P1),
            Some(Pulse {
                options: PulseOptions::default(),
                age: 0,
                length: PULSE_TICKS
            })
        );
        ticks(&mut h, PULSE_TICKS);
        assert_eq!(
            h.border(P1),
            Some(Pulse {
                options: asked(),
                age: 32,
                length: 50
            })
        );
    }

    #[test]
    fn a_requested_highlight_does_not_hide_a_running_typing_pulse() {
        let (mut h, _rx) = pair();
        h.state.restart_pulse(P1);
        ticks(&mut h, 1);
        h.state.start_mark(P1, Cause::Asked, 50);
        assert_eq!(
            h.border(P1),
            Some(Pulse {
                options: PulseOptions::default(),
                age: 1,
                length: PULSE_TICKS
            })
        );
    }

    #[test]
    fn a_second_request_restarts_with_its_own_length() {
        let (mut h, _rx) = pair();
        h.state.start_mark(P1, Cause::Asked, 50);
        ticks(&mut h, 10);
        h.state.start_mark(P1, Cause::Asked, 3);
        assert_eq!(
            h.border(P1),
            Some(Pulse {
                options: asked(),
                age: 0,
                length: 3
            })
        );
        ticks(&mut h, 3);
        assert!(!h.state.is_animating());
    }

    #[test]
    fn a_requested_highlight_under_zoom_is_not_drawn() {
        let (mut h, _rx) = pair();
        h.run(
            human(1),
            Command::ZoomPane {
                window: WindowId(0),
            },
        )
        .unwrap();
        h.state.start_mark(P1, Cause::Asked, 5);
        let view = h.state.view(SessionId(0)).unwrap();
        assert_eq!(view.panes.len(), 1);
        assert_eq!(view.panes[0].border, None);
    }

    fn highlight(pane: PaneId, duration_ms: Option<u32>) -> Command {
        Command::HighlightPane { pane, duration_ms }
    }

    #[test]
    fn a_person_highlights_any_pane_for_the_default_time() {
        let (mut h, _rx) = pair();
        let result = h.run(human(1), highlight(P0, None));
        assert_eq!(result.ok(), Some(Outcome::PaneHighlighted));
        assert_eq!(h.pane(0).asked.unwrap().ticks, PULSE_TICKS);
        assert_eq!(ticks_for(DEFAULT_HIGHLIGHT_MS), PULSE_TICKS);
    }

    #[test]
    fn the_duration_is_bounded() {
        let (mut h, _rx) = pair();
        for bad in [99, 10_001] {
            let refused = h.run(human(1), highlight(P0, Some(bad)));
            let Err(error) = refused else {
                panic!("{bad} ms was accepted");
            };
            assert!(matches!(error, CommandError::HighlightTimeOutOfRange { ms } if ms == bad));
            assert_eq!(
                error.to_string(),
                format!("highlight time must be 100 to 10000 ms, not {bad}")
            );
            assert_eq!(h.pane(0).asked, None);
        }
        h.run(human(1), highlight(P0, Some(100))).unwrap();
        assert_eq!(h.pane(0).asked.unwrap().ticks, 1);
        h.run(human(1), highlight(P0, Some(10_000))).unwrap();
        assert_eq!(h.pane(0).asked.unwrap().ticks, 100);
    }

    #[test]
    fn an_agent_highlights_its_own_pane_but_not_a_persons() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        let own = h.run(agent(7), highlight(P1, None));
        assert_eq!(own.ok(), Some(Outcome::PaneHighlighted));
        let persons = h.run(agent(7), highlight(P0, None));
        assert_eq!(denied_kind(&persons), Some(CommandKind::HighlightPane));
        assert_eq!(h.pane(0).asked, None);
    }

    #[test]
    fn listing_pane_highlight_lets_an_agent_highlight_any_pane() {
        let policy = Policy::with_dangerous([CommandKind::HighlightPane], InputMode::OwnPanes);
        let (mut h, _rx) = Harness::viewing_under(policy, INPUT_BACKLOG, Size::new(80, 24));
        let result = h.run(agent(7), highlight(P0, None));
        assert_eq!(result.ok(), Some(Outcome::PaneHighlighted));
    }

    #[test]
    fn deny_refuses_it_on_the_agents_own_pane() {
        let config = config_from("[agents]\ndeny = [\"pane.highlight\"]\n");
        let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
        assert_eq!(h.agent_split(7, 0), P1);
        let result = h.run(agent(7), highlight(P1, None));
        assert_eq!(denied_kind(&result), Some(CommandKind::HighlightPane));
        assert_eq!(h.pane(1).asked, None);
    }

    #[test]
    fn a_missing_pane_is_denied_to_an_agent_and_not_found_otherwise() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let missing = PaneId(9);
        let denied = h.run(agent(7), highlight(missing, None));
        assert_eq!(denied_kind(&denied), Some(CommandKind::HighlightPane));
        let policy = Policy::with_dangerous([CommandKind::HighlightPane], InputMode::OwnPanes);
        let (mut h, _rx) = Harness::viewing_under(policy, INPUT_BACKLOG, Size::new(80, 24));
        for actor in [agent(7), human(1)] {
            let result = h.run(actor, highlight(missing, None));
            assert!(matches!(result, Err(CommandError::PaneNotFound(pane)) if pane == missing));
        }
    }

    #[test]
    fn a_highlighted_pane_that_closes_stops_animating() {
        let (mut h, _rx) = pair();
        h.run(human(1), highlight(P1, None)).unwrap();
        assert!(h.state.is_animating());
        h.run(human(1), Command::KillPane { pane: P1 }).unwrap();
        h.state.tick();
        assert!(!h.state.is_animating());
    }

    #[test]
    fn the_prompt_says_how_long() {
        let (h, _rx) = pair();
        let line = h.state.describe(&highlight(P1, Some(500)), &[]);
        assert!(line.starts_with("highlight-pane %1"), "{line}");
        assert!(line.ends_with(": for 0.5 s"), "{line}");
        let line = h.state.describe(&highlight(P1, None), &[]);
        assert!(line.ends_with(": for 3 s"), "{line}");
    }
}
