//! Panes whose process exited and that `remain-on-exit` keeps.

use flummux_config::RemainOnExit;

use super::State;
use crate::command::{Actor, CommandError, Outcome};
use crate::model::{Dead, Life, PaneExit, PaneId};

/// How a pane whose process ended as `exit` is kept under `mode`, or
/// `None` when it closes.
pub(super) fn stays(mode: RemainOnExit, exit: PaneExit) -> Option<Dead> {
    let (stays, closes_on_key) = match mode {
        RemainOnExit::Off => (false, false),
        RemainOnExit::On => (true, false),
        RemainOnExit::Failed => (exit.failed(), false),
        RemainOnExit::Key => (true, true),
        RemainOnExit::FailedKey => (exit.failed(), true),
    };
    stays.then_some(Dead {
        exit,
        closes_on_key,
    })
}

/// The line a dead pane shows below its program's output.
pub(super) fn dead_line(exit: PaneExit) -> String {
    match exit {
        PaneExit::Status(status) => format!("Pane is dead (status {status})"),
        PaneExit::Signal(signal) => format!("Pane is dead (signal {signal})"),
        PaneExit::Unknown => "Pane is dead".to_owned(),
    }
}

impl State {
    /// Keeps `pane`, whose process exited, as `dead`, saying
    /// [`dead_line`] as [`Self::keep_dead_saying`] does. A process can exit
    /// before its last read is fed, when a write to its pane fails: the
    /// pane is then dead at once, its process let go ([`Pane::let_go`]), but
    /// says so and ends its waits only once that read is fed, so that the
    /// line comes below all of its program's output and each wait reads all
    /// of it.
    ///
    /// [`Pane::let_go`]: crate::model::Pane::let_go
    pub(super) fn keep_dead(&mut self, pane: PaneId, dead: Dead) {
        if !self.die_once_fed(pane, dead) {
            self.keep_dead_saying(pane, dead, &dead_line(dead.exit));
            return;
        }
        if let Some(found) = self.pane_mut(pane) {
            found.life = Life::Dead(dead);
            found.let_go();
        }
    }

    /// Keeps `pane`, whose process is gone, as `dead`. It lets go of the
    /// process, whose pid may name another once reaped, and of its terminal
    /// ([`Pane::let_go`]), ends the update its screen held, since nothing
    /// will end it now, and writes `said`, cut to the pane's width, on the
    /// bottom row once the screen has scrolled up one row, in default colours
    /// and ASCII in G0, shifted in, with the whole screen as the scroll
    /// region and origin mode off. Every wait on the pane then ends, as
    /// nothing will print in it again.
    ///
    /// [`Pane::let_go`]: crate::model::Pane::let_go
    pub(super) fn keep_dead_saying(&mut self, pane: PaneId, dead: Dead, said: &str) {
        let Ok((session, found)) = self.pane_in_session_mut(pane) else {
            tracing::debug!(%pane, "exit of an unknown pane ignored");
            return;
        };
        found.life = Life::Dead(dead);
        found.let_go();
        found.screen.release_sync();
        found.sync_since = None;
        let size = found.screen.size();
        let line: String = said.chars().take(usize::from(size.cols)).collect();
        let rows = size.rows;
        let written = format!("\x1b[r\x1b[?6l\x1b[{rows};1H\n\r\x1b[0m\x1b(B\x0f{line}");
        found.screen.feed(written.as_bytes());
        found.screen_changed();
        self.mark_dirty(session);
        self.end_waits_on_exit(pane);
    }

    /// Whether `pane` is dead and has said so (see [`Self::keep_dead`]): all
    /// its program printed is fed, and nothing prints in it until a respawn.
    pub(super) fn said_dead(&self, pane: PaneId) -> bool {
        self.pane(pane).is_some_and(|found| found.exit().is_some()) && !self.dies_once_fed(pane)
    }

