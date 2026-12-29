//! What the state does unprompted, and when: the timers the event loop waits
//! for, and acting on the ones that are due.

use std::time::{Duration, Instant};

use super::{MAX_FRAME_GAP, SYNC_TIMEOUT};
use crate::model::{ClientEntry, ClientId, PaneId};
use crate::state::State;

impl State {
    /// Acts on every timer that is due, in this order: the message lines,
    /// boxes, window names, pane numbers, mouse gestures, held updates,
    /// highlights and the status bar's tick, then every Escape the
    /// clients held, as if it had just been typed, and last what
    /// [`State::settle_due`] settles. Held keys come after the boxes and the
    /// pane numbers, since what takes them depends on what is still up.
    pub(crate) fn on_deadline(&mut self) {
        self.expire_message_lines();
        self.expire_floats();
        self.rename_due();
        self.expire_pickers();
        self.mouse_due();
        self.expire_pane_timers();
        self.status_tick();
        self.act_on_due_keys();
        self.settle_due();
    }

    /// Acts on every key the clients held that is now due, as
    /// [`State::client_input`] acts on a read in which nothing more arrived.
    pub(in crate::state) fn act_on_due_keys(&mut self) {
        let now = self.now();
        for client in self.clients_due(now, |entry| entry.keys.deadline()) {
            self.client_input(client, &[]);
        }
    }

    /// Acts on the timers the panes hold that are due: held updates and
    /// highlights.
    pub(in crate::state) fn expire_pane_timers(&mut self) {
        self.expire_syncs();
        self.expire_highlights();
    }

    /// Releases every held update that has lasted [`SYNC_TIMEOUT`], so its
    /// pane shows what has arrived. That counts as a change to the pane's
    /// screen, for the trees that preview it, and marks the session showing
    /// it printed.
    fn expire_syncs(&mut self) {
        let now = self.clock.now();
        for session in self.sessions.values_mut() {
            let active = session.active;
            for (&id, window) in &mut session.windows {
                let due: Vec<PaneId> = window
                    .panes
                    .values()
                    .filter(|pane| {
                        pane.sync_since
                            .is_some_and(|since| since + SYNC_TIMEOUT <= now)
                    })
                    .map(|pane| pane.id)
                    .collect();
                for pane_id in due {
                    let shown = id == active && window.shows(pane_id);
                    if let Some(pane) = window.panes.get_mut(&pane_id) {
                        pane.screen.release_sync();
                        pane.sync_since = None;
                        pane.screen_changed();
                        session.printed |= shown;
                    }
                }
            }
        }
    }

