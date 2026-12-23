//! When each session was last used, which `session_activity` shows.

use super::State;
use crate::model::SessionId;

impl State {
    /// Records that `session` is used now. A session that is gone is
    /// ignored.
    pub(in crate::state) fn mark_active(&mut self, session: SessionId) {
        let now = self.clock.unix_seconds();
        if let Some(session) = self.sessions.get_mut(&session) {
            session.activity = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::harness::{Harness, agent, new_session};
    use crate::clock::MANUAL_START;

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
}