    /// Types `bytes` into `pane` for `actor`, as [`State::type_input`]
    /// does, `typed` when it is input rather than a report the server makes
    /// for the pane's program. A pane that does not take input refuses them
    /// (see [`State::check_takes_input`]), unless it is dead, was kept in a
    /// key mode and a person typed them: then it closes.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneDead`] for a dead pane that does not close,
    /// [`CommandError::PaneStarting`] for one whose respawn waits, and the
    /// errors of writing to a live pane.
    pub(super) fn type_into(
        &mut self,
        actor: &Actor,
        pane: PaneId,
        bytes: Vec<u8>,
        typed: bool,
    ) -> Result<Outcome, CommandError> {
        if let Some(Life::Dead(dead)) = self.pane(pane).map(|found| &found.life) {
            let person = matches!(actor, Actor::Human { .. });
            if typed && person && dead.closes_on_key {
                return self.kill_pane(pane);
            }
        }
        self.check_takes_input(pane)?;
        self.type_input(actor, pane, bytes, typed)
            .map(|output_at| Outcome::InputSent { output_at })
    }

    /// Checks that `pane` has a program to read what is written to it. An
    /// unknown pane passes: writing to it reports that itself.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneDead`] for a dead pane and
    /// [`CommandError::PaneStarting`] for one whose respawn waits for its
    /// old program to exit.
    pub(super) fn check_takes_input(&self, pane: PaneId) -> Result<(), CommandError> {
        match self.pane(pane).map(|found| &found.life) {
            Some(Life::Dead(_)) => Err(CommandError::PaneDead(pane)),
            Some(Life::Respawning(_)) => Err(CommandError::PaneStarting(pane)),
            Some(Life::Live) | None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use flummux_config::RemainOnExit;
    use flummux_protocol::{DetachReason, ServerMessage};

    use super::super::harness::{
        Command, Harness, P0, P1, agent, dead_before_its_start, dead_split, denied_kind, drain,
        failure, human, split, type_into, viewing_remaining, wait_exited, with_a_backlog_under,
    };
    use super::*;
    use crate::bindings::{Binding, PanePattern};
    use crate::command::{
        Axis, CaptureRange, CommandError, CommandKind, Outcome, PaneFields, PaneScope, PaneTarget,
    };
    use crate::model::{ClientId, PaneId, SessionId};

    /// The text of each of `%pane`'s rows, without trailing blanks.
    fn rows(h: &Harness, pane: u32) -> Vec<String> {
        let snapshot = h.pane(pane).screen.snapshot();
        snapshot
            .cells
            .chunks(usize::from(snapshot.size.cols))
            .map(|row| row.iter().map(|c| c.ch).collect::<String>())
            .map(|row| row.trim_end().to_owned())
            .collect()
    }

    /// Whether `%pane` is dead, and how its process ended.
    fn exit_of(h: &Harness, pane: u32) -> Option<PaneExit> {
        h.pane(pane).exit()
    }

    #[test]
    fn stays_follows_the_mode_and_the_exit() {
        use PaneExit::{Signal, Status, Unknown};
        let cases = [
            (RemainOnExit::Off, Status(1), None),
            (RemainOnExit::On, Status(0), Some(false)),
            (RemainOnExit::Failed, Status(0), None),
            (RemainOnExit::Failed, Signal(9), Some(false)),
            (RemainOnExit::Failed, Unknown, Some(false)),
            (RemainOnExit::Key, Status(0), Some(true)),
            (RemainOnExit::FailedKey, Status(0), None),
            (RemainOnExit::FailedKey, Status(2), Some(true)),
        ];
        for (mode, exit, closes_on_key) in cases {
            assert_eq!(
                stays(mode, exit).map(|d| d.closes_on_key),
                closes_on_key,
                "{mode:?} {exit:?}"
            );
        }
    }

    #[test]
    fn the_dead_line_names_the_status_or_the_signal() {
        assert_eq!(dead_line(PaneExit::Status(3)), "Pane is dead (status 3)");
        assert_eq!(dead_line(PaneExit::Signal(9)), "Pane is dead (signal 9)");
        assert_eq!(dead_line(PaneExit::Unknown), "Pane is dead");
    }

    #[test]
    fn a_pane_that_stays_shows_why_below_its_output() {
        let (mut h, _rx) = viewing_remaining("on", "");
        let output = format!("{}last", "a\r\n".repeat(23));
        h.state.pane_output(P0, output.as_bytes());
        assert_eq!(rows(&h, 0)[23], "last");
        assert!(!h.state.process_exited(P0, PaneExit::Status(1)));
        assert_eq!(exit_of(&h, 0), Some(PaneExit::Status(1)));
        let shown = rows(&h, 0);
        assert_eq!(shown[22], "last", "the output scrolled up one row");
        assert_eq!(shown[23], "Pane is dead (status 1)");
        let capture = Command::CapturePane {
            pane: P0,
            range: CaptureRange::default(),
            escapes: false,
        };
        let Ok(Outcome::PaneCaptured { lines }) = h.run(human(1), capture) else {
            panic!("a capture of %0");
        };
        assert_eq!(
            lines.last().map(String::as_str),
            Some("Pane is dead (status 1)")
        );
    }

    #[test]
    fn the_dead_line_is_plain_text_whatever_character_set_was_on() {
        for set in ["\x1b(0", "\x1b)0\x0e"] {
            let (mut h, _rx) = viewing_remaining("on", "");
            h.state.pane_output(P0, set.as_bytes());
            h.state.process_exited(P0, PaneExit::Signal(9));
            assert_eq!(rows(&h, 0)[23], "Pane is dead (signal 9)", "after {set:?}");
        }
    }

    #[test]
    fn a_pane_that_exits_before_its_last_read_is_fed_is_said_dead_after_it() {
        let mut h = with_a_backlog_under("on", true, b"o\x1b[mk");
        let fed = h.pane(0).output.end();
        let mut waiter = h.agent_waiting_after(P0, 2, Some(fed));
        assert!(!h.state.process_exited(P0, PaneExit::Status(0)));
        assert_eq!(exit_of(&h, 0), Some(PaneExit::Status(0)));
        assert_eq!(drain(&mut waiter), [], "its start is not fed yet");
        while h.state.has_backlog() {
            h.state.take_turn();
        }
        assert_eq!(drain(&mut waiter), [wait_exited("k")]);
        assert_eq!(rows(&h, 0)[23], "Pane is dead (status 0)");
    }

    #[test]
    fn off_closes_the_pane_as_before() {
        let mut h = Harness::with_session();
        h.split(0, Axis::LeftRight, false);
        assert!(!h.state.process_exited(P1, PaneExit::Status(1)));
        assert!(h.state.locate(P1).is_none());
    }

    #[test]
    fn a_session_of_dead_panes_lives_on() {
        let (mut h, mut rx) = viewing_remaining("on", "");
        drain(&mut rx);
        assert!(!h.state.process_exited(P0, PaneExit::Status(0)));
        assert!(h.state.sessions.contains_key(&SessionId(0)));
        let detached = ServerMessage::Detached {
            reason: DetachReason::SessionExited,
        };
        assert!(!drain(&mut rx).contains(&detached));
    }

    #[test]
    fn a_dead_pane_forgets_its_process() {
        let (mut h, _rx) = viewing_remaining("on", "");
        *h.foreground.lock().unwrap() = Some("vim".into());
        h.foreground.set_directory("/srv");
        assert!(h.pane(0).handle.probe.is_some());
        h.state.process_exited(P0, PaneExit::Status(0));
        assert!(h.pane(0).handle.probe.is_none());
        let list = Command::ListPanes {
            scope: PaneScope::All,
            fields: PaneFields::ALL,
        };
        let Ok(Outcome::PanesListed { rows, .. }) = h.run(human(1), list) else {
            panic!("a listing");
        };
        assert_eq!((rows[0].pid, rows[0].command.as_deref()), (None, None));
        assert_eq!(rows[0].path, None);
        let otherwise = Binding::SelectPane(PaneTarget::Next);
        let binding = Binding::IfPaneCommand {
            pattern: PanePattern::new(".").unwrap(),
            then: Box::new(Binding::KillPane(None)),
            otherwise: Some(Box::new(otherwise.clone())),
        };
        let focus = h.state.focus(ClientId(1)).unwrap();
        assert_eq!(h.state.resolve_binding(&binding, focus), Some(&otherwise));
    }

    #[test]
    fn a_dead_pane_lets_go_of_its_terminal() {
        let (mut h, _rx) = viewing_remaining("on", "");
        assert!(!h.let_go(0));
        h.state.process_exited(P0, PaneExit::Status(0));
        assert!(h.let_go(0));
    }

    #[test]
    fn a_pane_dead_before_its_last_read_is_fed_lets_go_of_its_terminal_at_once() {
        let mut h = with_a_backlog_under("on", false, b"o\x1b[mk");
        assert!(!h.let_go(0));
        h.state.process_exited(P0, PaneExit::Status(0));
        assert!(h.state.has_backlog(), "its last read is not fed yet");
        assert!(h.let_go(0));
    }

    #[test]
    fn a_dead_pane_follows_its_layout_and_respawns_at_its_size() {
        let (mut h, _rx) = dead_split("on");
        h.assert_follows_its_layout(1);
        let respawn = Command::RespawnPane {
            pane: P1,
            kill: false,
            command: None,
            cwd: None,
        };
        assert!(h.run(human(1), respawn).is_ok());
        let (pane, _, size) = h.last_spawn();
        assert_eq!((pane, size), (P1, h.pane(1).size));
        assert!(h.run(human(1), type_into(1)).is_ok());
        assert_eq!(h.typed(1), [b"x".to_vec()]);
    }

    #[test]
    fn a_start_result_after_the_exit_leaves_the_dead_pane_without_a_process() {
        let (mut h, _rx) = dead_before_its_start();
        assert!(!h.start(P1));
        assert_eq!(exit_of(&h, 1), Some(PaneExit::Status(0)));
        assert!(h.pane(1).handle.probe.is_none());
    }

    #[test]
    fn kill_pane_closes_a_dead_pane() {
        let (mut h, _rx) = dead_split("on");
        assert_closes(&mut h, Command::KillPane { pane: P1 });
    }

    #[test]
    fn a_dead_pane_still_counts_against_the_pane_limit() {
        let (mut h, _rx) = viewing_remaining("on", "pane-limit = 1");
        assert_eq!(h.agent_split(1, 0), P1);
        h.state.process_exited(P1, PaneExit::Status(1));
        let refused = h.run(agent(1), split(0, Axis::LeftRight, false));
        assert_eq!(denied_kind(&refused), Some(CommandKind::SplitPane));
    }

    #[test]
    fn waits_on_a_pane_that_stays_end_exited() {
        let (mut h, _rx) = viewing_remaining("on", "");
        let mut rx2 = h.agent_waiting_on(P0, 2);
        h.state.pane_output(P0, b"so far");
        h.state.process_exited(P0, PaneExit::Status(0));
        assert_eq!(drain(&mut rx2), [wait_exited("so far")]);
        assert!(h.state.pending.is_empty());
        assert!(h.state.locate(PaneId(0)).is_some(), "the pane stays");
    }

    /// Asserts that `cmd`, run by a person, closes `%1`.
    fn assert_closes(h: &mut Harness, cmd: Command) {
        assert_eq!(h.run(human(1), cmd).ok(), Some(Outcome::PaneKilled));
        assert!(h.state.locate(P1).is_none());
    }

    /// A report the server types into `%pane` for its program.
    fn report(pane: u32) -> Command {
        Command::SendInput {
            pane: PaneId(pane),
            bytes: b"\x1b[I".to_vec(),
            typed: false,
        }
    }

    #[test]
    fn a_persons_typing_closes_a_key_mode_dead_pane() {
        let (mut h, _rx) = dead_split("key");
        assert_eq!(failure(h.run(human(1), report(1))), "pane %1 is dead");
        assert!(h.state.locate(P1).is_some(), "a report is not typing");
        assert_closes(&mut h, type_into(1));
    }

    #[test]
    fn typing_into_a_dead_pane_is_refused() {
        let (mut h, _rx) = dead_split("on");
        for cmd in [type_into(1), report(1)] {
            let refused = h.run(human(1), cmd);
            assert!(
                matches!(refused, Err(CommandError::PaneDead(P1))),
                "{refused:?}"
            );
        }
        assert!(h.state.locate(P1).is_some());
        assert_eq!(h.typed(1), [] as [Vec<u8>; 0]);
    }

    #[test]
    fn an_agents_send_keys_never_closes_a_dead_pane() {
        let (mut h, _rx) = viewing_remaining("key", "");
        assert_eq!(h.agent_split(1, 0), P1);
        h.state.process_exited(P1, PaneExit::Status(0));
        assert_eq!(failure(h.run(agent(1), type_into(1))), "pane %1 is dead");
        assert!(h.state.locate(P1).is_some());
    }
}
