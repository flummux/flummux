//! `highlight-pane`: pulsing a pane's border to draw the eye to it.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::time::Instant;

use flummux_protocol::{DEFAULT_HIGHLIGHT_MS, HIGHLIGHT_MS_RANGE};

use super::State;
use crate::command::{Actor, CommandError, Outcome};
use crate::model::{AgentId, Cause, PaneId, SessionId};
use crate::policy::HIGHLIGHT_WINDOW;
use crate::render::ticks_for;

/// The fewest ticks a requested highlight runs. A tick already queued when
/// the request arrives can pass before the first frame, so one tick alone
/// might never be drawn.
const MIN_HIGHLIGHT_TICKS: u64 = 2;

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
        let ticks = ticks_for(ms).max(MIN_HIGHLIGHT_TICKS);
        self.start_mark(pane, Cause::Asked, ticks);
        self.flag_unless_shown(pane);
        if let Some(agent) = actor.agent() {
            self.highlights.record(agent, self.clock.now());
        }
        Ok(Outcome::PaneHighlighted)
    }

    /// Flags the window `pane` is in, unless the pane is on show to whoever
    /// views its session, and has the session's bar drawn again.
    fn flag_unless_shown(&mut self, pane: PaneId) {
        let Some(loc) = self.locate(pane) else {
            return;
        };
        let Some(session) = self.sessions.get_mut(&loc.session) else {
            return;
        };
        if session.shows(pane) {
            return;
        }
        if let Some(window) = session.windows.get_mut(&loc.window) {
            window.flag_for(pane);
            session.dirty = true;
        }
    }

    /// Clears the flag of each session's active window, but for panes behind
    /// its zoomed one, in each session an attached client shows. A session no
    /// client shows keeps its flags.
    pub(super) fn clear_shown_flags(&mut self) {
        let shown: HashSet<SessionId> = self.viewed_sessions().collect();
        for session in self.sessions.values_mut() {
            if !shown.contains(&session.id) {
                continue;
            }
            if let Some(window) = session.windows.get_mut(&session.active) {
                window.seen();
            }
        }
    }

    /// Ends every highlight whose time is up, on show or not, and has the
    /// sessions still drawing one redrawn.
    pub(super) fn expire_highlights(&mut self) {
        let (now, tick) = (self.clock.now(), self.tick);
        for session in self.sessions.values_mut() {
            let ended: Vec<PaneId> = session
                .windows
                .values_mut()
                .flat_map(|window| window.panes.values_mut())
                .filter_map(|pane| pane.end_due_highlights(now, tick).then_some(pane.id))
                .collect();
            session.dirty |= ended.into_iter().any(|pane| session.shows(pane));
        }
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::Color;

    use flummux_config::{InputMode, Options, PulseEffect, RippleDirection};
    use flummux_protocol::Size;

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, Policy, WindowId, agent, denied_kind, human,
        select_window,
    };
    use std::time::{Duration, Instant};

    use super::*;
    use crate::clock::Clock;
    use crate::command::{
        Axis, CommandError, CommandKind, Outcome, PaneFields, PaneTarget, WindowTarget,
    };
    use crate::model::{AgentId, Cause, ClientId, PaneId, SessionId};
    use crate::outbox::OutboxReceiver;
    use crate::render::{Cue, PULSE_TICKS, Pulse, PulseOptions, ticks_for};
    use crate::settings::ServerConfig;
    use crate::testing::config_from;

    /// The requested-highlight options under the default look.
    fn asked() -> PulseOptions {
        PulseOptions {
            highlight: Color::Indexed(5),
            ..PulseOptions::default()
        }
    }

    /// Client 1 viewing session `$0`, under a policy that lists
    /// `pane.highlight`.
    fn listed() -> (Harness, OutboxReceiver) {
        let policy = Policy::with_dangerous([CommandKind::HighlightPane], InputMode::OwnPanes);
        Harness::viewing_under(policy, INPUT_BACKLOG, Size::new(80, 24))
    }

    /// Asserts that `result` is a highlight that started.
    fn assert_highlighted(result: Result<Outcome, CommandError>) {
        assert_eq!(result.ok(), Some(Outcome::PaneHighlighted));
    }

    #[test]
    fn a_requested_highlight_pulses_in_its_colour_then_ends_on_a_persons_pane() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.state.start_mark(P1, Cause::Asked, 5);
        assert_eq!(
            h.border(P1),
            Some(Pulse {
                options: asked(),
                age: 0,
                length: 5,
                cue: Cue::Request
            })
        );
        h.ticks(4);
        h.take_dirty(0);
        h.state.tick();
        assert!(h.take_dirty(0), "the tick that ends it is drawn");
        h.assert_unmarked(P1);
    }

    #[test]
    fn a_requested_highlight_on_an_agents_pane_returns_to_its_steady_mark() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        h.ticks(PULSE_TICKS);
        h.state.start_mark(P1, Cause::Asked, 5);
        let cue = h.border(P1).map(|pulse| pulse.cue);
        assert_eq!(cue, Some(Cue::RequestOverMark));
        h.ticks(5);
        h.assert_agent_mark_steady(P1);
    }

    /// Two panes viewed, `P1` two ticks into a 50-tick requested highlight.
    fn two_ticks_into_a_request() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_pair();
        h.state.start_mark(P1, Cause::Asked, 50);
        h.ticks(2);
        (h, rx)
    }

    #[test]
    fn activity_wins_over_a_requested_highlight_and_it_resumes() {
        let (mut h, _rx) = two_ticks_into_a_request();
        h.state.restart_pulse(P1);
        assert_eq!(
            h.border(P1),
            Some(Pulse {
                options: PulseOptions::default(),
                age: 0,
                length: PULSE_TICKS,
                cue: Cue::Mark
            })
        );
        h.ticks(PULSE_TICKS);
        assert_eq!(
            h.border(P1),
            Some(Pulse {
                options: asked(),
                age: 32,
                length: 50,
                cue: Cue::Request
            })
        );
    }

    #[test]
    fn a_requested_highlight_does_not_hide_a_running_typing_pulse() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.state.restart_pulse(P1);
        h.ticks(1);
        h.state.start_mark(P1, Cause::Asked, 50);
        assert_eq!(
            h.border(P1),
            Some(Pulse {
                options: PulseOptions::default(),
                age: 1,
                length: PULSE_TICKS,
                cue: Cue::Mark
            })
        );
    }

    #[test]
    fn a_second_request_restarts_with_its_own_length() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.state.start_mark(P1, Cause::Asked, 50);
        h.ticks(10);
        h.state.start_mark(P1, Cause::Asked, 3);
        assert_eq!(
            h.border(P1),
            Some(Pulse {
                options: asked(),
                age: 0,
                length: 3,
                cue: Cue::Request
            })
        );
        h.ticks(3);
        assert!(!h.state.is_animating());
    }

    #[test]
    fn a_requested_highlight_under_zoom_is_not_drawn() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.run(
            human(1),
            Command::ZoomPane {
                window: WindowId(0),
                pane: None,
            },
        )
        .unwrap();
        h.state.start_mark(P1, Cause::Asked, 5);
        let view = h.state.view(SessionId(0)).unwrap();
        assert_eq!(view.panes.len(), 1);
        assert_eq!(view.panes[0].border, None);
    }

    #[test]
    fn a_reload_to_an_empty_pulse_list_stops_a_running_ripple() {
        let (mut h, _rx) = two_ticks_into_a_request();
        let ripple = |h: &Harness| h.border(P1).and_then(Pulse::ripple);
        assert!(
            ripple(&h).is_some(),
            "the highlight ripples before the reload"
        );
        h.state
            .apply_config(config_from("[options]\npane-highlight-pulse = []\n"));
        assert!(h.border(P1).is_some(), "the highlight itself still runs");
        assert_eq!(ripple(&h), None);
        h.state.tick();
        assert_eq!(ripple(&h), None);
    }

    fn highlight(pane: PaneId, duration_ms: Option<u32>) -> Command {
        Command::HighlightPane { pane, duration_ms }
    }

    #[test]
    fn a_person_highlights_any_pane_for_the_default_time() {
        let (mut h, _rx) = Harness::viewing_pair();
        let result = h.run(human(1), highlight(P0, None));
        assert_highlighted(result);
        assert_eq!(h.pane(0).asked.unwrap().ticks, PULSE_TICKS);
        assert_eq!(ticks_for(DEFAULT_HIGHLIGHT_MS), PULSE_TICKS);
    }

    #[test]
    fn the_duration_is_bounded() {
        let (mut h, _rx) = Harness::viewing_pair();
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
        assert_eq!(h.pane(0).asked.unwrap().ticks, MIN_HIGHLIGHT_TICKS);
        h.run(human(1), highlight(P0, Some(10_000))).unwrap();
        assert_eq!(h.pane(0).asked.unwrap().ticks, 100);
    }

    #[test]
    fn the_shortest_highlight_outlasts_a_tick_queued_before_its_first_frame() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.state.restart_pulse(P0);
        h.run(human(1), highlight(P1, Some(100))).unwrap();
        h.ticks(1);
        assert_eq!(h.border(P1).map(|pulse| pulse.cue), Some(Cue::Request));
        h.ticks(1);
        assert_eq!(h.border(P1), None);
    }

    /// Lets `ms` milliseconds pass with no animation tick, then ends
    /// the highlights whose time is up.
    fn pass(h: &mut Harness, ms: u64) {
        h.clock.advance(Duration::from_millis(ms));
        h.state.expire_highlights();
    }

    #[test]
    fn a_request_in_a_hidden_window_ends_on_time() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, true);
        let due = h.clock.now() + Duration::from_secs(3);
        h.run(human(1), highlight(P0, None)).unwrap();
        assert!(!h.state.is_animating());
        assert_eq!(h.state.next_deadline(), Some(due));
        h.take_dirty(0);
        pass(&mut h, 3_000);
        assert!(!h.take_dirty(0), "ending a hidden highlight draws nothing");
        assert_eq!(h.state.next_deadline(), None);
        let back = Command::SelectWindow {
            session: SessionId(0),
            target: WindowTarget::Last,
        };
        h.run(human(1), back).unwrap();
        h.assert_unmarked(P0);
    }

    /// Asserts that `pane`'s highlight ends, and its end is drawn, once `ms`
    /// more milliseconds have passed with no animation tick.
    fn assert_ends_drawn(h: &mut Harness, pane: PaneId, ms: u64) {
        h.take_dirty(0);
        pass(h, ms);
        assert!(h.take_dirty(0), "its end is drawn");
        h.assert_unmarked(pane);
    }

    /// Client 1 viewing session `$0` with a second window shown over `%0`'s
    /// and nothing waiting to be drawn.
    fn hidden_window() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_pair();
        h.new_window(0, true);
        h.take_dirty(0);
        (h, rx)
    }

    /// Starts a typing pulse on `%0` and lets its whole time pass with no
    /// animation tick, asserting that the clock ends it.
    fn run_out_a_typing_pulse(h: &mut Harness) {
        let due = h.clock.now() + Duration::from_secs(3);
        h.state.restart_pulse(P0);
        assert_eq!(h.state.next_deadline(), Some(due));
        pass(h, 3_000);
        assert_eq!(h.state.next_deadline(), None);
    }

    #[test]
    fn a_typing_pulse_in_a_hidden_window_does_not_play_once_its_time_is_up() {
        let (mut h, _rx) = hidden_window();
        run_out_a_typing_pulse(&mut h);
        assert!(!h.take_dirty(0), "ending a hidden pulse draws nothing");
        h.run(human(1), select_window(WindowId(0))).unwrap();
        h.assert_unmarked(P0);
    }

    #[test]
    fn an_agents_pane_created_in_a_hidden_window_is_steady_once_its_pulse_is_over() {
        let (mut h, _rx) = hidden_window();
        let pane = h.agent_split(7, 0);
        pass(&mut h, 3_000);
        assert_eq!(h.state.next_deadline(), None);
        h.run(human(1), select_window(WindowId(0))).unwrap();
        assert!(!h.state.is_animating());
        h.assert_agent_mark_steady(pane);
    }

    #[test]
    fn a_typing_pulse_shown_midway_plays_only_until_its_time_is_up() {
        let (mut h, _rx) = hidden_window();
        h.state.restart_pulse(P0);
        pass(&mut h, 2_000);
        h.run(human(1), select_window(WindowId(0))).unwrap();
        assert!(h.state.is_animating());
        assert_ends_drawn(&mut h, P0, 1_000);
    }

    #[test]
    fn a_request_outlasts_a_typing_pulse_that_ends_by_the_clock() {
        let (mut h, _rx) = Harness::viewing_pair();
        let due = h.clock.now() + Duration::from_secs(5);
        h.state.start_mark(P1, Cause::Asked, 50);
        h.state.restart_pulse(P1);
        pass(&mut h, 3_000);
        assert_eq!(h.border(P1).map(|pulse| pulse.cue), Some(Cue::Request));
        assert_eq!(h.state.next_deadline(), Some(due));
    }

    #[test]
    fn a_typing_pulse_on_show_ends_by_its_own_time_without_ticks() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.state.restart_pulse(P1);
        pass(&mut h, 2_000);
        h.state.restart_pulse(P1);
        pass(&mut h, 2_999);
        assert!(h.state.is_animating(), "typing again starts its time again");
        assert_ends_drawn(&mut h, P1, 1);
    }

    #[test]
    fn highlights_hidden_by_zoom_end_on_time_undrawn() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.zoom();
        h.take_dirty(0);
        h.state.restart_pulse(P1);
        h.state.start_mark(P1, Cause::Asked, PULSE_TICKS);
        pass(&mut h, 3_000);
        assert!(!h.take_dirty(0), "ending a hidden pulse draws nothing");
        h.zoom();
        h.assert_unmarked(P1);
    }

    #[test]
    fn a_pulse_on_the_zoomed_pane_ends_drawn() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.zoom();
        h.state.restart_pulse(P0);
        assert_ends_drawn(&mut h, P0, 3_000);
    }

    #[test]
    fn a_pulse_with_nothing_to_draw_on_shows_on_a_split_until_its_time_is_up() {
        let (mut typed, _rx) = Harness::viewing(INPUT_BACKLOG);
        typed.state.restart_pulse(P0);
        let (mut asked, _rx) = Harness::viewing_options(outward);
        asked.run(human(1), highlight(P0, None)).unwrap();
        for (mut h, cue) in [(typed, Cue::Mark), (asked, Cue::Request)] {
            pass(&mut h, 2_000);
            h.split(0, Axis::LeftRight, false);
            assert!(h.state.is_animating());
            let shown = h.border(P0).map(|pulse| (pulse.cue, pulse.age));
            assert_eq!(shown, Some((cue, 0)), "from its beginning");
            assert_ends_drawn(&mut h, P0, 1_000);
        }
    }

    #[test]
    fn a_typing_pulse_without_a_border_ends_by_the_clock() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        run_out_a_typing_pulse(&mut h);
        h.split(0, Axis::LeftRight, false);
        h.assert_unmarked(P0);
    }

    /// Whether window `window` of session `$0` carries the highlight flag.
    fn flagged(h: &Harness, window: WindowId) -> bool {
        !h.session(0).windows[&window].unseen_highlights.is_empty()
    }

    /// Client 1 viewing session `$0` with a second window open and shown,
    /// and `%0`, in the hidden first window, highlighted for `ms`.
    fn hidden_highlight(ms: u32) -> (Harness, OutboxReceiver, WindowId) {
        let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
        let (shown, _) = h.new_window(0, true);
        h.state.render_dirty();
        h.run(human(1), highlight(P0, Some(ms))).unwrap();
        (h, rx, shown)
    }

    #[test]
    fn highlighting_a_hidden_window_flags_it() {
        let (mut h, _rx, shown) = hidden_highlight(500);
        assert!(flagged(&h, WindowId(0)));
        assert!(!flagged(&h, shown));
        assert!(h.take_dirty(0), "the bar is drawn again");
        h.state.render_dirty();
        assert!(
            flagged(&h, WindowId(0)),
            "a frame of another window keeps it"
        );
    }

    #[test]
    fn highlighting_a_pane_on_show_flags_nothing() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.run(human(1), highlight(P1, None)).unwrap();
        assert!(!flagged(&h, WindowId(0)));
        h.zoom();
        h.run(human(1), highlight(P0, None)).unwrap();
        assert!(!flagged(&h, WindowId(0)), "the zoomed pane is on show");
    }

    #[test]
    fn showing_the_window_clears_the_flag() {
        let (mut h, _rx, _) = hidden_highlight(500);
        assert!(flagged(&h, WindowId(0)));
        h.run(human(1), select_window(WindowId(0))).unwrap();
        let rows = h.state.status_rows(SessionId(0), PaneFields::NONE);
        let shown = &rows[0].window;
        assert!(
            shown.active && !shown.highlighted,
            "a window that shows its pane is not flagged"
        );
        h.state.render_dirty();
        assert!(!flagged(&h, WindowId(0)));
    }

    /// Asserts that a person showing window `@0` takes its flag away.
    fn assert_showing_unflags(h: &mut Harness) {
        h.run(human(1), select_window(WindowId(0))).unwrap();
        h.state.render_dirty();
        assert!(!flagged(h, WindowId(0)));
    }

    #[test]
    fn the_flag_outlives_the_highlight() {
        let (mut h, _rx, _) = hidden_highlight(500);
        pass(&mut h, 500);
        h.state.render_dirty();
        assert_eq!(h.pane(0).asked, None);
        assert!(
            flagged(&h, WindowId(0)),
            "it waits for the window to be shown"
        );
        assert_showing_unflags(&mut h);
    }

    #[test]
    fn a_session_no_client_views_keeps_the_flag() {
        let mut h = Harness::with_session();
        h.new_window(0, true);
        h.run(human(0), highlight(P0, None)).unwrap();
        h.run(human(0), select_window(WindowId(0))).unwrap();
        h.state.render_dirty();
        assert!(flagged(&h, WindowId(0)), "nobody has seen it");
        let _rx = h.client(1, 80, 24);
        h.attach(1, None).unwrap();
        h.state.render_dirty();
        assert!(!flagged(&h, WindowId(0)));
    }

    /// Client 1 viewing session `$0`, its panes `%0 | %1` with `%0` zoomed,
    /// and `%1`, behind it, highlighted for half a second.
    fn highlight_behind_zoom() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_pair();
        h.zoom();
        h.state.render_dirty();
        h.run(human(1), highlight(P1, Some(500))).unwrap();
        (h, rx)
    }

    /// The `highlighted` of window `@0`'s row in a listing.
    fn listed_flag(h: &Harness) -> bool {
        h.state.status_rows(SessionId(0), PaneFields::NONE)[0]
            .window
            .highlighted
    }

    fn zoom_on(pane: Option<PaneId>) -> Command {
        Command::ZoomPane {
            window: WindowId(0),
            pane,
        }
    }

    #[test]
    fn highlighting_a_pane_behind_a_zoomed_one_flags_the_window() {
        let (mut h, _rx) = highlight_behind_zoom();
        assert!(h.take_dirty(0), "the bar is drawn again");
        assert!(listed_flag(&h));
        assert!(!h.state.is_animating(), "the flag needs no ticks");
        h.state.render_dirty();
        pass(&mut h, 500);
        h.state.render_dirty();
        assert_eq!(h.pane(1).asked, None);
        assert!(listed_flag(&h), "it outlives the highlight");
    }

    #[test]
    fn the_flag_of_a_pane_behind_a_zoomed_one_clears_once_it_is_on_show() {
        let unzoom = [zoom_on(None)];
        let zoom_onto_it = [zoom_on(None), zoom_on(Some(P1))];
        let select = [Command::SelectPane {
            window: WindowId(0),
            origin: None,
            target: PaneTarget::Id(P1),
        }];
        for shows_it in [&unzoom[..], &zoom_onto_it, &select] {
            let (mut h, _rx) = highlight_behind_zoom();
            assert!(listed_flag(&h));
            for cmd in shows_it {
                h.run(human(1), cmd.clone()).unwrap();
            }
            assert!(!listed_flag(&h), "{shows_it:?}");
            h.state.render_dirty();
            assert!(!flagged(&h, WindowId(0)), "{shows_it:?}");
        }
    }

    #[test]
    fn showing_a_window_keeps_the_flag_of_a_pane_behind_its_zoomed_one() {
        let (mut h, _rx) = highlight_behind_zoom();
        h.run(human(1), highlight(P0, None)).unwrap();
        h.new_window(0, true);
        h.state.render_dirty();
        assert!(listed_flag(&h), "hidden window");
        h.run(human(1), select_window(WindowId(0))).unwrap();
        h.state.render_dirty();
        assert!(listed_flag(&h), "its pane is still hidden");
        h.zoom();
        h.state.render_dirty();
        assert!(!flagged(&h, WindowId(0)));
    }

    #[test]
    fn the_flag_left_by_a_pane_that_is_gone_clears_when_its_zoomed_window_is_shown() {
        let close = Command::KillPane { pane: P1 };
        let move_away = Command::BreakPane {
            pane: P1,
            to: None,
            focus: false,
        };
        for leaves in [close, move_away] {
            let (mut h, _rx) = Harness::viewing_three_panes();
            h.new_window(0, true);
            h.run(human(1), highlight(P1, None)).unwrap();
            h.run(human(1), leaves).unwrap();
            h.zoom();
            h.state.render_dirty();
            assert!(listed_flag(&h), "the flag is the window's");
            assert_showing_unflags(&mut h);
        }
    }

    #[test]
    fn a_window_nobody_views_forgets_highlighted_panes_that_are_gone() {
        let mut h = Harness::with_session();
        for _ in 0..3 {
            let pane = h.split(0, Axis::LeftRight, false);
            h.new_window(0, true);
            h.run(human(0), highlight(pane, None)).unwrap();
            h.run(human(0), Command::KillPane { pane }).unwrap();
            assert!(flagged(&h, WindowId(0)), "the flag is the window's");
            h.run(human(0), select_window(WindowId(0))).unwrap();
        }
        assert_eq!(
            h.session(0).windows[&WindowId(0)].unseen_highlights.len(),
            1
        );
    }

    #[test]
    fn a_session_no_client_views_flags_a_pane_behind_a_zoomed_one() {
        let mut h = Harness::with_session();
        h.split(0, Axis::LeftRight, false);
        h.run(human(0), zoom_on(None)).unwrap();
        h.run(human(0), highlight(P1, None)).unwrap();
        assert!(listed_flag(&h));
        let _rx = h.client(1, 80, 24);
        h.attach(1, None).unwrap();
        h.state.render_dirty();
        assert!(listed_flag(&h), "the client sees only the zoomed pane");
    }

    /// The ripple moves only outward.
    fn outward(options: &mut Options) {
        options.highlight_ripple_direction = RippleDirection::Out;
    }

    /// The pulse only fades the border.
    fn no_ripple(options: &mut Options) {
        options.pane_highlight_pulse = vec![PulseEffect::Colour];
    }

    /// Highlights `%0` for the default time and asserts that it asks for no
    /// ticks.
    fn assert_asks_for_no_ticks(h: &mut Harness) {
        h.run(human(1), highlight(P0, None)).unwrap();
        h.take_dirty(0);
        assert!(!h.state.is_animating());
        h.state.tick();
        assert!(!h.take_dirty(0), "a tick draws nothing");
    }

    #[test]
    fn a_request_with_nothing_to_draw_asks_for_no_ticks_and_ends_by_the_clock() {
        for options in [outward, no_ripple] {
            let (mut h, _rx) = Harness::viewing_options(options);
            assert_asks_for_no_ticks(&mut h);
            pass(&mut h, 3_000);
            assert_eq!(h.pane(0).asked, None);
        }
    }

    #[test]
    fn a_request_on_a_zoomed_pane_with_nothing_to_draw_asks_for_no_ticks() {
        for options in [outward, no_ripple] {
            let (mut h, _rx) = Harness::viewing_options(options);
            h.split(0, Axis::LeftRight, false);
            h.zoom();
            assert_asks_for_no_ticks(&mut h);
            h.zoom();
            assert!(h.state.is_animating(), "a border is on show");
        }
    }

    #[test]
    fn a_request_that_ripples_inward_too_keeps_its_ticks_without_a_border() {
        let (mut h, _rx) = Harness::viewing_options(|options| {
            options.highlight_ripple_direction = RippleDirection::Both;
        });
        h.run(human(1), highlight(P0, None)).unwrap();
        assert!(h.state.is_animating());
    }

    #[test]
    fn a_reload_that_turns_the_ripple_inward_brings_the_ticks_back() {
        let (mut h, _rx) = Harness::viewing_options(outward);
        assert_asks_for_no_ticks(&mut h);
        h.state.apply_config(config_from(""));
        assert!(h.state.is_animating());
    }

    #[test]
    fn a_request_on_show_ends_by_its_own_time_without_ticks() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.run(human(1), highlight(P1, Some(500))).unwrap();
        pass(&mut h, 400);
        h.run(human(1), highlight(P1, Some(500))).unwrap();
        pass(&mut h, 499);
        assert_eq!(h.border(P1).map(|pulse| pulse.cue), Some(Cue::Request));
        assert_ends_drawn(&mut h, P1, 1);
    }

    #[test]
    fn an_agent_highlights_its_own_pane_but_not_a_persons() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        let own = h.run(agent(7), highlight(P1, None));
        assert_highlighted(own);
        let persons = h.run(agent(7), highlight(P0, None));
        assert_eq!(denied_kind(&persons), Some(CommandKind::HighlightPane));
        assert_eq!(h.pane(0).asked, None);
    }

    #[test]
    fn listing_pane_highlight_lets_an_agent_highlight_any_pane() {
        let (mut h, _rx) = listed();
        let result = h.run(agent(7), highlight(P0, None));
        assert_highlighted(result);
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
        let (mut h, _rx) = listed();
        for actor in [agent(7), human(1)] {
            h.assert_pane_not_found(actor, highlight(missing, None), missing);
        }
    }

    #[test]
    fn a_highlighted_pane_that_closes_stops_animating() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.run(human(1), highlight(P1, None)).unwrap();
        assert!(h.state.is_animating());
        h.run(human(1), Command::KillPane { pane: P1 }).unwrap();
        h.state.tick();
        assert!(!h.state.is_animating());
    }

    #[test]
    fn the_prompt_says_how_long() {
        let (h, _rx) = Harness::viewing_pair();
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
            assert_highlighted(result);
        }
    }

    #[test]
    fn an_agents_sixth_highlight_in_a_minute_is_refused() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        own_highlights(&mut h, 5);
        assert!(is_rate_refusal(&h.run(agent(7), highlight(P1, None))));
        let person = h.run(human(1), highlight(P1, None));
        assert_highlighted(person);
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
        let (mut h, _rx) = listed();
        assert_eq!(h.agent_split(7, 0), P1);
        own_highlights(&mut h, 5);
        assert!(is_rate_refusal(&h.run(agent(7), highlight(P1, None))));
        let other = h.run(agent(8), highlight(P1, None));
        assert_highlighted(other);
        let person = h.run(human(1), highlight(P1, None));
        assert_highlighted(person);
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
        h.input(1, b"\x02h");
        assert_eq!(h.pane(0).asked.map(|asked| asked.ticks), Some(5));
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn a_binding_with_a_bad_duration_fails_the_config_load() {
        let config = flummux_config::parse("[bindings]\nh = \"highlight-pane -d 50\"\n").unwrap();
        let error = ServerConfig::resolve(&config, Some("/bin/sh")).unwrap_err();
        assert_eq!(error.at, "[bindings] \"h\"");
        assert_eq!(
            error.message,
            "invalid argument \"50\" for highlight-pane -d: expected a number of \
             milliseconds from 100 to 10000"
        );
    }
}
