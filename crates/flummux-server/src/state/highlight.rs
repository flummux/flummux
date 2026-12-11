//! `highlight-pane`: pulsing a pane's border to draw the eye to it.

use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use flummux_protocol::HIGHLIGHT_MS_RANGE;

use super::State;
use crate::command::{Actor, CommandError, Outcome};
use crate::model::{AgentId, Cause, PaneId};
use crate::policy::HIGHLIGHT_WINDOW;
use crate::render::ticks_for;

/// How long a highlight pulses when it names no time, in milliseconds.
pub(crate) const DEFAULT_HIGHLIGHT_MS: u32 = 3_000;

/// When each agent started the highlights that still count against its
/// limit; at most [`HIGHLIGHT_LIMIT`](crate::policy::HIGHLIGHT_LIMIT) each.
#[derive(Debug, Default)]
pub(super) struct HighlightLog {
    /// The starts, oldest first.
    starts: BTreeMap<AgentId, VecDeque<Instant>>,
}

impl HighlightLog {
    /// How many highlights `agent` started in the window ending at `now`.
    pub(super) fn recent(&self, agent: AgentId, now: Instant) -> usize {
        self.starts.get(&agent).map_or(0, |starts| {
            starts.iter().filter(|start| within(**start, now)).count()
        })
    }

    /// Notes that `agent` started a highlight at `now`, dropping the starts
    /// the window has left behind.
    pub(super) fn record(&mut self, agent: AgentId, now: Instant) {
        let starts = self.starts.entry(agent).or_default();
        starts.retain(|start| within(*start, now));
        starts.push_back(now);
    }

    /// Drops everything noted about `agent`.
    pub(super) fn forget(&mut self, agent: AgentId) {
        self.starts.remove(&agent);
    }
}

/// Whether a highlight started at `start` still counts at `now`.
fn within(start: Instant, now: Instant) -> bool {
    now.saturating_duration_since(start) < HIGHLIGHT_WINDOW
}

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
        actor: &Actor,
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
        if let Some(agent) = actor.agent() {
            self.highlights.record(agent, self.clock.now());
        }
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
    use std::time::{Duration, Instant};

    use super::*;
    use crate::clock::Clock;
    use crate::command::{Axis, CommandError, CommandKind, Outcome};
    use crate::model::{AgentId, Cause, ClientId, PaneId, SessionId};
    use crate::outbox::OutboxReceiver;
    use crate::render::{BorderStyle, PULSE_TICKS, Pulse, PulseOptions, ticks_for};
    use crate::settings::ServerConfig;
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

    const RATE: &str = "agents may highlight at most 5 panes a minute";

    /// Whether `result` is a denial with the rate bound's reason.
    fn is_rate_refusal(result: &Result<Outcome, CommandError>) -> bool {
        matches!(result, Err(CommandError::Denied(denied)) if denied.reason == RATE)
    }

    /// Agent 7 highlighting its own `%1`, `count` times.
    fn own_highlights(h: &mut Harness, count: usize) {
        for _ in 0..count {
            let result = h.run(agent(7), highlight(P1, Some(100)));
            assert_eq!(result.ok(), Some(Outcome::PaneHighlighted));
        }
    }

    #[test]
    fn an_agents_sixth_highlight_in_a_minute_is_refused() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        own_highlights(&mut h, 5);
        assert!(is_rate_refusal(&h.run(agent(7), highlight(P1, None))));
        let person = h.run(human(1), highlight(P1, None));
        assert_eq!(person.ok(), Some(Outcome::PaneHighlighted));
    }

    #[test]
    fn the_rate_window_slides_at_sixty_seconds() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        own_highlights(&mut h, 5);
        h.clock.advance(Duration::from_millis(59_999));
        assert!(is_rate_refusal(&h.run(agent(7), highlight(P1, None))));
        h.clock.advance(Duration::from_millis(1));
        own_highlights(&mut h, 1);
    }

    #[test]
    fn refused_and_failed_highlights_do_not_count() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        for _ in 0..5 {
            let out_of_range = h.run(agent(7), highlight(P1, Some(50)));
            assert!(matches!(
                out_of_range,
                Err(CommandError::HighlightTimeOutOfRange { ms: 50 })
            ));
            let denied = h.run(agent(7), highlight(P0, None));
            assert_eq!(denied_kind(&denied), Some(CommandKind::HighlightPane));
        }
        own_highlights(&mut h, 5);
    }

    #[test]
    fn the_bound_wins_over_a_request_prompt() {
        let config = config_from("[agents]\nrequest = [\"pane.highlight\"]\n");
        let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
        assert_eq!(h.agent_split(7, 0), P1);
        let now = h.clock.now();
        for _ in 0..5 {
            h.state.highlights.record(AgentId(7), now);
        }
        assert!(is_rate_refusal(&h.run(agent(7), highlight(P1, None))));
    }

    #[test]
    fn each_agent_has_its_own_count_and_a_person_none() {
        let policy = Policy::with_dangerous([CommandKind::HighlightPane], InputMode::OwnPanes);
        let (mut h, _rx) = Harness::viewing_under(policy, INPUT_BACKLOG, Size::new(80, 24));
        assert_eq!(h.agent_split(7, 0), P1);
        own_highlights(&mut h, 5);
        assert!(is_rate_refusal(&h.run(agent(7), highlight(P1, None))));
        let other = h.run(agent(8), highlight(P1, None));
        assert_eq!(other.ok(), Some(Outcome::PaneHighlighted));
        let person = h.run(human(1), highlight(P1, None));
        assert_eq!(person.ok(), Some(Outcome::PaneHighlighted));
    }

    #[test]
    fn the_log_prunes_old_starts_and_forgets() {
        let (agent, t0) = (AgentId(1), Instant::now());
        let mut log = HighlightLog::default();
        for _ in 0..5 {
            log.record(agent, t0);
        }
        assert_eq!(log.recent(agent, t0), 5);
        let later = t0 + Duration::from_secs(61);
        assert_eq!(log.recent(agent, later), 0);
        log.record(agent, later);
        assert_eq!(log.starts[&agent].len(), 1);
        log.forget(agent);
        assert_eq!(log.recent(agent, later), 0);
    }

    #[test]
    fn a_disconnected_agents_count_is_forgotten() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        let _rx2 = h.client(2, 80, 24);
        let id = h.state.register_agent(ClientId(2), None, None).unwrap();
        let now = h.clock.now();
        for _ in 0..5 {
            h.state.highlights.record(id, now);
        }
        assert_eq!(h.state.highlights.recent(id, now), 5);
        h.state.remove_client(ClientId(2));
        assert_eq!(h.state.highlights.recent(id, now), 0);
    }

    #[test]
    fn a_bound_key_highlights_the_active_pane() {
        let config = config_from("[bindings]\nh = \"highlight-pane -d 500\"\n");
        let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
        h.press(1, b"\x02h");
        assert_eq!(h.pane(0).asked.map(|asked| asked.ticks), Some(5));
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn a_binding_with_a_bad_duration_fails_the_config_load() {
        let config = flummux_config::parse("[bindings]\nh = \"highlight-pane -d 50\"\n").unwrap();
        let error = ServerConfig::resolve(&config, Some("/bin/sh")).unwrap_err();
        assert_eq!(error.at, "[bindings] \"h\"");
        assert!(
            error.message.contains("invalid argument \"50\""),
            "{error:?}"
        );
    }
}
