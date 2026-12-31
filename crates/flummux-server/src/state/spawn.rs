//! Starting a pane's process: the one path every new pane takes. The pane
//! is made at once; its process starts off the state task, and the result
//! comes back through [`State::pane_started`].

use std::error::Error;
use std::path::{Path, PathBuf};

use flummux_protocol::{ClientEnvironment, ServerMessage, Size};

use super::dead::stays;
use super::{Effect, State};
use crate::command::{Actor, Command, CommandError, Outcome};
use crate::model::{
    ClientId, CopyRun, DroppedReplies, Launched, Life, PANE_VAR, Pane, PaneExit, PaneId,
    RecentOutput, SessionId, visible_label,
};
use crate::pty::{PaneHandle, PaneStart, ProcessProbe, SpawnError, SpawnSpec};
use crate::recent::Recent;
use crate::render::PULSE_TICKS;
use crate::screen::new_screen;
use crate::start_dir::StartDir;

/// What a pane added to an existing session runs, and where.
pub(super) struct Launch {
    /// The program and arguments; the default command when `None`.
    pub(super) command: Option<Vec<String>>,
    /// The working directory; the session's when `None`.
    pub(super) cwd: Option<PathBuf>,
}

/// The window name of a pane whose program has no name to go by. A window
/// name is listed and a person may rename it, and a rename refuses an empty
/// name, so none starts out empty.
const UNNAMED_PROGRAM: &str = "unnamed";

/// The name a pane's program goes by: the last path component of `argv0`,
/// or all of it when it has none, with only visible characters kept, or
/// [`UNNAMED_PROGRAM`] when that leaves nothing.
pub(super) fn program_name(argv0: &str) -> String {
    let name = Path::new(argv0)
        .file_name()
        .map_or_else(|| argv0.into(), |name| name.to_string_lossy());
    match visible_label(&name) {
        label if label.is_empty() => UNNAMED_PROGRAM.to_owned(),
        label => label,
    }
}

impl State {
    /// Runs a command that starts a program beside or in `pane`,
    /// `split-window` or `respawn-pane`, which [`Self::execute`] sends here.
    /// Any other command starts nothing and fails as
    /// [`CommandError::PaneNotFound`].
    pub(super) fn execute_launch(
        &mut self,
        actor: &Actor,
        pane: PaneId,
        cmd: Command,
    ) -> Result<Outcome, CommandError> {
        match cmd {
            Command::SplitPane {
                axis,
                command,
                cwd,
                focus,
                ..
            } => self.split_pane(actor, pane, axis, Launch { command, cwd }, focus),
            Command::RespawnPane {
                kill, command, cwd, ..
            } => self.respawn_pane(pane, kill, command, cwd),
            _ => Err(CommandError::PaneNotFound(pane)),
        }
    }

    /// The id the next pane to start will get.
    pub(super) fn next_pane_id(&self) -> PaneId {
        PaneId(self.next_pane)
    }

    /// Makes a pane for `session` at `size`, whose process starts in the
    /// session's working directory unless `launch` names one, with the
    /// variables the session took from a client.
    pub(super) fn spawn_in(
        &mut self,
        actor: &Actor,
        session: SessionId,
        launch: Launch,
        size: Size,
    ) -> Result<Pane, CommandError> {
        let session = self.session(session)?;
        let cwd = StartDir::new(launch.cwd, session.cwd.clone());
        let environment = session.environment.clone();
        self.spawn_pane(actor, launch.command, cwd, size, environment)
    }