    /// [`State::next_deadline_at`] now by the state's clock.
    #[cfg(test)]
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.next_deadline_at(self.clock.now())
    }

    /// The earliest moment the state has something to do without being
    /// messaged, as it is at `now`: the first of every pending timer, where
    /// a timer due as soon as possible is due at `now`. Add new timers here,
    /// and what acts on them to [`State::on_deadline`]. Only the next question
    /// is acted on elsewhere: [`State::ask_next_question`] runs after every
    /// message.
    fn next_deadline_at(&self, now: Instant) -> Option<Instant> {
        let key_timers = self.clients.values().filter_map(|c| c.keys.deadline());
        let overlays = self.clients.values().filter_map(ClientEntry::overlay_due);
        let pickers = self.clients.values().filter_map(|c| c.picker?.until);
        let panes = self
            .sessions
            .values()
            .flat_map(|session| session.windows.values())
            .flat_map(|window| window.panes.values())
            .flat_map(|pane| {
                let sync = pane.sync_since.map(|since| since + SYNC_TIMEOUT);
                let highlights = [pane.highlight, pane.asked].into_iter().flatten();
                sync.into_iter()
                    .chain(highlights.filter_map(|mark| mark.expires))
            });
        key_timers
            .chain(overlays)
            .chain(pickers)
            .chain(panes)
            .chain(self.name_deadline())
            .chain(self.mouse_deadline())
            .chain(self.pending.next_deadline())
            .chain(self.questions.next_deadline())
            .chain(self.next_question_due())
            .chain(self.status_due(now))
            .min()
    }

    /// The clients whose timer, as `timer` reads it, is due at `now`, in id
    /// order.
    pub(crate) fn clients_due(
        &self,
        now: Instant,
        timer: impl Fn(&ClientEntry) -> Option<Instant>,
    ) -> Vec<ClientId> {
        let mut due: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, entry)| timer(entry).is_some_and(|at| at <= now))
            .map(|(&id, _)| id)
            .collect();
        due.sort_unstable();
        due
    }

    /// The current time by the state's clock.
    pub(crate) fn now(&self) -> Instant {
        self.clock.now()
    }

    /// The current time by the state's clock, in whole seconds since the Unix
    /// epoch.
    pub(crate) fn unix_seconds(&self) -> u64 {
        self.clock.unix_seconds()
    }

    /// Whether a frame is owed for changes that began at `started`: true once
    /// [`MAX_FRAME_GAP`] has passed since then by the state's clock.
    pub(crate) fn frame_due(&self, started: Instant) -> bool {
        self.clock.now().saturating_duration_since(started) >= MAX_FRAME_GAP
    }

    /// How long until [`State::next_deadline_at`] now, by the state's clock,
    /// zero if it has passed.
    pub(crate) fn until_deadline(&self) -> Option<Duration> {
        let now = self.clock.now();
        self.next_deadline_at(now)
            .map(|at| at.saturating_duration_since(now))
    }

    /// Whether [`State::next_deadline_at`] now has come, by the state's
    /// clock.
    pub(crate) fn deadline_due(&self) -> bool {
        self.until_deadline().is_some_and(|wait| wait.is_zero())
    }
}

#[cfg(test)]
mod tests {
    use flummux_config::MessageType;
    use flummux_protocol::Size;

