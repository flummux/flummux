//! `highlight-pane`: pulsing a pane's border to draw the eye to it.

#[cfg(test)]
mod tests {
    use flummux_protocol::{Attrs, Color};

    use super::super::harness::{Command, Harness, P1, WindowId, human};
    use crate::command::Axis;
    use crate::model::{Cause, SessionId};
    use crate::outbox::OutboxReceiver;
    use crate::render::{BorderStyle, PULSE_TICKS, Pulse, PulseOptions};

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
}