    /// Makes a pane that runs `command` (the default command when `None`) in
    /// `cwd` at `size` with the variables of a client in `environment`, owned
    /// by `actor` if it is an agent, and queues the start of its process. The
    /// process starts later, off the state task,
    /// and [`State::pane_started`] has the result; the pane id is used up
    /// now, unless the command is empty.
    pub(super) fn spawn_pane(
        &mut self,
        actor: &Actor,
        command: Option<Vec<String>>,
        cwd: StartDir,
        size: Size,
        environment: Option<ClientEnvironment>,
    ) -> Result<Pane, CommandError> {
        let id = self.next_pane_id();
        let (argv, name) = match command {
            Some(argv) => (argv, None),
            None => (
                self.config.panes.command.clone(),
                self.config.panes.arg0.clone(),
            ),
        };
        let launch = Launched {
            argv,
            arg0: name,
            cwd,
        };
        let spec = self.spawn_spec(id, &launch, environment);
        spec.check()?;
        let program = program_name(&launch.argv[0]);
        self.next_pane += 1;
        let (handle, io) = PaneHandle::starting(size, self.limits.input_backlog);
        let start = PaneStart { pane: id, spec, io };
        self.effects.push(Effect::StartPane(start));
        let owner = match actor {
            Actor::Agent { id, .. } => Some(*id),
            Actor::Human { .. } => None,
        };
        Ok(Pane {
            id,
            owner,
            agent: None,
            handle,
            screen: new_screen(size, self.config.panes.history),
            revision: 0,
            size,
            highlight: owner.map(|_| self.new_mark(PULSE_TICKS)),
            asked: None,
            sync_since: None,
            dropped_replies: DroppedReplies::new(id),
            notified: Recent::default(),
            program,
            life: Life::Live,
            checking: None,
            launch,
            starting: true,
            respawned: false,
            copy: None,
            copy_run: CopyRun::default(),
            last_search: None,
            output: RecentOutput::default(),
        })
    }

    /// What starts `launch` for pane `id`: with the environment every pane
    /// gets, its `TERM`, its `FLUMMUX_PANE` and the variables of a client in
    /// `environment`.
    pub(super) fn spawn_spec(
        &self,
        id: PaneId,
        launch: &Launched,
        environment: Option<ClientEnvironment>,
    ) -> SpawnSpec {
        let mut env = self.pane_env.clone();
        env.push(("TERM".to_owned(), self.config.panes.term.clone()));
        env.push((PANE_VAR.to_owned(), id.to_string()));
        SpawnSpec {
            argv: launch.argv.clone(),
            arg0: launch.arg0.clone(),
            cwd: launch.cwd.clone(),
            home: self.reload.home.clone(),
            env,
            environment,
        }
    }

    /// Handles how `pane`'s start went. A started process gets its probe
    /// installed, unless its pane closed meanwhile: the process then ends
    /// without it, since the pane's handle is already gone. Nor does a pane
    /// kept dead because the process exited first get one: its pid may
    /// already name another process. A start that ran nothing because its
    /// pane had closed needs nothing. A failed start closes the pane as if
    /// its process had exited and tells the clients attached to its session
    /// why; a failed respawn keeps the pane dead instead. Returns whether a
    /// session ended.
    pub(crate) fn pane_started(
        &mut self,
        pane: PaneId,
        result: Result<Box<dyn ProcessProbe>, SpawnError>,
    ) -> bool {
        match result {
            Ok(probe) => {
                let Some(found) = self.pane_mut(pane) else {
                    tracing::debug!(%pane, "pane closed before its process started");
                    return false;
                };
                found.starting = false;
                if found.is_dead() {
                    tracing::debug!(%pane, "pane's process exited before its start was reported");
                    return false;
                }
                found.handle.probe = Some(probe);
                self.answer_start(pane, &Ok(()));
                false
            }
            Err(SpawnError::Closed) => {
                tracing::debug!(%pane, "pane closed before its process was started");
                false
            }
            Err(error) => {
                let why = failure(pane, &error);
                tracing::warn!("{why}");
                self.answer_start(pane, &Err(why.clone()));
                if self.pane(pane).is_some_and(|found| found.respawned) {
                    self.keep_unrespawned(pane, &why);
                    return false;
                }
                self.close_unstarted(pane, &why)
            }
        }
    }

