//! The variables that sessions take from the clients that create them or attach
//! to them.

use flummux_protocol::ClientEnvironment;

use super::State;
use crate::command::Actor;
use crate::model::{ClientId, SessionId};

impl State {
    /// Records the variables that a client gives the sessions it creates or
    /// attaches to. Like [`State::set_erase`], this is a fact about the
    /// sender, so it is no command.
    pub(crate) fn set_environment(&mut self, client: ClientId, environment: ClientEnvironment) {
        if let Some(entry) = self.clients.get_mut(&client) {
            entry.environment = Some(environment);
        }
    }

    /// The variables that a session `actor` creates starts with: those its
    /// client has sent, or `None` for a client that has sent none and for an
    /// agent.
    pub(super) fn environment_for(&self, actor: &Actor) -> Option<ClientEnvironment> {
        match actor {
            Actor::Human { client } => self.clients.get(client)?.environment.clone(),
            Actor::Agent { .. } => None,
        }
    }

    /// Gives `session` the variables of `client`, which attaches to it. The
    /// session keeps those it has if the client has sent none.
    pub(super) fn update_environment(&mut self, session: SessionId, client: ClientId) {
        if let Some(environment) = self.environment_for(&Actor::Human { client })
            && let Some(session) = self.sessions.get_mut(&session)
        {
            session.environment = Some(environment);
        }
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::ClientEnvironment;

    use super::super::harness::{
        Harness, P0, agent, human, new_session, new_window, respawn_restarted,
    };
    use crate::model::ClientId;
    use crate::testing::agent_socket;

    /// What the next pane of session `$session` starts with. It is asked for
    /// by a client that sent no environment.
    fn next_pane(h: &mut Harness, session: u32) -> Option<ClientEnvironment> {
        h.run(human(0), new_window(session, false)).unwrap();
        h.last_spawn().1.environment
    }

    /// Attaches client `n`, whose SSH agent listens at `socket`, to `session`.
    fn attach_from(h: &mut Harness, n: u64, socket: &str, session: &str) {
        h.state.set_environment(ClientId(n), agent_socket(socket));
        h.attach(n, Some(session)).unwrap();
    }

    #[test]
    fn a_session_takes_the_environment_of_the_client_that_creates_it() {
        let mut h = Harness::safe();
        let _rx = h.client(1, 80, 24);
        h.state.set_environment(ClientId(1), agent_socket("/one"));
        h.run(human(1), new_session(None)).unwrap();
        assert_eq!(h.last_spawn().1.environment, Some(agent_socket("/one")));
        assert_eq!(next_pane(&mut h, 0), Some(agent_socket("/one")));
    }

    #[test]
    fn the_client_that_attached_last_decides() {
        let (mut h, _rxs) = Harness::two_clients_and_a();
        attach_from(&mut h, 1, "/one", "a");
        attach_from(&mut h, 2, "/two", "a");
        assert_eq!(next_pane(&mut h, 0), Some(agent_socket("/two")));
        h.detach(2);
        assert_eq!(next_pane(&mut h, 0), Some(agent_socket("/two")));
        h.attach(1, Some("a")).unwrap();
        assert_eq!(
            next_pane(&mut h, 0),
            Some(agent_socket("/one")),
            "it attached again to the session it shows"
        );
    }

    #[test]
    fn another_session_keeps_its_own() {
        let (mut h, _rx) = Harness::client_and_a_and_b();
        attach_from(&mut h, 1, "/one", "a");
        attach_from(&mut h, 1, "/two", "b");
        assert_eq!(next_pane(&mut h, 0), Some(agent_socket("/one")));
        assert_eq!(next_pane(&mut h, 1), Some(agent_socket("/two")));
    }

    #[test]
    fn a_respawn_takes_the_sessions_latest_environment() {
        let (mut h, _rxs) = Harness::two_clients_and_a();
        assert_eq!(h.last_spawn().1.environment, None);
        attach_from(&mut h, 1, "/one", "a");
        respawn_restarted(&mut h, P0);
        let (pane, spec, _) = h.last_spawn();
        assert_eq!(pane, P0);
        assert_eq!(spec.environment, Some(agent_socket("/one")));
    }

    #[test]
    fn an_agents_session_has_none_until_a_person_attaches() {
        let mut h = Harness::safe();
        let _rx = h.client(1, 80, 24);
        h.run(agent(7), new_session(None)).unwrap();
        assert_eq!(next_pane(&mut h, 0), None);
        attach_from(&mut h, 1, "/one", "$0");
        assert_eq!(next_pane(&mut h, 0), Some(agent_socket("/one")));
    }
}
