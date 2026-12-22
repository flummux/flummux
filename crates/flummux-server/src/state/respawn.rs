//! `respawn-pane`: a new process in a pane whose process exited, or, with
//! `kill`, in one whose process runs, once that process has gone. The check
//! of a directory named for the latter is in `respawn_check`.

use std::path::{Path, PathBuf};

use flummux_config::RemainOnExit;

use super::spawn::program_name;
use super::{Effect, State};
use crate::bindings::Binding;
use crate::command::{Command, CommandError, Outcome};
use crate::model::{ClientId, Dead, Focus, Grab, Launched, Life, PaneExit, PaneId};
use crate::pty::{PaneHandle, PaneStart, SpawnError};
use crate::start_dir::StartDir;

impl State {
    /// Starts a new process in `pane`: `command` in `cwd`, each the pane's
    /// last when `None`; the pane's last command runs with the argv[0] it had, a
    /// given one with its own. A pane kept dead gets it at once, ending
    /// first, as [`State::respawn_exited`] does, the waits of one still
    /// feeding its old process's last read (see [`State::keep_dead`]). A
    /// pane whose process runs gets it only with `kill`: its process is then
    /// hung up, as when a pane closes, and the new one starts once it has
    /// exited. When `cwd` names a directory, that process runs on until the
    /// directory is known to be usable, and for good if it is not (see
    /// [`State::check_then_respawn`]).
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneNotFound`] for an unknown pane,
    /// [`SpawnError::EmptyCommand`] for an empty command,
    /// [`CommandError::PaneStarting`] for a pane whose process has not
    /// started yet or of which a respawn is under way, and
    /// [`CommandError::PaneStillRunning`] for a running pane without `kill`.
    /// None of them changes anything.
    pub(super) fn respawn_pane(
        &mut self,
        pane: PaneId,
        kill: bool,
        command: Option<Vec<String>>,
        cwd: Option<PathBuf>,
    ) -> Result<Outcome, CommandError> {
        let dying = self.dies_once_fed(pane);
        let found = self
            .pane_mut(pane)
            .ok_or(CommandError::PaneNotFound(pane))?;
        let (argv, name) = match command {
            Some(argv) => (argv, None),
            None => (found.launch.argv.clone(), found.launch.arg0.clone()),
        };
        let launch = Launched {
            argv,
            arg0: name,
            cwd: StartDir::new(cwd, found.launch.cwd.path().map(Path::to_owned)),
        };
        if launch.argv.is_empty() {
            return Err(SpawnError::EmptyCommand.into());
        }
        match found.life {
            _ if found.starting || found.checking.is_some() => {
                return Err(CommandError::PaneStarting(pane));
            }
            Life::Respawning(_) => return Err(CommandError::PaneStarting(pane)),
            Life::Live if !kill => return Err(CommandError::PaneStillRunning(pane)),
            Life::Live => match &launch.cwd {
                StartDir::Named(dir) => {
                    let dir = dir.clone();
                    self.check_then_respawn(pane, launch, dir);
                }
                StartDir::Remembered(_) => self.hang_up_for(pane, launch),
            },
            Life::Dead(_) if dying => self.respawn_exited(pane, launch),
            Life::Dead(_) => self.start_respawn(pane, launch),
        }
        Ok(Outcome::PaneRespawned { pane })
    }

    /// Hangs up `pane`'s process, as when a pane closes, so that `launch`
    /// starts in the pane once it has exited.
    pub(super) fn hang_up_for(&mut self, pane: PaneId, launch: Launched) {
        let backlog = self.input_backlog;
        let Some(found) = self.pane_mut(pane) else {
            return;
        };
        let (unstarted, _) = PaneHandle::starting(found.size, backlog);
        found.handle = unstarted;
        found.life = Life::Respawning(launch);
        found.starting = true;
    }

    /// What starts in `pane` once its process has exited: when
    /// `respawn-pane` hung that process up, or when it exits by itself while
    /// the directory named for a respawn is checked, since nothing is left
    /// for the check to protect. `None` for any other pane.
    pub(super) fn respawn_due(&self, pane: PaneId) -> Option<Launched> {
        let found = self.pane(pane)?;
        match &found.life {
            Life::Respawning(launch) => Some(launch.clone()),
            Life::Live => found.checking.as_ref().map(|c| c.launch.clone()),
            Life::Dead(_) => None,
        }
    }

    /// Starts `launch` in `pane`, whose process is gone and whose waits
    /// have not yet ended on that: each ends first, as on an exit, marked
    /// cut where its start lies in the output the respawn drops unfed.
    pub(super) fn respawn_exited(&mut self, pane: PaneId, launch: Launched) {
        self.waits_lose_unfed(pane);
        self.end_waits_on_exit(pane);
        self.start_respawn(pane, launch);
    }

    /// Starts `launch` in `pane`, whose process is gone and on which no wait
    /// is held any more: on a fresh screen at the pane's size, which keeps
    /// only the shape of the old one's cursor, out of copy mode, with a new
    /// handle. Output of the old process not yet fed is dropped, so none of it
    /// reaches the new screen, and every gesture in the pane ends, so the new
    /// program hears no drag or release of a press it never had, even the
    /// release the old program was owed, and its first click is a single one.
    pub(super) fn start_respawn(&mut self, pane: PaneId, launch: Launched) {
        self.drop_backlog(pane);
        let mut in_pane: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, entry)| {
                entry.grab.and_then(Grab::pane) == Some(pane)
                    || entry.clicks.is_some_and(|clicks| clicks.pane == pane)
            })
            .map(|(&client, _)| client)
            .collect();
        in_pane.sort_unstable();
        for client in in_pane {
            self.end_gesture(client);
        }
        let spec = self.spawn_spec(pane, &launch);
        let (backlog, history) = (self.input_backlog, self.config.panes.history);
        let Ok((session, found)) = self.pane_in_session_mut(pane) else {
            return;
        };
        let (handle, io) = PaneHandle::starting(found.size, backlog);
        found.handle = handle;
        found.screen = found.screen.renewed(found.size, history);
        found.copy = None;
        found.sync_since = None;
        found.life = Life::Live;
        found.checking = None;
        found.starting = true;
        found.respawned = true;
        found.program = program_name(launch.argv.first().map_or("", String::as_str));
        found.launch = launch;
        self.effects
            .push(Effect::StartPane(PaneStart { pane, spec, io }));
        self.mark_dirty(session);
    }

    /// Keeps `pane`, whose respawned process could not start, dead: with
    /// `why` on its screen and shown to the clients attached to its
    /// session. A respawn never removes a pane, so the pane stays whatever
    /// `remain-on-exit` says; under a key mode, a person's key closes it.
    pub(super) fn keep_unrespawned(&mut self, pane: PaneId, why: &str) {
        let Some(loc) = self.locate(pane) else {
            return;
        };
        let closes_on_key = matches!(
            self.config.panes.remain,
            RemainOnExit::Key | RemainOnExit::FailedKey
        );
        if let Some(found) = self.pane_mut(pane) {
            found.starting = false;
        }
        let dead = Dead {
            exit: PaneExit::Unknown,
            closes_on_key,
        };
        self.keep_dead_saying(pane, dead, why);
        let clients = self.clients_attached_to(loc.session);
        self.show_failed_start(clients, why);
    }

    /// The command a `respawn-pane` binding stands for when aimed at
    /// `focus`, or `None` for any other binding. As in tmux, no words run
    /// the pane's last command, one word is a command line for the shell,
    /// and more are a program and its arguments.
    pub(crate) fn respawn_command(&self, binding: &Binding, focus: Focus) -> Option<Command> {
        let Binding::RespawnPane {
            kill, cwd, words, ..
        } = binding
        else {
            return None;
        };
        let command = match words.as_slice() {
            [] => None,
            [line] => Some(vec![
                self.config.panes.shell.clone(),
                "-c".to_owned(),
                line.clone(),
            ]),
            _ => Some(words.clone()),
        };
        Some(Command::RespawnPane {
            pane: focus.pane,
            kill: *kill,
            command,
            cwd: cwd.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use flummux_protocol::{Size, WaitEnd};

    use super::super::harness::{
        CWD, Command, Harness, P0, P1, agent, assert_unfed_start_cut, dead_before_its_start,
        dead_split, denied_kind, drain, failure, held_split, human, type_into, viewing_remaining,
        wait_30_s, wait_exited, with_a_backlog, with_a_backlog_under,
    };
    use crate::bindings::Binding;
    use crate::command::{Axis, CommandError, CommandKind, Outcome};
    use crate::model::{AgentId, ClientId, Focus, Life, PaneExit, PaneId, SessionId, WindowId};
    use crate::outbox::OutboxReceiver;
    use crate::start_dir::StartDir;
    use crate::state::StartReply;

    /// A respawn of `pane` running what it ran before, hanging up its
    /// process first when `kill`.
    fn respawn(pane: PaneId, kill: bool) -> Command {
        Command::RespawnPane {
            pane,
            kill,
            command: None,
            cwd: None,
        }
    }

    /// Whether every cell of `%pane`'s screen is blank.
    fn blank(h: &Harness, pane: u32) -> bool {
        let snapshot = h.pane(pane).screen.snapshot();
        snapshot.cells.iter().all(|c| c.ch == ' ')
    }

    /// Asserts that `%pane` runs a process whose start was reported.
    fn assert_runs(h: &Harness, pane: u32) {
        assert!(matches!(h.pane(pane).life, Life::Live));
        assert!(h.pane(pane).handle.probe.is_some());
    }

    /// How many processes have been started.
    fn spawns(h: &Harness) -> usize {
        h.spawned.lock().unwrap().len()
    }

    /// What the last process started ran, and where.
    fn last_launch(h: &Harness) -> (Vec<String>, StartDir) {
        let (_, spec, _) = h.last_spawn();
        (spec.argv, spec.cwd)
    }

    /// A client viewing `%0`, whose program wrote `old` and exited, kept
    /// by `remain-on-exit`.
    fn dead_p0() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = viewing_remaining("on", "");
        h.state.pane_output(P0, b"old");
        assert!(!h.state.process_exited(P0, PaneExit::Status(1)));
        (h, rx)
    }

    #[test]
    fn respawning_a_dead_pane_runs_its_command_again() {
        let (mut h, _rx) = dead_p0();
        let respawned = h.run(human(1), respawn(P0, false));
        assert_eq!(respawned.ok(), Some(Outcome::PaneRespawned { pane: P0 }));
        assert_eq!(spawns(&h), 2);
        let (pane, spec, size) = h.last_spawn();
        assert_eq!((pane, size), (P0, Size::new(80, 24)));
        assert_eq!(spec.argv, ["/bin/sh"]);
        assert_eq!(spec.cwd, StartDir::Remembered(Some(CWD.into())));
        assert!(spec.env.contains(&("FLUMMUX_PANE".into(), "%0".into())));
        assert!(blank(&h, 0), "a fresh screen, without the dead line");
        assert_runs(&h, 0);
    }

    #[test]
    fn a_login_shell_respawns_as_one() {
        let (mut h, _rx) = dead_p0();
        assert!(h.run(human(1), respawn(P0, false)).is_ok());
        assert_eq!(h.last_spawn().1.arg0.as_deref(), Some("-sh"));
        assert_eq!(h.pane(0).program, "sh");
    }

    #[test]
    fn a_given_command_respawns_without_a_login_name() {
        let (mut h, _rx) = dead_p0();
        let given = Command::RespawnPane {
            pane: P0,
            kill: false,
            command: Some(vec!["/bin/sh".to_owned()]),
            cwd: None,
        };
        assert!(h.run(human(1), given).is_ok());
        assert_eq!(h.last_spawn().1.arg0, None);
        h.state.process_exited(P0, PaneExit::Status(0));
        assert!(h.run(human(1), respawn(P0, false)).is_ok());
        assert_eq!(
            h.last_spawn().1.arg0,
            None,
            "a plain respawn runs it as it ran"
        );
    }

    #[test]
    fn a_respawn_keeps_its_own_login_name_across_a_reload() {
        let (mut h, _rx) = dead_p0();
        h.state.config.panes.command = vec!["/bin/zsh".to_owned()];
        h.state.config.panes.arg0 = Some("-zsh".to_owned());
        assert!(h.run(human(1), respawn(P0, false)).is_ok());
        let (_, spec, _) = h.last_spawn();
        assert_eq!(
            (spec.argv, spec.arg0),
            (vec!["/bin/sh".to_owned()], Some("-sh".to_owned()))
        );
    }

    #[test]
    fn a_respawned_pane_keeps_the_cursors_shape_but_not_its_blink() {
        let (mut h, _rx) = viewing_remaining("on", "");
        h.state.pane_output(P0, b"\x1b[5 qold");
        assert!(!h.state.process_exited(P0, PaneExit::Status(0)));
        assert!(h.run(human(1), respawn(P0, false)).is_ok());
        assert!(blank(&h, 0));
        assert_eq!(h.pane(0).screen.cursor().style.decscusr(), 6);

        h.state.pane_output(P0, b"\x1b[3 q");
        assert!(h.run(human(1), respawn(P0, true)).is_ok());
        assert!(!h.state.process_exited(P0, PaneExit::Signal(1)));
        assert_eq!(h.pane(0).screen.cursor().style.decscusr(), 4);
    }

    #[test]
    fn respawning_a_pane_in_copy_mode_ends_copy_mode() {
        let (mut h, _rx) = dead_p0();
        let enter = Command::EnterCopyMode {
            pane: P0,
            page_up: false,
            exit_at_bottom: false,
        };
        assert!(h.run(human(1), enter).is_ok());
        assert!(h.pane(0).copy.is_some());
        assert!(h.run(human(1), respawn(P0, false)).is_ok());
        assert!(h.pane(0).copy.is_none(), "the old text is not left to copy");
    }

    #[test]
    fn respawn_runs_the_given_command_and_directory() {
        let (mut h, _rx) = dead_split("on");
        let given = Command::RespawnPane {
            pane: P1,
            kill: false,
            command: Some(vec!["vim".to_owned()]),
            cwd: Some(PathBuf::from("/tmp")),
        };
        assert!(h.run(human(1), given).is_ok());
        let vim = |cwd| (vec!["vim".to_owned()], cwd);
        assert_eq!(last_launch(&h), vim(StartDir::Named("/tmp".into())));
        h.state.process_exited(P1, PaneExit::Status(0));
        assert!(h.run(human(1), respawn(P1, false)).is_ok());
        let again = vim(StartDir::Remembered(Some("/tmp".into())));
        assert_eq!(last_launch(&h), again, "a plain respawn runs them again");
        assert_eq!(spawns(&h), 4);
    }

    #[test]
    fn a_running_pane_needs_kill() {
        let (mut h, _rx) = viewing_remaining("on", "");
        let refused = failure(h.run(human(1), respawn(P0, false)));
        assert_eq!(refused, "pane %0 is still running");
        assert_eq!(spawns(&h), 1);
        assert!(h.pane(0).handle.probe.is_some());
    }

    #[test]
    fn an_empty_command_is_refused_and_changes_nothing() {
        let (mut h, _rx) = viewing_remaining("on", "");
        let empty = Command::RespawnPane {
            pane: P0,
            kill: true,
            command: Some(Vec::new()),
            cwd: None,
        };
        let refused = failure(h.run(human(1), empty));
        assert_eq!(refused, "the command to run is empty");
        assert_runs(&h, 0);
    }

    #[test]
    fn a_kill_respawn_starts_only_at_the_old_exit() {
        let (mut h, _rx) = viewing_remaining("on", "");
        let mut starter = h.client(2, 80, 24);
        let respawned = h.run(human(1), respawn(P0, true));
        assert_eq!(respawned.ok(), Some(Outcome::PaneRespawned { pane: P0 }));
        h.state
            .owe_start_reply(P0, ClientId(2), StartReply::CommandResult);
        assert_eq!(spawns(&h), 1, "nothing starts before the old exit");
        assert!(matches!(h.pane(0).life, Life::Respawning(_)));
        assert!(h.pane(0).handle.probe.is_none(), "the old process is gone");
        h.state.pane_output(P0, b"old");
        assert_eq!(h.row0(0), "old", "the old screen takes the old output");
        assert!(!h.state.process_exited(P0, PaneExit::Signal(1)));
        assert_eq!(drain(&mut starter), [], "the reply waits for the new start");
        assert!(!h.state.start_queued_panes());
        assert_eq!(spawns(&h), 2);
        assert_eq!(h.last_spawn().0, P0);
        let live = matches!(h.pane(0).life, Life::Live);
        assert!(live, "remain-on-exit is not applied");
        assert!(blank(&h, 0), "a fresh screen: no old output, no dead line");
        assert_eq!(drain(&mut starter).len(), 1, "answered once it started");
    }

    /// `%0` of [`with_a_backlog`], hung up by a kill respawn.
    fn killed_with_a_backlog(kept: bool) -> Harness {
        let mut h = with_a_backlog(kept);
        assert!(h.run(human(1), respawn(P0, true)).is_ok());
        h
    }

    #[test]
    fn old_output_left_unfed_at_the_exit_never_reaches_the_new_screen() {
        let mut h = killed_with_a_backlog(false);
        assert!(!h.state.process_exited(P0, PaneExit::Signal(1)));
        assert!(!h.state.has_backlog());
        assert!(blank(&h, 0));
    }

    #[test]
    fn a_kill_respawn_ends_the_waits_on_the_old_process() {
        let (mut h, _rx) = viewing_remaining("off", "");
        let mut waiter = h.agent_waiting_on(P0, 2);
        assert!(h.run(human(1), respawn(P0, true)).is_ok());
        h.state.pane_output(P0, b"bye");
        h.state.process_exited(P0, PaneExit::Status(0));
        assert_eq!(drain(&mut waiter), [wait_exited("bye")]);
        assert!(h.state.pending.is_empty());
    }

    #[test]
    fn a_wait_whose_start_a_kill_respawn_drops_unfed_is_cut() {
        let h = killed_with_a_backlog(true);
        assert_unfed_start_cut(h, WaitEnd::Exited, |h| {
            assert!(!h.state.process_exited(P0, PaneExit::Signal(1)));
        });
    }

    #[test]
    fn a_wait_whose_start_respawning_a_pane_dying_drops_unfed_is_cut() {
        let h = with_a_backlog_under("on", true, b"o\x1b[mk");
        assert_unfed_start_cut(h, WaitEnd::Exited, |h| {
            assert!(!h.state.process_exited(P0, PaneExit::Status(0)));
            assert!(h.run(human(1), respawn(P0, false)).is_ok());
        });
    }

    #[test]
    fn typing_while_a_respawn_waits_is_refused() {
        let (mut h, _rx) = viewing_remaining("off", "");
        assert!(h.run(human(1), respawn(P0, true)).is_ok());
        let typed = failure(h.run(human(1), type_into(0)));
        assert_eq!(typed, "pane %0 has not started yet");
    }

    #[test]
    fn a_pane_not_started_cannot_be_respawned() {
        let (mut h, _rx) = held_split();
        for kill in [false, true] {
            let refused = failure(h.run(human(1), respawn(P1, kill)));
            assert_eq!(refused, "pane %1 has not started yet");
        }
        assert!(h.run(human(1), respawn(P0, true)).is_ok());
        let again = failure(h.run(human(1), respawn(P0, true)));
        assert_eq!(again, "pane %0 has not started yet", "it is starting");
    }

    #[test]
    fn a_dead_pane_whose_start_is_unreported_waits_for_the_report() {
        let (mut h, _rx) = dead_before_its_start();
        let early = failure(h.run(human(1), respawn(P1, false)));
        assert_eq!(early, "pane %1 has not started yet");
        assert!(!h.start(P1));
        assert!(h.run(human(1), respawn(P1, false)).is_ok());
        let probe = h.pane(1).handle.probe.is_some();
        assert!(!probe, "no probe from the old start");
    }

    #[test]
    fn killing_a_pane_while_it_respawns_cancels_it() {
        let (mut h, _rx) = viewing_remaining("on", "");
        let mut starter = h.client(2, 80, 24);
        assert_eq!(h.split(0, Axis::LeftRight, false), P1);
        assert!(h.run(human(1), respawn(P1, true)).is_ok());
        h.state
            .owe_start_reply(P1, ClientId(2), StartReply::CommandResult);
        let killed = h.run(human(1), Command::KillPane { pane: P1 });
        assert_eq!(killed.ok(), Some(Outcome::PaneKilled));
        let told = drain(&mut starter);
        assert_eq!(told.len(), 1, "answered with the pane closed: {told:?}");
        assert!(!h.state.process_exited(P1, PaneExit::Status(0)));
        assert!(!h.state.start_queued_panes());
        assert_eq!(spawns(&h), 2);
        assert!(h.state.locate(P1).is_none());
    }

    /// Asserts `%pane` is kept dead after a respawn whose start failed: in
    /// the layout, with no process, its screen and every client attached
    /// told why.
    fn assert_kept_dead_saying_why(h: &Harness, pane: u32) {
        let id = PaneId(pane);
        assert!(h.window_of(pane).layout.panes().contains(&id));
        assert_eq!(h.pane(pane).exit(), Some(PaneExit::Unknown));
        assert!(!h.pane(pane).starting);
        assert!(h.pane(pane).handle.probe.is_none());
        let why = h.shown(1).unwrap_or_default();
        assert!(why.starts_with(&format!("{id} did not start: ")), "{why}");
        let snapshot = h.pane(pane).screen.snapshot();
        let cols = usize::from(snapshot.size.cols);
        let bottom: String = snapshot.cells[snapshot.cells.len() - cols..]
            .iter()
            .map(|c| c.ch)
            .collect();
        assert!(
            bottom.starts_with(&format!("{id} did not start")),
            "{bottom}"
        );
    }

    /// A [`dead_split`] under `remain-on-exit = on` whose `%1` was
    /// respawned and could not start.
    fn failed_respawn() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = dead_split("on");
        h.holding_starts();
        assert!(h.run(human(1), respawn(P1, false)).is_ok());
        assert!(!h.fail(P1));
        (h, rx)
    }

    #[test]
    fn a_failed_respawn_start_keeps_the_pane_dead_and_says_why() {
        let (mut h, _rx) = failed_respawn();
        assert_eq!(h.window_of(0).layout.panes(), [P0, P1]);
        assert_kept_dead_saying_why(&h, 1);
        assert!(
            h.run(human(1), respawn(P1, false)).is_ok(),
            "respawned again"
        );
    }

    #[test]
    fn a_wait_on_a_pane_whose_respawn_failed_is_over_at_once() {
        let (mut h, _rx) = failed_respawn();
        let wait = Command::WaitPane {
            pane: P1,
            until: wait_30_s(None),
        };
        let over = Outcome::WaitEnded {
            ended: WaitEnd::Exited,
            text: String::new(),
            cut: false,
        };
        assert_eq!(h.run(human(1), wait).ok(), Some(over));
    }

    #[test]
    fn a_pane_kept_dead_by_a_failed_respawn_still_follows_its_layout() {
        let (mut h, _rx) = failed_respawn();
        assert!(h.resize(1, Size::new(40, 10)).is_ok());
        h.settle();
        let fitted = h
            .window_of(1)
            .layout
            .rect_of(P1)
            .map(crate::layout::Rect::size);
        assert_eq!(Some(h.pane(1).size), fitted);
        assert_eq!(Some(h.pane(1).screen.snapshot().size), fitted);
    }

    #[test]
    fn a_failed_start_after_a_kill_respawn_keeps_the_pane_whatever_remain_on_exit_says() {
        let (mut h, _rx) = viewing_remaining("off", "");
        assert_eq!(h.split(0, Axis::LeftRight, false), P1);
        h.holding_starts();
        assert!(h.run(human(1), respawn(P1, true)).is_ok());
        assert!(!h.state.process_exited(P1, PaneExit::Status(0)));
        assert!(!h.fail(P1));
        assert_kept_dead_saying_why(&h, 1);
    }

    #[test]
    fn an_agent_respawns_its_own_pane_but_not_a_persons() {
        let (mut h, _rx) = viewing_remaining("on", "");
        assert_eq!(h.agent_split(1, 0), P1);
        h.state.process_exited(P1, PaneExit::Status(0));
        let own = h.run(agent(1), respawn(P1, false));
        assert_eq!(own.ok(), Some(Outcome::PaneRespawned { pane: P1 }));
        assert_eq!(h.pane(1).owner, Some(AgentId(1)), "still the agent's");
        let persons = h.run(agent(1), respawn(P0, true));
        assert_eq!(denied_kind(&persons), Some(CommandKind::RespawnPane));
        assert_runs(&h, 0);

        let (mut h, _rx) = viewing_remaining("on", "allow = [\"pane.respawn\"]");
        h.state.process_exited(P0, PaneExit::Status(0));
        let allowed = h.run(agent(1), respawn(P0, true));
        assert_eq!(allowed.ok(), Some(Outcome::PaneRespawned { pane: P0 }));
        assert_eq!(h.pane(0).owner, None, "still the person's");
    }

    #[test]
    fn a_kill_respawn_of_a_running_pane_is_also_judged_as_pane_kill() {
        let (mut h, _rx) = viewing_remaining("on", "allow = [\"pane.respawn\"]");
        let persons = h.run(agent(1), respawn(P0, true));
        assert_eq!(denied_kind(&persons), Some(CommandKind::KillPane));
        assert_runs(&h, 0);
        let both = "allow = [\"pane.respawn\", \"pane.kill\"]";
        let (mut h, _rx) = viewing_remaining("on", both);
        let allowed = h.run(agent(1), respawn(P0, true));
        assert_eq!(allowed.ok(), Some(Outcome::PaneRespawned { pane: P0 }));
    }

    #[test]
    fn a_kill_respawn_of_an_agents_own_running_pane_follows_pane_kill() {
        let (mut h, _rx) = viewing_remaining("on", "");
        assert_eq!(h.agent_split(1, 0), P1);
        let own = h.run(agent(1), respawn(P1, true));
        assert_eq!(own.ok(), Some(Outcome::PaneRespawned { pane: P1 }));

        let (mut h, _rx) = viewing_remaining("on", "deny = [\"pane.kill\"]");
        assert_eq!(h.agent_split(1, 0), P1);
        let denied = h.run(agent(1), respawn(P1, true));
        assert_eq!(denied_kind(&denied), Some(CommandKind::KillPane));
        assert_runs(&h, 1);
        h.state.process_exited(P1, PaneExit::Status(0));
        let dead = h.run(agent(1), respawn(P1, true));
        assert_eq!(dead.ok(), Some(Outcome::PaneRespawned { pane: P1 }));

        let (mut h, _rx) = viewing_remaining("on", "request = [\"pane.kill\"]");
        assert_eq!(h.agent_split(1, 0), P1);
        match h.run(agent(1), respawn(P1, true)) {
            Err(CommandError::NeedsConfirmation(ask)) => {
                assert_eq!(ask.kinds, [CommandKind::KillPane]);
            }
            other => panic!("expected an ask, got {other:?}"),
        }
        assert_runs(&h, 1);
    }

    #[test]
    fn respawn_words_follow_tmux() {
        let h = Harness::safe();
        let focus = Focus {
            session: SessionId(0),
            window: WindowId(0),
            pane: P1,
        };
        let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
        let run = |given: &[&str]| {
            let binding = Binding::RespawnPane {
                target: None,
                kill: true,
                cwd: Some(PathBuf::from("/srv")),
                words: words(given),
            };
            h.state.respawn_command(&binding, focus)
        };
        let respawn = |command: Option<&[&str]>| {
            Some(Command::RespawnPane {
                pane: P1,
                kill: true,
                command: command.map(words),
                cwd: Some(PathBuf::from("/srv")),
            })
        };
        assert_eq!(run(&[]), respawn(None), "the pane's last command");
        let one = run(&["make test"]);
        assert_eq!(one, respawn(Some(&["/bin/sh", "-c", "make test"])));
        assert_eq!(run(&["make", "test"]), respawn(Some(&["make", "test"])));
        assert_eq!(h.state.respawn_command(&Binding::ZoomPane, focus), None);
    }
}