    /// Closes `pane`, whose process could not start, and tells the clients
    /// attached to its session `why`: as a message, or, when it was the
    /// session's last pane, with an error just before they are detached.
    /// Returns whether its session ended.
    fn close_unstarted(&mut self, pane: PaneId, why: &str) -> bool {
        let Some(loc) = self.locate(pane) else {
            return false;
        };
        let clients = self.clients_attached_to(loc.session);
        let last = self.sessions.get(&loc.session).is_some_and(|session| {
            session.windows.len() == 1
                && session
                    .windows
                    .values()
                    .all(|window| window.layout.panes().len() == 1)
        });
        if last {
            for &client in &clients {
                let message = why.to_owned();
                self.send_to(client, ServerMessage::Error { message });
            }
            return self.pane_exited(pane);
        }
        let ended = self.pane_exited(pane);
        self.show_failed_start(clients, why);
        ended
    }

    /// Shows `why` a pane did not start to each of `clients`.
    pub(super) fn show_failed_start(&mut self, clients: Vec<ClientId>, why: &str) {
        for client in clients {
            if let Err(err) = self.display_message(client, why.to_owned()) {
                tracing::debug!(%client, "failed start not shown: {err}");
            }
        }
    }

    /// Closes `pane`, whose process exited as `exit` says, unless
    /// `remain-on-exit` keeps it dead. Every client owed a reply for its
    /// start is answered with success first: the exit can arrive before the
    /// start's result, and only a process that started can exit. A pane
    /// whose process `respawn-pane` hung up, or was about to once it had
    /// checked a directory, neither closes nor stays dead:
    /// its waits end, cut where the output the respawn drops unfed holds
    /// their start, its new process starts, and the reply owed for the
    /// respawn waits for that start. Returns whether its session ended.
    pub(crate) fn process_exited(&mut self, pane: PaneId, exit: PaneExit) -> bool {
        tracing::debug!(%pane, ?exit, "pane's process exited");
        if let Some(launch) = self.respawn_due(pane) {
            self.respawn_exited(pane, launch);
            return false;
        }
        self.answer_start(pane, &Ok(()));
        match stays(self.config.panes.remain, exit) {
            Some(dead) => {
                self.keep_dead(pane, dead);
                false
            }
            None => self.pane_exited(pane),
        }
    }

    /// Takes the queued starts of the panes `wanted` picks, in order,
    /// leaving every other effect queued in order.
    #[cfg(test)]
    pub(super) fn take_starts(&mut self, mut wanted: impl FnMut(PaneId) -> bool) -> Vec<PaneStart> {
        let mut taken = Vec::new();
        for effect in std::mem::take(&mut self.effects) {
            match effect {
                Effect::StartPane(start) if wanted(start.pane) => taken.push(start),
                other => self.effects.push(other),
            }
        }
        taken
    }

    /// Starts every queued pane on this thread, as the event loop would off
    /// the state task, and handles each result. Other effects stay queued.
    /// Returns whether a session ended.
    #[cfg(test)]
    pub(crate) fn start_queued_panes(&mut self) -> bool {
        let spawner = self.spawner();
        let mut ended = false;
        for start in self.take_starts(|_| true) {
            let pane = start.pane;
            ended |= self.pane_started(pane, spawner.spawn(start));
        }
        ended
    }
}

/// What a client is told when `pane`'s process could not start: `error`
/// and each of its causes.
fn failure(pane: PaneId, error: &SpawnError) -> String {
    format!("{pane} did not start: {}", with_causes(error))
}

/// What `error` and each of its causes say.
pub(super) fn with_causes(error: &SpawnError) -> String {
    let causes: Vec<String> = std::iter::successors(Some(error as &dyn Error), |e| (*e).source())
        .map(ToString::to_string)
        .collect();
    causes.join(": ")
}

#[cfg(test)]
mod tests {
    use crate::outbox::OutboxReceiver;
    use flummux_protocol::{DetachReason, ServerMessage};

    use super::super::harness::{
        CWD, Command, Harness, INPUT_BACKLOG, P0, P1, P2, PaneRequest, Policy, SpawnError,
        WindowId, agent, denied_kind, drain, human, new_session, new_window, split, type_into,
    };
    use super::*;
    use crate::command::{Axis, CommandKind, Direction, Outcome};

