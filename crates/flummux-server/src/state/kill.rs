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

    /// Stops the server: the state is marked stopping, every attached client
    /// is told it is exiting, every session is removed, which hangs up its
    /// panes' processes, and every reply still pending is answered.
    ///
    /// The order matters. The state is marked first, so a pending reply
    /// ended below can tell its pane closed because the server is stopping,
    /// and a confirmation prompt that removing a session closes answers
    /// `server exited`. Clients are told next, because removing a session
    /// forgets who was attached to it. Pending replies are ended after the
    /// sessions have gone. One waiting on a pane that has closed ends as a
    /// closed pane ends it: a start is told its pane was closed before its
    /// process started, and a wait that the server exited. Every other ends
    /// with `server exited`.
    pub(crate) fn stop_server(&mut self) {
        self.stopping = true;
        self.notify_shutdown();
        let sessions: Vec<SessionId> = self.sessions.keys().copied().collect();
        for session in sessions {
            self.remove_session(session);
        }
        self.abandon_reload();
        self.settle_closed_panes();
        self.settle_stopping();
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

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, Policy, WindowId, agent, assert_session_ended,
        denied_kind, drain, human, new_session,
    };
    use crate::command::{CommandKind, Outcome, Requester};
    use crate::model::{ClientId, SessionId};

    const EXITED: ServerMessage = ServerMessage::Detached {
        reason: DetachReason::SessionExited,
    };

    fn kill_session(session: SessionId) -> Command {
        Command::KillSession { session }
    }

    fn kill_window(window: WindowId) -> Command {
        Command::KillWindow { window }
    }

    #[test]
    fn kill_session_ends_it_and_detaches_its_clients_with_session_exited() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        h.create(Some("b"));
        let killed = h.run(human(1), kill_session(SessionId(0)));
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
        let killed = h.run(human(1), kill_window(window));
        assert_eq!(killed.ok(), Some(Outcome::WindowKilled));
        let session = h.session(0);
        assert_eq!((session.active, session.last_window), (WindowId(0), None));
        assert_eq!(session.windows.len(), 1);
        assert!(!drain(&mut rx).contains(&EXITED));

        let killed = h.run(human(1), kill_window(WindowId(0)));
        assert_eq!(killed.ok(), Some(Outcome::WindowKilled));
        assert_session_ended(&h, &mut rx);
    }

    #[test]
    fn kills_of_what_does_not_exist_read_like_tmux() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let mut error = |cmd: Command| h.run(human(1), cmd).unwrap_err().to_string();
        assert_eq!(error(kill_session(SessionId(9))), "can't find session: $9");
        assert_eq!(error(kill_window(WindowId(9))), "can't find window: @9");
        assert_eq!(h.session(0).windows.len(), 1);
    }

    #[test]
    fn killing_a_session_answers_a_start_still_owed_inside_it() {
        let (mut h, _rx, mut cli) = Harness::owing_a_start();
        h.run(human(1), kill_session(SessionId(0))).unwrap();
        assert_eq!(
            drain(&mut cli),
            [ServerMessage::CommandResult {
                error: Some("%1 was closed before its process started".into()),
                output: String::new(),
            }]
        );
        assert!(h.state.pending.is_empty());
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

    /// A command aimed at a session and a window, and what it has done to
    /// them once it has run.
    struct Case {
        make: fn(SessionId, WindowId) -> Command,
        done: fn(&Harness, SessionId, WindowId) -> bool,
    }

    const CASES: [Case; 5] = [
        Case {
            make: |session, _| Command::RenameSession {
                session,
                name: "c".into(),
            },
            done: |h, session, _| h.state.sessions[&session].name == "c",
        },
        Case {
            make: |_, window| Command::RenameWindow {
                window,
                name: "w".into(),
            },
            done: |h, session, window| h.state.sessions[&session].windows[&window].name == "w",
        },
        Case {
            make: |session, _| Command::SetOption {
                session,
                name: "@x".into(),
                value: Some("1".into()),
            },
            done: |h, session, _| {
                h.state.sessions[&session]
                    .options
                    .user()
                    .get("x")
                    .is_some_and(|value| value == "1")
            },
        },
        Case {
            make: |session, _| kill_session(session),
            done: |h, session, _| !h.state.sessions.contains_key(&session),
        },
        Case {
            make: |_, window| kill_window(window),
            done: |h, session, _| !h.state.sessions.contains_key(&session),
        },
    ];

    #[test]
    fn agents_kill_rename_and_set_options_only_where_they_created_every_pane() {
        let (persons, agents) = ((SessionId(0), WindowId(0)), (SessionId(1), WindowId(1)));
        for Case { make, done } in CASES {
            let mut h = an_agents_session_beside_a_persons();
            let kind = make(persons.0, persons.1).kind();
            for (session, window) in [persons, (SessionId(9), WindowId(9))] {
                let denied = h.run(agent(7), make(session, window));
                assert_eq!(denied_kind(&denied), Some(kind), "{session} {window}");
            }
            let stolen = h.run(agent(8), make(agents.0, agents.1));
            assert_eq!(denied_kind(&stolen), Some(kind));
            assert_eq!(h.state.sessions.len(), 2, "{kind}: nothing was killed");
            assert!(!done(&h, agents.0, agents.1), "{kind}: nothing was done");

            let own = h.run(agent(7), make(agents.0, agents.1));
            assert!(own.is_ok(), "{kind}: {own:?}");
            assert!(done(&h, agents.0, agents.1), "{kind}: done to its own");

            let mut h = an_agents_session_beside_a_persons();
            h.state.config.policy = Policy::with_dangerous([kind], InputMode::OwnPanes);
            let listed = h.run(agent(7), make(persons.0, persons.1));
            assert!(listed.is_ok(), "{kind}: {listed:?}");
            assert!(
                done(&h, persons.0, persons.1),
                "{kind}: done to the person's"
            );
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
        let (mut h, mut viewer, mut starter) = Harness::owing_a_start();
        let mut reloader = h.client(3, 80, 24);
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
