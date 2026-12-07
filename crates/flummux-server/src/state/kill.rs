//! Closing sessions and windows on request, through the paths their last
//! pane's exit takes, and stopping the server.

use super::{PaneLoc, State};
use crate::command::{CommandError, Outcome};
use crate::model::{SessionId, WindowId};

impl State {
    /// Closes `session`: its panes are dropped, which hangs up their
    /// processes, and its clients are detached as when its last pane exits.
    pub(super) fn kill_session(&mut self, session: SessionId) -> Result<Outcome, CommandError> {
        self.session(session)?;
        self.end_session(session);
        Ok(Outcome::SessionKilled)
    }

    /// Closes `window` as when its last pane exits: its panes are dropped,
    /// which hangs up their processes, another window becomes active if it
    /// was, and its session ends if it was the last.
    pub(super) fn kill_window(&mut self, window: WindowId) -> Result<Outcome, CommandError> {
        let (session, _) = self.window_by_id_mut(window)?;
        self.remove_window(PaneLoc { session, window });
        Ok(Outcome::WindowKilled)
    }

    /// Stops the server as a SIGTERM does, through [`State::stop_server`].
    pub(super) fn kill_server(&mut self) -> Outcome {
        self.stop_server();
        Outcome::ServerKilled
    }

    /// Stops the server: every attached client is told it is exiting, every
    /// session is removed, which hangs up its panes' processes, every reply
    /// still owed is answered, and the state is marked stopping.
    ///
    /// The order matters. Clients are told first, because removing a
    /// session forgets who was attached to it. Owed starts are answered
    /// after the sessions have gone, because a start is answered once its
    /// pane no longer exists.
    pub(crate) fn stop_server(&mut self) {
        self.notify_shutdown();
        let sessions: Vec<SessionId> = self.sessions.keys().copied().collect();
        for session in sessions {
            self.remove_session(session);
        }
        self.abandon_reload();
        self.answer_closed_starts();
        self.stopping = true;
    }

    /// Whether [`State::stop_server`] has run: the event loop stops once the
    /// message that ran it has been handled.
    pub(crate) fn is_stopping(&self) -> bool {
        self.stopping
    }
}

#[cfg(test)]
mod tests {
    use flummux_config::InputMode;
    use flummux_protocol::{DetachReason, ServerMessage};