    #[test]
    fn a_pane_of_the_default_command_starts_a_login_shell() {
        let mut h = Harness::with_session();
        let (_, spec, _) = h.last_spawn();
        assert_eq!(spec.argv, ["/bin/sh"]);
        assert_eq!(spec.arg0.as_deref(), Some("-sh"));
        assert_eq!(h.pane(0).program, "sh", "the name keeps no dash");
        h.split(0, Axis::LeftRight, false);
        assert_eq!(h.last_spawn().1.arg0.as_deref(), Some("-sh"), "a split too");
    }

    #[test]
    fn a_named_command_keeps_its_own_argv0() {
        let mut h = Harness::with_session();
        let named = Command::SplitPane {
            pane: P0,
            axis: Axis::LeftRight,
            command: Some(vec!["/bin/sh".to_owned()]),
            cwd: None,
            focus: false,
        };
        assert!(h.run(human(0), named).is_ok());
        assert_eq!(h.last_spawn().1.arg0, None);
    }

    #[test]
    fn a_default_command_line_is_not_a_login_shell() {
        let mut h = Harness::with_options(|o| o.default_command = "htop".into());
        h.create(None);
        let (_, spec, _) = h.last_spawn();
        assert_eq!(spec.argv, ["/bin/sh", "-c", "htop"]);
        assert_eq!(spec.arg0, None);
    }

    #[test]
    fn new_session_spawns_default_command_with_pane_env() {
        let h = Harness::with_session();
        let spawned = h.spawned.lock().unwrap();
        let (pane, spec, size) = &spawned[0];
        assert_eq!(*pane, PaneId(0));
        assert_eq!(spec.argv, ["/bin/sh"]);
        assert_eq!(spec.cwd, StartDir::Remembered(Some(CWD.into())));
        assert!(spec.env.contains(&("FLUMMUX_PANE".into(), "%0".into())));
        assert!(spec.env.contains(&("FLUMMUX".into(), "sock,1".into())));
        assert_eq!(*size, Size::new(80, 24));
    }

    #[test]
    fn default_terminal_reaches_panes() {
        let mut h = Harness::with_options(|o| o.default_terminal = "tmux-256color".into());
        h.create(None);
        let spawned = h.spawned.lock().unwrap();
        let term: Vec<_> = spawned[0]
            .1
            .env
            .iter()
            .filter(|(k, _)| k == "TERM")
            .collect();
        assert_eq!(term, [&("TERM".to_owned(), "tmux-256color".to_owned())]);
    }

    #[test]
    fn failed_spawn_uses_up_no_ids() {
        let mut h = Harness::safe();
        let Command::NewSession {
            name, cwd, size, ..
        } = new_session(None)
        else {
            unreachable!("new_session builds a NewSession");
        };
        let empty = Command::NewSession {
            name,
            command: Some(Vec::new()),
            cwd,
            size,
        };
        assert!(matches!(
            h.run(agent(1), empty),
            Err(CommandError::Spawn(SpawnError::EmptyCommand))
        ));
        assert!(h.spawned.lock().unwrap().is_empty());
        h.create(None);
        assert_eq!(h.spawned.lock().unwrap()[0].0, PaneId(0));
        let session = h.session(0);
        assert_eq!(session.active, WindowId(0));
    }

    #[test]
    fn agent_created_pane_is_owned_by_agent() {
        let mut h = Harness::safe();
        h.run(agent(7), new_session(None)).unwrap();
        assert!(h.run(agent(7), type_into(0)).is_ok());
        assert!(matches!(
            h.run(agent(8), type_into(0)),
            Err(CommandError::Denied(_))
        ));
    }

    /// Why an agent at its `[agents] pane-limit` is refused a new pane.
    const AT_LIMIT: &str = "agents may not own more panes at once than [agents] pane-limit allows";

    /// A safe harness whose agents may own two panes at once.
    fn limited_to_two() -> Harness {
        let agents = flummux_config::Agents {
            pane_limit: 2,
            ..flummux_config::Agents::default()
        };
        Harness::new(Policy::from_config(&agents).unwrap(), INPUT_BACKLOG)
    }

