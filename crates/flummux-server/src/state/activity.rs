//! When each session was last used, which `session_activity` shows.

use super::State;
use crate::keys::{InputAction, Taker};
use crate::model::{ClientId, SessionId};

impl State {
    /// Records that `session` is used now. A session that is gone is
    /// ignored.
    pub(in crate::state) fn mark_active(&mut self, session: SessionId) {
        let now = self.clock.unix_seconds();
        if let Some(session) = self.sessions.get_mut(&session) {
            session.activity = now;
        }
    }

    /// Records what `client`'s input decoded to, before any of it is acted
    /// on: `actions`, with `used` when it was a use of the client. A use makes
    /// the client the one used most recently, whatever takes the input.
    ///
    /// The session it is attached to, if any, is used by all that is decoded:
    /// by a focus report and pointer motion, which are no use of the client,
    /// and by the prefix and a swallowed key, which decode to no action. While
    /// `taker`, which takes the input, asks the person something
    /// ([`Taker::asks`]), only the mouse uses the session.
    pub(in crate::state) fn note_input(
        &mut self,
        client: ClientId,
        taker: Taker,
        used: bool,
        actions: &[InputAction],
    ) {
        if used {
            self.mark_used(client);
        }
        let counts = if taker.asks() {
            actions
                .iter()
                .any(|action| matches!(action, InputAction::Mouse(_)))
        } else {
            used || !actions.is_empty()
        };
        let attached = self.clients.get(&client).and_then(|entry| entry.attached);
        if let Some(session) = attached.filter(|_| counts) {
            self.mark_active(session);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_protocol::Size;

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, agent, human, new_session, type_into,
    };
    use crate::clock::MANUAL_START;
    use crate::floating::tests::{Y, float};
    use crate::model::{ClientId, SessionId};
    use crate::outbox::OutboxReceiver;
    use crate::testing::config_from;

    /// How many seconds after the clock's start session `$n` was last used.
    fn used_at(h: &Harness, n: u32) -> u64 {
        h.session(n).activity - MANUAL_START
    }

    /// Moves the clock on by a minute.
    fn a_minute_later(h: &Harness) {
        h.clock.advance(Duration::from_secs(60));
    }

    #[test]
    fn a_session_nobody_used_keeps_its_creation_time() {
        let mut h = Harness::safe();
        h.create(Some("a"));
        a_minute_later(&h);
        h.run(agent(7), new_session(Some("b"))).unwrap();
        a_minute_later(&h);
        assert_eq!([used_at(&h, 0), used_at(&h, 1)], [0, 60]);
    }

    #[test]
    fn attaching_and_moving_to_a_session_use_it_and_leaving_does_not() {
        let (mut h, _rx) = Harness::client_and_a_and_b();
        a_minute_later(&h);
        h.attach(1, Some("a")).unwrap();
        assert_eq!([used_at(&h, 0), used_at(&h, 1)], [60, 0]);
        a_minute_later(&h);
        h.attach(1, Some("b")).unwrap();
        assert_eq!([used_at(&h, 0), used_at(&h, 1)], [60, 120]);
        a_minute_later(&h);
        h.detach(1);
        assert_eq!([used_at(&h, 0), used_at(&h, 1)], [60, 120]);
    }

    /// Client 1 viewing session `a` (`$0`) beside `b` (`$1`), with the mouse and
    /// focus reports on and `C-b b` moving the client to `b`.
    fn viewing_a() -> (Harness, OutboxReceiver) {
        let config = config_from(
            "[options]\nmouse = true\nfocus-events = true\n[bindings]\nb = \"switch-client -t b\"\n",
        );
        let (mut h, rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
        h.create(Some("b"));
        (h, rx)
    }

    #[test]
    fn whatever_a_client_sends_uses_the_session_it_shows() {
        for (name, read) in [
            ("a key", &b"x"[..]),
            ("the prefix", b"\x02"),
            ("an unbound key", b"\x02\x07"),
            ("a paste", b"\x1b[200~hi\x1b[201~"),
            ("a button press", b"\x1b[<0;5;5M"),
            ("a button release", b"\x1b[<0;5;5m"),
            ("a wheel turn", b"\x1b[<64;5;5M"),
            ("pointer motion", b"\x1b[<35;5;5M"),
            ("focus lost", b"\x1b[O"),
            ("focus gained", b"\x1b[I"),
        ] {
            let (mut h, _rx) = viewing_a();
            a_minute_later(&h);
            h.input(1, read);
            assert_eq!([used_at(&h, 0), used_at(&h, 1)], [60, 0], "{name}");
        }
    }

    #[test]
    fn a_key_a_tree_takes_uses_the_session() {
        let (mut h, _rx) = viewing_a();
        h.input(1, b"\x02s");
        a_minute_later(&h);
        h.input(1, b"j");
        assert_eq!(used_at(&h, 0), 60);
    }

    #[test]
    fn a_key_that_moves_the_client_uses_both_sessions() {
        let (mut h, _rx) = viewing_a();
        a_minute_later(&h);
        h.input(1, b"\x02b");
        assert_eq!([used_at(&h, 0), used_at(&h, 1)], [60, 60]);
        a_minute_later(&h);
        h.input(1, b"x");
        assert_eq!([used_at(&h, 0), used_at(&h, 1)], [60, 120]);
    }

    #[test]
    fn a_held_escape_uses_the_session_once_it_is_a_key() {
        let (mut h, _rx) = viewing_a();
        a_minute_later(&h);
        h.input(1, b"\x1b");
        assert_eq!(used_at(&h, 0), 0, "it may start a longer key");
        a_minute_later(&h);
        h.state.act_on_due_keys();
        assert_eq!(used_at(&h, 0), 120);
    }

    #[test]
    fn work_in_a_session_without_its_clients_input_is_no_use() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        a_minute_later(&h);
        h.state.pane_output(P0, b"output\r\n");
        h.run(human(0), type_into(0)).unwrap();
        h.run(agent(7), type_into(1)).unwrap();
        h.new_window(0, true);
        let renamed = Command::RenameSession {
            session: SessionId(0),
            name: "c".into(),
        };
        h.run(human(0), renamed).unwrap();
        h.resize(1, Size::new(60, 20)).unwrap();
        h.run(human(0), Command::ListSessions).unwrap();
        assert_eq!(used_at(&h, 0), 0);
    }

    #[test]
    fn input_after_a_detach_uses_nothing() {
        let (mut h, _rx) = viewing_a();
        h.detach(1);
        a_minute_later(&h);
        h.input(1, b"x");
        assert_eq!([used_at(&h, 0), used_at(&h, 1)], [0, 0]);
    }

    /// Reloads the configuration as it is, which hands on what decoders hold.
    fn reload(h: &mut Harness) {
        let config = h.state.config.clone();
        h.state.apply_config(config);
    }

    /// Leaves client 1's screen as it is.
    fn nothing(_: &mut Harness) {}

    /// Opens the rename prompt from its key.
    fn a_prompt(h: &mut Harness) {
        h.input(1, b"\x02,");
    }

    /// Shows client 1 a box that `y` answers, as a confirmation does.
    fn a_confirmation(h: &mut Harness) {
        h.state.open_float(ClientId(1), float("q", &[Y], None));
    }

    /// Shows client 1 the pane numbers.
    fn pane_numbers(h: &mut Harness) {
        h.input(1, b"\x02q");
    }

    /// How long after its start `$0` was last used, when `open` puts something on
    /// client 1's screen and the client sends `read` a minute later.
    fn used_by(open: fn(&mut Harness), read: &[u8]) -> u64 {
        let (mut h, _rx) = viewing_a();
        open(&mut h);
        a_minute_later(&h);
        h.input(1, read);
        used_at(&h, 0)
    }

    #[test]
    fn what_is_typed_into_a_prompt_or_a_confirmation_is_no_use() {
        for open in [a_prompt, a_confirmation] {
            for read in [
                &b"z"[..],
                b"y",
                b"\r",
                b"\x02c",
                b"\x1b[200~hi\x1b[201~",
                b"\x1b[O",
                b"\x1b[I",
            ] {
                assert_eq!(used_by(open, read), 0, "{read:?}");
            }
        }
    }

    #[test]
    fn the_mouse_and_the_keys_after_the_answer_use_the_session_under_a_prompt() {
        for read in [
            &b"\x1b[<0;2;2M"[..],
            b"\x1b[<64;2;2M",
            b"\x1b[<35;5;5M",
            b"\rx",
        ] {
            assert_eq!(used_by(a_prompt, read), 60, "{read:?}");
        }
    }

    #[test]
    fn a_key_that_takes_down_the_pane_numbers_uses_the_session() {
        assert_eq!(used_by(pane_numbers, b"x"), 60);
    }

    #[test]
    fn a_held_escape_a_reload_hands_on_uses_the_session_unless_a_prompt_takes_it() {
        for (open, used) in [(nothing as fn(&mut Harness), 60), (a_prompt, 0)] {
            let (mut h, _rx) = viewing_a();
            open(&mut h);
            h.input(1, b"\x1b");
            a_minute_later(&h);
            reload(&mut h);
            assert_eq!(used_at(&h, 0), used);
        }
    }
}