    use super::*;
    use crate::clock::Clock;
    use crate::command::{Axis, MessageOverrides};
    use crate::event_loop::StateMsg;
    use crate::floating::Ending;
    use crate::floating::question::tests::colours;
    use crate::floating::tests::{Y, float};
    use crate::keys::{Button, Mods, MouseEvent, MouseKind};
    use crate::model::SessionId;
    use crate::state::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, WindowId, agent, human, side_by_side,
    };
    use crate::state::{Asking, Ticket};
    use crate::testing::config_from;

    const BSU: &[u8] = b"\x1b[?2026h";
    const ESU: &[u8] = b"\x1b[?2026l";

    fn first_cell(h: &Harness) -> char {
        h.state.view(SessionId(0)).unwrap().panes[0].snapshot.cells[0].ch
    }

    /// Feeds `parts` to the first pane as one read, and says whether the
    /// session was redrawn and what its first cell shows.
    fn drawn_after(h: &mut Harness, parts: &[&[u8]]) -> (bool, char) {
        h.state.pane_output(P0, &parts.concat());
        (h.take_dirty(0), first_cell(h))
    }

    /// Moves the clock on by `ms`, ends the held updates that are due and says
    /// whether the session was redrawn.
    fn redrawn_after(h: &mut Harness, ms: u64) -> bool {
        h.clock.advance(Duration::from_millis(ms));
        h.state.expire_syncs();
        h.take_dirty(0)
    }

    fn sync_harness() -> Harness {
        let mut h = Harness::safe();
        h.create(Some("a"));
        h.take_dirty(0);
        h
    }

    #[test]
    fn output_inside_an_update_is_not_drawn_until_it_ends() {
        let mut h = sync_harness();
        assert_eq!(
            drawn_after(&mut h, &[BSU, b"x"]),
            (true, ' '),
            "the screen as the update began is drawn"
        );
        assert_eq!(drawn_after(&mut h, &[ESU]), (true, 'x'));
    }

    #[test]
    fn an_update_that_never_ends_is_shown_after_the_deadline() {
        let mut h = sync_harness();
        h.state.pane_output(P0, &[BSU, b"x"].concat());
        h.take_dirty(0);
        assert!(!redrawn_after(&mut h, 149));
        assert_eq!(first_cell(&h), ' ');
        assert!(redrawn_after(&mut h, 1));
        assert_eq!(first_cell(&h), 'x');
        h.state.pane_output(P0, b"y");
        assert!(h.take_dirty(0));
        assert_eq!(first_cell(&h), 'x');
    }

    #[test]
    fn the_sync_deadline_is_the_next_deadline() {
        let mut h = sync_harness();
        assert_eq!(h.state.next_deadline(), None);
        let start = h.clock.now();
        h.state.pane_output(P0, &[BSU, b"x"].concat());
        assert_eq!(h.state.next_deadline(), Some(start + SYNC_TIMEOUT));
        h.state.pane_output(P0, ESU);
        assert_eq!(h.state.next_deadline(), None);
    }

    #[test]
    fn a_resize_ends_the_deadline_of_the_update_it_ended() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.state.pane_output(P0, BSU);
        assert!(h.state.next_deadline().is_some());
        h.clock.advance(Duration::from_millis(100));
        h.resize(1, Size::new(60, 20)).unwrap();
        h.settle();
        assert_eq!(h.state.next_deadline(), None);
        h.state.pane_output(P0, &[BSU, b"x"].concat());
        redrawn_after(&mut h, 60);
        assert_eq!(first_cell(&h), ' ', "the new freeze is still held");
        assert_eq!(
            h.state.next_deadline(),
            Some(h.clock.now() + Duration::from_millis(90))
        );
    }

    #[test]
    fn a_second_begin_keeps_the_first_timestamp() {
        let mut h = sync_harness();
        let start = h.clock.now();
        h.state.pane_output(P0, BSU);
        h.clock.advance(Duration::from_millis(100));
        h.state.pane_output(P0, BSU);
        assert_eq!(h.state.next_deadline(), Some(start + SYNC_TIMEOUT));
    }

    #[test]
    fn an_update_closing_on_a_hidden_pane_draws_nothing() {
        let mut h = sync_harness();
        h.new_window(0, false);
        h.take_dirty(0);
        h.state.pane_output(P1, &[BSU, b"x", ESU].concat());
        assert!(!h.take_dirty(0));
        assert_eq!(h.state.next_deadline(), None);
    }

    /// A session whose window is split in two, zoomed on the first pane, so
    /// the second is hidden.
    fn zoomed_sync_harness() -> Harness {
        let mut h = sync_harness();
        assert_eq!(h.split(0, Axis::LeftRight, false), P1);
        h.run(
            human(0),
            Command::ZoomPane {
                window: WindowId(0),
                pane: None,
            },
        )
        .unwrap();
        h.take_dirty(0);
        h
    }

    #[test]
    fn an_update_expiring_on_a_pane_hidden_by_zoom_draws_nothing() {
        let mut h = zoomed_sync_harness();
        h.state.pane_output(P1, BSU);
        assert!(!h.take_dirty(0));
        let held = u64::try_from(SYNC_TIMEOUT.as_millis()).unwrap();
        assert!(!redrawn_after(&mut h, held));
        assert_eq!(h.state.next_deadline(), None);
    }

    #[test]
    fn output_on_a_pane_hidden_by_zoom_draws_nothing() {
        let mut h = zoomed_sync_harness();
        h.state.pane_output(P1, b"x");
        assert!(!h.take_dirty(0));
        h.state.pane_output(P0, b"x");
        assert!(h.take_dirty(0));
    }

    #[test]
    fn output_after_a_released_update_renders_at_once() {
        let mut h = sync_harness();
        h.state.pane_output(P0, BSU);
        h.clock.advance(SYNC_TIMEOUT);
        h.state.expire_syncs();
        h.take_dirty(0);
        assert_eq!(h.state.next_deadline(), None);
        for _ in 0..2 {
            h.state.pane_output(P0, b"z");
            assert!(h.take_dirty(0));
        }
        assert_eq!(h.state.next_deadline(), None);
    }

    #[test]
    fn output_before_a_begin_in_the_same_read_is_drawn() {
        let mut h = sync_harness();
        assert_eq!(drawn_after(&mut h, &[b"x", BSU, b"\ry"]), (true, 'x'));
    }

    #[test]
    fn an_update_ending_and_another_beginning_in_one_read_draws_the_first() {
        let mut h = sync_harness();
        h.state.pane_output(P0, &[BSU, b"a"].concat());
        h.clock.advance(Duration::from_millis(100));
        assert_eq!(
            drawn_after(&mut h, &[ESU, BSU, b"\rb"]),
            (true, 'a'),
            "the finished update is drawn"
        );
        assert!(
            !redrawn_after(&mut h, 60),
            "the new update has its own 150 ms"
        );
        assert_eq!(first_cell(&h), 'a');
    }

    const ONE_SECOND: Duration = Duration::from_secs(1);

    /// Has client 1 double-click `%0`, whose copy then waits.
    fn double_click(h: &mut Harness) {
        h.state.pane_output(P0, b"word");
        let left = Button::Left;
        for kind in [MouseKind::Press(left), MouseKind::Release(left)].repeat(2) {
            let event = MouseEvent {
                kind,
                col: 1,
                row: 0,
                mods: Mods::default(),
            };
            h.state.mouse(ClientId(1), event);
        }
    }

    /// Has an agent ask client 1 the question `id`, in a call that waits a
    /// second for the answer.
    fn ask(h: &mut Harness, id: &str) {
        let asking = Asking {
            actor: agent(1),
            id: id.into(),
            asks: colours(false, false),
            lasts: None,
        };
        let until = h.state.now() + ONE_SECOND;
        let Ok(call) = h.state.ask_question(asking, Some(until)) else {
            panic!("question {id} is over already");
        };
        h.state.pending.hold(Ticket::agent(ClientId(2), 1), call);
        h.state.ask_next_question();
    }

    /// Something that sets a timer.
    type Arm = fn(&mut Harness);

    #[test]
    fn once_a_deadline_is_handled_no_timer_is_still_due() {
        let timers: [(&str, Arm); 12] = [
            ("a held key", |h| h.input(1, b"\x02\x1b")),
            ("a message line", |h| {
                let line = Command::DisplayMessage {
                    client: ClientId(1),
                    text: "hi".into(),
                    overrides: MessageOverrides {
                        kind: Some(MessageType::Line),
                        ..MessageOverrides::default()
                    },
                };
                h.run(human(1), line).unwrap();
            }),
            ("a box", |h| {
                let timed = float("ok?", &[Y], Some(ONE_SECOND));
                h.state.open_float(ClientId(1), timed);
            }),
            ("the pane numbers", |h| {
                let client = ClientId(1);
                h.run(human(1), Command::DisplayPanes { client }).unwrap();
            }),
            ("a held update", |h| h.state.pane_output(P0, BSU)),
            ("a highlight", |h| {
                let mark = Command::HighlightPane {
                    pane: P0,
                    duration_ms: None,
                };
                h.run(human(1), mark).unwrap();
            }),
            ("a window's name", |h| {
                h.state.pane_output(P0, b"x");
                h.state.render_dirty();
            }),
            ("a double click", double_click),
            ("the status bar", |h| h.state.apply_config(config_from(""))),
            ("a wait", |h| drop(h.agent_waiting_on(P0, 2))),
            ("a question no call waits for", |h| ask(h, "a")),
            ("a question held back", |h| {
                ask(h, "a");
                ask(h, "b");
                h.state.end_shown_float(ClientId(1), Ending::Dismissed);
            }),
        ];
        for (timer, arm) in timers {
            let (mut h, _rx) = side_by_side();
            h.state.handle(StateMsg::Deadline);
            assert_eq!(h.state.next_deadline(), None, "{timer}: none before it");
            arm(&mut h);
            for round in 0..3 {
                let Some(wait) = h.state.until_deadline() else {
                    assert_ne!(round, 0, "{timer} sets no timer");
                    break;
                };
                h.clock.advance(wait);
                h.state.handle(StateMsg::Deadline);
                assert!(!h.state.deadline_due(), "{timer}, round {round}");
            }
        }
    }
}