    /// Asserts agent `n` may not split `%0`, open a window or create a
    /// session, each refused for being at its pane limit.
    fn assert_at_pane_limit(h: &mut Harness, n: u64) {
        for (cmd, kind) in [
            (split(0, Axis::LeftRight, false), CommandKind::SplitPane),
            (new_window(0, false), CommandKind::NewWindow),
            (new_session(Some("x")), CommandKind::NewSession),
        ] {
            let result = h.run(agent(n), cmd);
            assert_eq!(denied_kind(&result), Some(kind));
            assert!(
                matches!(result, Err(CommandError::Denied(d)) if d.reason == AT_LIMIT),
                "{kind}"
            );
        }
    }

    #[test]
    fn an_agent_at_its_pane_limit_creates_nothing_until_it_closes_one() {
        let mut h = limited_to_two();
        h.run(agent(7), new_session(None)).unwrap();
        let second = h.agent_split(7, 0);
        assert_eq!(second, P1);

        assert_at_pane_limit(&mut h, 7);
        assert_eq!(h.spawned.lock().unwrap().len(), 2);

        h.agent_split(8, 0);
        h.split(0, Axis::LeftRight, false);

        let kill = Command::KillPane { pane: P1 };
        h.run(agent(7), kill).unwrap();
        h.agent_split(7, 0);
    }

    #[test]
    fn starting_panes_count_against_an_agents_pane_limit() {
        let mut h = limited_to_two();
        h.holding_starts();
        h.run(agent(7), new_session(None)).unwrap();
        assert_eq!(h.agent_split(7, 0), P1);
        assert_at_pane_limit(&mut h, 7);
        assert_eq!(h.state.effects.len(), 2, "nothing more queued");
        assert!(!h.start(P0));
        assert!(!h.start(P1));
        h.agent_split(8, 0);
    }

