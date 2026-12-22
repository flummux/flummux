//! The check a `respawn-pane -k` into a named directory waits for: whether
//! a process can start there is asked off the state task, and the running
//! program is hung up only once it can.

use std::path::PathBuf;

use super::spawn::with_causes;
use super::{Effect, State};
use crate::model::{CheckedRespawn, Launched, PaneId};
use crate::pty::SpawnError;

impl State {
    /// Accepts a respawn of `pane`, whose process runs, as `launch`, and
    /// queues the check of `dir`, the directory named for it. The process
    /// runs on, and nothing else about the pane changes, until
    /// [`State::directory_checked`] has the result.
    pub(super) fn check_then_respawn(&mut self, pane: PaneId, launch: Launched, dir: PathBuf) {
        self.directory_checks += 1;
        let id = self.directory_checks;
        let Some(found) = self.pane_mut(pane) else {
            return;
        };
        found.checking = Some(CheckedRespawn { id, launch });
        self.effects.push(Effect::CheckDirectory { pane, id, dir });
    }

    /// Handles the result of check `id`: the respawn of `pane` that waits
    /// for it goes on, hanging the running process up, or is given up, with
    /// whoever asked for it and the clients attached to the pane's session
    /// told why. Changes nothing when no respawn waits for it any more: the
    /// pane closed, or its process exited by itself and the respawn went on.
    pub(crate) fn directory_checked(
        &mut self,
        pane: PaneId,
        id: u64,
        result: Result<(), SpawnError>,
    ) {
        let waiting = self
            .pane_mut(pane)
            .and_then(|found| found.checking.take_if(|checking| checking.id == id));
        let Some(CheckedRespawn { launch, .. }) = waiting else {
            tracing::debug!(%pane, id, "no respawn waits for this directory check");
            return;
        };
        let error = match result {
            Ok(()) => return self.hang_up_for(pane, launch),
            Err(error) => error,
        };
        let why = format!("{pane} was not respawned: {}", with_causes(&error));
        tracing::warn!("{why}");
        self.answer_start(pane, &Err(why.clone()));
        if let Some(loc) = self.locate(pane) {
            let clients = self.clients_attached_to(loc.session);
            self.show_failed_start(clients, &why);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;

    use flummux_protocol::ServerMessage;

    use super::super::harness::{
        CWD, Command, Harness, P0, drain, failure, human, type_into, viewing_remaining,
    };
    use super::*;
    use crate::model::{ClientId, Life, PaneExit};
    use crate::outbox::OutboxReceiver;
    use crate::start_dir::StartDir;
    use crate::state::StartReply;

    /// What everyone told of a respawn refused for `/srv` is told.
    const REFUSED: &str =
        "%0 was not respawned: cannot use the directory \"/srv\": entity not found";

    /// The result of a check that found no `/srv`.
    fn no_srv() -> Result<(), SpawnError> {
        Err(SpawnError::Directory {
            dir: "/srv".into(),
            source: ErrorKind::NotFound.into(),
        })
    }

    /// A respawn of `%0` running what it ran before, in `cwd` when given.
    fn respawn(kill: bool, cwd: Option<&str>) -> Command {
        Command::RespawnPane {
            pane: P0,
            kill,
            command: None,
            cwd: cwd.map(PathBuf::from),
        }
    }

    /// Runs `respawn-pane -k -c DIR` of `%0`, with client 2 owed the reply.
    fn respawn_into(h: &mut Harness, dir: &str) {
        assert!(h.run(human(2), respawn(true, Some(dir))).is_ok());
        h.state
            .owe_start_reply(P0, ClientId(2), StartReply::CommandResult);
    }

    /// `%0` running, viewed by client 1, while the `/srv` that client 2
    /// asked for it to be respawned in is checked, as check 1. The
    /// receivers are client 1's and client 2's outboxes.
    fn checking_p0() -> (Harness, OutboxReceiver, OutboxReceiver) {
        let (mut h, viewer) = viewing_remaining("off", "");
        let starter = h.client(2, 80, 24);
        respawn_into(&mut h, "/srv");
        (h, viewer, starter)
    }

    /// The error, if any, of each reply that reached `rx` since the last
    /// look.
    fn replies(rx: &mut OutboxReceiver) -> Vec<Option<String>> {
        let told = drain(rx).into_iter();
        told.map(|msg| match msg {
            ServerMessage::CommandResult { error, .. } => error,
            other => panic!("expected a command result, got {other:?}"),
        })
        .collect()
    }

    /// The checks queued since the last look.
    fn checks(h: &mut Harness) -> Vec<(PaneId, u64, PathBuf)> {
        let queued = h.state.take_effects().into_iter();
        queued
            .filter_map(|effect| match effect {
                Effect::CheckDirectory { pane, id, dir } => Some((pane, id, dir)),
                _ => None,
            })
            .collect()
    }

    /// Asserts that `%0` runs a process that was not hung up, and that
    /// `spawns` processes were started in all.
    fn assert_runs(h: &Harness, spawns: usize) {
        assert!(matches!(h.pane(0).life, Life::Live));
        assert!(h.pane(0).handle.probe.is_some());
        assert_eq!(h.spawned.lock().unwrap().len(), spawns);
    }

    /// Where the last process started was to start.
    fn last_dir(h: &Harness) -> StartDir {
        h.last_spawn().1.cwd
    }

    #[test]
    fn nothing_changes_while_the_directory_is_checked() {
        let (mut h, _viewer, mut starter) = checking_p0();
        assert_runs(&h, 1);
        assert!(h.run(human(1), type_into(0)).is_ok());
        assert_eq!(h.typed(0), [b"x"]);
        assert_eq!(replies(&mut starter), []);
        assert_eq!(checks(&mut h), [(P0, 1, "/srv".into())]);
    }

    #[test]
    fn a_bad_directory_leaves_the_program_running_and_says_why() {
        let (mut h, _viewer, mut starter) = checking_p0();
        h.state.directory_checked(P0, 1, no_srv());
        assert_eq!(replies(&mut starter), [Some(REFUSED.to_owned())]);
        assert_eq!(h.shown(1).as_deref(), Some(REFUSED));
        assert_runs(&h, 1);
        assert!(h.run(human(1), respawn(true, None)).is_ok());
        assert!(!h.state.process_exited(P0, PaneExit::Signal(1)));
        assert!(!h.state.start_queued_panes());
        assert_eq!(last_dir(&h), StartDir::Remembered(Some(CWD.into())));
    }

    #[test]
    fn a_refused_respawn_keeps_copy_mode_and_the_waits() {
        let (mut h, _viewer) = viewing_remaining("off", "");
        let mut waiter = h.agent_waiting_on(P0, 2);
        let enter = Command::EnterCopyMode {
            pane: P0,
            page_up: false,
            exit_at_bottom: false,
        };
        assert!(h.run(human(1), enter).is_ok());
        assert!(h.run(human(1), respawn(true, Some("/srv"))).is_ok());
        h.state.directory_checked(P0, 1, no_srv());
        assert_eq!(h.shown(1).as_deref(), Some(REFUSED));
        assert!(h.pane(0).copy.is_some(), "copy mode ended");
        assert_eq!(drain(&mut waiter), [], "the wait was answered");
        assert!(!h.state.pending.is_empty(), "the wait was dropped");
    }

    #[test]
    fn a_good_directory_hangs_the_program_up() {
        let (mut h, _viewer, mut starter) = checking_p0();
        h.state.directory_checked(P0, 1, Ok(()));
        assert!(matches!(h.pane(0).life, Life::Respawning(_)));
        assert!(!h.state.process_exited(P0, PaneExit::Signal(1)));
        assert_eq!(replies(&mut starter), [], "answered before the new start");
        assert!(!h.state.start_queued_panes());
        assert_eq!(replies(&mut starter), [None]);
        assert_eq!(last_dir(&h), StartDir::Named("/srv".into()));
        assert_runs(&h, 2);
    }

    /// [`checking_p0`] once `%0`'s process has exited by itself during the
    /// check: the new one has started, and only then was client 2 answered.
    fn exited_during_the_check() -> (Harness, OutboxReceiver, OutboxReceiver) {
        let (mut h, viewer, mut starter) = checking_p0();
        assert!(!h.state.process_exited(P0, PaneExit::Status(0)));
        assert_eq!(replies(&mut starter), [], "answered before the new start");
        assert!(!h.state.start_queued_panes());
        assert_eq!(replies(&mut starter), [None]);
        (h, viewer, starter)
    }

    #[test]
    fn an_exit_during_the_check_starts_the_new_program_at_once() {
        let (mut h, _viewer, mut starter) = exited_during_the_check();
        assert_eq!(last_dir(&h), StartDir::Named("/srv".into()));
        h.state.directory_checked(P0, 1, no_srv());
        assert_eq!(replies(&mut starter), []);
        assert_eq!(h.shown(1), None);
        assert_runs(&h, 2);
    }

    #[test]
    fn a_late_result_does_not_touch_a_later_respawn() {
        let (mut h, _viewer, mut starter) = exited_during_the_check();
        respawn_into(&mut h, "/opt");
        assert_eq!(checks(&mut h).last(), Some(&(P0, 2, "/opt".into())));
        h.state.directory_checked(P0, 1, no_srv());
        assert_eq!(replies(&mut starter), []);
        assert_runs(&h, 2);
        h.state.directory_checked(P0, 2, Ok(()));
        assert!(matches!(h.pane(0).life, Life::Respawning(_)));
    }

    #[test]
    fn another_respawn_during_the_check_is_refused() {
        let (mut h, _viewer, _starter) = checking_p0();
        for kill in [false, true] {
            let refused = failure(h.run(human(1), respawn(kill, Some("/opt"))));
            assert_eq!(refused, "pane %0 has not started yet");
        }
        assert_eq!(checks(&mut h).len(), 1);
    }

    #[test]
    fn closing_the_pane_during_the_check_answers_its_requester() {
        let (mut h, _viewer, mut starter) = checking_p0();
        assert!(h.run(human(1), Command::KillPane { pane: P0 }).is_ok());
        let closed = "%0 was closed before its process started";
        assert_eq!(replies(&mut starter), [Some(closed.to_owned())]);
        h.state.directory_checked(P0, 1, Ok(()));
        assert_eq!(replies(&mut starter), []);
    }

    #[test]
    fn a_remembered_directory_is_not_checked_first() {
        let (mut h, _viewer) = viewing_remaining("off", "");
        assert!(h.run(human(1), respawn(true, None)).is_ok());
        assert_eq!(checks(&mut h), []);
        assert!(matches!(h.pane(0).life, Life::Respawning(_)));
    }
}