    use super::super::StartReply;
    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, Policy, WindowId, agent, assert_session_ended,
        denied_kind, drain, human, new_session,
    };
    use crate::command::{Axis, CommandKind, Outcome, Requester};
    use crate::model::{ClientId, SessionId};

    const EXITED: ServerMessage = ServerMessage::Detached {
        reason: DetachReason::SessionExited,
    };

    fn kill_session(session: SessionId, _: WindowId) -> Command {
        Command::KillSession { session }
    }

    fn kill_window(_: SessionId, window: WindowId) -> Command {
        Command::KillWindow { window }
    }

    fn rename_session(session: SessionId, _: WindowId) -> Command {
        Command::RenameSession {
            session,
            name: "c".into(),
        }
    }

    fn rename_window(_: SessionId, window: WindowId) -> Command {
        Command::RenameWindow {
            window,
            name: "w".into(),
        }
    }

    #[test]
    fn kill_session_ends_it_and_detaches_its_clients_with_session_exited() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        h.create(Some("b"));
        let killed = h.run(human(1), kill_session(SessionId(0), WindowId(0)));
        assert_eq!(killed.ok(), Some(Outcome::SessionKilled));
        assert!(drain(&mut rx).contains(&EXITED));
        assert!(h.state.locate(P0).is_none());
        assert!(h.state.sessions.contains_key(&SessionId(1)));
    }

    #[test]
    fn kill_window_falls_back_like_an_exit_and_its_last_window_ends_the_session() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        let (window, _) = h.new_window(0, true);
        assert_eq!(h.session(0).last_window, Some(WindowId(0)));
        let killed = h.run(human(1), kill_window(SessionId(0), window));
        assert_eq!(killed.ok(), Some(Outcome::WindowKilled));
        let session = h.session(0);
        assert_eq!((session.active, session.last_window), (WindowId(0), None));
        assert_eq!(session.windows.len(), 1);
        assert!(!drain(&mut rx).contains(&EXITED));

        let killed = h.run(human(1), kill_window(SessionId(0), WindowId(0)));
        assert_eq!(killed.ok(), Some(Outcome::WindowKilled));
        assert_session_ended(&h, &mut rx);
    }

    #[test]
    fn kills_of_what_does_not_exist_read_like_tmux() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let mut error = |cmd: Command| h.run(human(1), cmd).unwrap_err().to_string();
        let missing = (SessionId(9), WindowId(9));
        assert_eq!(
            error(kill_session(missing.0, missing.1)),
            "can't find session: $9"
        );
        assert_eq!(
            error(kill_window(missing.0, missing.1)),
            "can't find window: @9"
        );
        assert_eq!(h.session(0).windows.len(), 1);
    }

    #[test]
    fn killing_a_session_answers_a_start_still_owed_inside_it() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let mut cli = h.client(2, 80, 24);
        h.holding_starts();
        assert_eq!(h.split(0, Axis::LeftRight, false), P1);
        h.state
            .owe_start_reply(P1, ClientId(2), StartReply::CommandResult);
        h.run(human(1), kill_session(SessionId(0), WindowId(0)))
            .unwrap();
        assert_eq!(
            drain(&mut cli),
            [ServerMessage::CommandResult {
                error: Some("%1 was closed before its process started".into()),
                output: String::new(),
            }]
        );
        assert!(h.state.owed_replies.is_empty());
        assert!(!h.start(P1));
        assert_eq!(drain(&mut cli), []);
        assert!(h.state.locate(P1).is_none());
    }

    /// Client 1 viewing the person's `$0`, whose `@0` holds the person's `%0`
    /// and agent 7's `%1`, and agent 7's own session `$1`, whose `@1` holds
    /// its `%2`.
    fn an_agents_session_beside_a_persons() -> Harness {
        let (mut h, _rx) = Harness::viewing_agent_split();
        let created = h.run(agent(7), new_session(Some("b")));
        assert!(matches!(
            created,
            Ok(Outcome::SessionCreated {
                session: SessionId(1),
                ..
            })
        ));
        assert_eq!(h.session(1).active, WindowId(1));
        h
    }

    #[test]
    fn agents_kill_and_rename_only_what_they_created_every_pane_of() {
        let commands: [fn(SessionId, WindowId) -> Command; 4] =
            [rename_session, rename_window, kill_session, kill_window];
        let (persons, agents) = ((SessionId(0), WindowId(0)), (SessionId(1), WindowId(1)));
        for make in commands {
            let mut h = an_agents_session_beside_a_persons();
            let kind = make(persons.0, persons.1).kind();
            for (session, window) in [persons, (SessionId(9), WindowId(9))] {
                let denied = h.run(agent(7), make(session, window));
                assert_eq!(denied_kind(&denied), Some(kind), "{session} {window}");
            }
            let stolen = h.run(agent(8), make(agents.0, agents.1));
            assert_eq!(denied_kind(&stolen), Some(kind));
            assert_eq!(h.state.sessions.len(), 2, "{kind}: nothing was killed");

            let own = h.run(agent(7), make(agents.0, agents.1));
            assert!(own.is_ok(), "{kind}: {own:?}");

            let mut h = an_agents_session_beside_a_persons();
            h.state.config.policy = Policy::with_dangerous([kind], InputMode::OwnPanes);
            let listed = h.run(agent(7), make(persons.0, persons.1));
            assert!(listed.is_ok(), "{kind}: {listed:?}");
        }
    }

    /// What a command line is told when its reply was settled by a stop.
    fn result(error: &str) -> ServerMessage {
        ServerMessage::CommandResult {
            error: Some(error.into()),
            output: String::new(),
        }
    }

    #[test]
    fn kill_server_detaches_everyone_and_answers_every_owed_reply() {
        let (mut h, mut viewer) = Harness::viewing(INPUT_BACKLOG);
        let (mut starter, mut reloader) = (h.client(2, 80, 24), h.client(3, 80, 24));
        h.holding_starts();
        assert_eq!(h.split(0, Axis::LeftRight, false), P1);
        h.state
            .owe_start_reply(P1, ClientId(2), StartReply::CommandResult);
        let reload = Command::SourceFile {
            path: Some("/x.toml".into()),
            requester: Some(Requester::Cli(ClientId(3))),
        };
        h.run(human(3), reload).unwrap();

        let killed = h.run(human(2), Command::KillServer);
        assert_eq!(killed.ok(), Some(Outcome::ServerKilled));
        let exiting = ServerMessage::Detached {
            reason: DetachReason::ServerExiting,
        };
        assert!(drain(&mut viewer).contains(&exiting));
        assert_eq!(
            drain(&mut starter),
            [result("%1 was closed before its process started")]
        );
        assert_eq!(drain(&mut reloader), [result("server exited")]);
        assert!(h.state.locate(P0).is_none());
        assert!(h.state.locate(P1).is_none());
        assert!(h.state.is_stopping());
    }

    #[test]
    fn agent_kill_server_is_denied_unless_listed() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let denied = h.run(agent(7), Command::KillServer);
        assert_eq!(denied_kind(&denied), Some(CommandKind::KillServer));
        assert!(!h.state.is_stopping());
        h.state.config.policy =
            Policy::with_dangerous([CommandKind::KillServer], InputMode::OwnPanes);
        let listed = h.run(agent(7), Command::KillServer);
        assert_eq!(listed.ok(), Some(Outcome::ServerKilled));
        assert!(h.state.is_stopping());
    }
}