    /// A [`Harness::viewing`] whose starts are held, with `%1` split off
    /// `%0` left/right, taking focus when `focus`, and both panes fitted.
    fn viewing_a_held_split(focus: bool) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
        h.holding_starts();
        assert_eq!(h.split(0, Axis::LeftRight, focus), P1);
        h.settle();
        (h, rx)
    }

    #[test]
    fn a_new_pane_is_in_its_window_before_its_process_starts() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        *h.foreground.lock().unwrap() = Some("vim".into());
        h.holding_starts();
        let split = h.run(human(1), split(0, Axis::LeftRight, true));
        assert_eq!(split.ok(), Some(Outcome::PaneCreated { pane: P1 }));
        assert_eq!(h.window_of(0).layout.panes(), [P0, P1]);
        assert_eq!(h.focus_of(0), (P1, Some(P0)));
        assert_eq!(h.state.pane_command(P1), None, "no probe until it starts");
        assert_eq!(h.spawned.lock().unwrap().len(), 1, "nothing started yet");
        assert!(!h.start(P1));
        assert_eq!(h.state.pane_command(P1).as_deref(), Some("vim"));
    }

    #[test]
    fn input_typed_before_the_process_starts_reaches_it_in_order() {
        let (mut h, _rx) = viewing_a_held_split(false);
        for bytes in [b"a", b"b"] {
            let typed = Command::SendInput {
                pane: P1,
                bytes: bytes.to_vec(),
                typed: true,
            };
            assert_eq!(
                h.run(human(1), typed).ok(),
                Some(Outcome::InputSent { output_at: Some(0) })
            );
        }
        assert!(!h.start(P1));
        assert_eq!(h.typed(1), [b"a".to_vec(), b"b".to_vec()]);
    }

    #[test]
    fn a_resize_while_starting_is_the_size_the_process_starts_at() {
        let (mut h, _rx) = viewing_a_held_split(false);
        h.resize(1, Size::new(60, 24)).unwrap();
        h.settle();
        assert!(!h.start(P1));
        assert_eq!(h.last_spawn().2, Size::new(29, 24));
        assert_eq!(
            h.requests(1),
            [] as [PaneRequest; 0],
            "started at it, not resized to it"
        );
    }

    #[test]
    fn commands_aimed_at_a_starting_pane_act_on_it() {
        let (mut h, _rx) = viewing_a_held_split(true);
        let resize = Command::ResizePane {
            pane: P1,
            direction: Direction::Left,
            cells: 2,
        };
        assert_eq!(h.run(human(1), resize).ok(), Some(Outcome::PaneResized));
        h.human_selects(0);
        h.human_selects(1);
        assert_eq!(h.split(1, Axis::TopBottom, false), P2);
        let broken = h.run(
            human(1),
            Command::BreakPane {
                pane: P1,
                to: None,
                focus: false,
            },
        );
        assert!(
            matches!(broken, Ok(Outcome::PaneBroken { .. })),
            "{broken:?}"
        );
        assert!(!h.start(P1));
        assert!(!h.start(P2));
        assert_eq!(h.window_of(1).layout.panes(), [P1]);
        assert_ne!(h.window_of(1).id, WindowId(0));
        assert_eq!(h.window_of(2).id, WindowId(0));
        assert_eq!(h.window_of(2).layout.panes(), [P0, P2]);
        let started: Vec<PaneId> = h.spawned.lock().unwrap().iter().map(|s| s.0).collect();
        assert_eq!(started, [P0, P1, P2]);
    }

    #[test]
    fn a_starting_pane_that_is_killed_stays_gone() {
        let (mut h, _rx) = viewing_a_held_split(false);
        let killed = h.run(human(1), Command::KillPane { pane: P1 });
        assert_eq!(killed.ok(), Some(Outcome::PaneKilled));
        assert_eq!(h.window_of(0).layout.panes(), [P0]);
        assert!(!h.start(P1));
        assert!(h.state.locate(P1).is_none());
        assert_eq!(h.window_of(0).layout.panes(), [P0]);
    }

    #[test]
    fn a_start_for_a_pane_that_exited_first_is_dropped() {
        let (mut h, _rx) = viewing_a_held_split(false);
        assert!(!h.state.process_exited(P1, PaneExit::Status(0)));
        assert!(!h.start(P1));
        assert!(h.state.locate(P1).is_none());
    }

    #[test]
    fn output_that_arrives_before_the_start_result_is_fed() {
        let (mut h, _rx) = viewing_a_held_split(false);
        h.state.pane_output(P1, b"hi");
        assert_eq!(h.row0(1), "hi");
    }

    #[test]
    fn a_failed_start_closes_the_pane_and_tells_the_sessions_clients() {
        let (mut h, _rx) = viewing_a_held_split(true);
        let _unattached = h.client(2, 80, 24);
        assert!(!h.fail(P1));
        assert_eq!(h.window_of(0).layout.panes(), [P0]);
        assert_eq!(h.focus_of(0), (P0, None));
        h.settle();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 24))]);
        let shown = h.shown(1).unwrap_or_default();
        assert!(
            shown.starts_with("%1 did not start: cannot start the pane's process"),
            "{shown}"
        );
        assert_eq!(h.shown(2), None);
        assert_eq!(
            h.split(0, Axis::LeftRight, false),
            P2,
            "the failed start used its id"
        );
    }

    #[test]
    fn a_failed_first_pane_closes_its_window() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.holding_starts();
        assert_eq!(h.new_window(0, true), (WindowId(1), P1));
        assert_eq!(h.session(0).active, WindowId(1));
        assert!(!h.fail(P1));
        assert_eq!(h.session(0).windows.len(), 1);
        assert_eq!(h.session(0).active, WindowId(0));
    }

    #[test]
    fn a_failed_first_pane_ends_its_session_and_says_why_first() {
        let mut h = Harness::safe();
        let mut rx = h.client(1, 80, 24);
        h.holding_starts();
        h.create(Some("b"));
        h.attach(1, Some("b")).unwrap();
        assert!(h.fail(P0));
        let told = drain(&mut rx);
        let [.., ServerMessage::Error { message: why }, last] = &told[..] else {
            panic!("an error, then the detach: {told:?}");
        };
        assert!(why.starts_with("%0 did not start: "), "{why}");
        let exited = DetachReason::SessionExited;
        assert_eq!(*last, ServerMessage::Detached { reason: exited });
        assert_eq!(h.shown(1), None);
        assert!(h.state.sessions.is_empty());
        h.create(Some("b"));
    }
}
