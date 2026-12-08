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
    /// Keeps `pane`, whose process exited, as `dead`. It forgets the
    /// process, whose pid may name another once reaped, ends the update its
    /// screen held, since nothing will end it now, and writes
    /// [`dead_line`], cut to the pane's width, on the bottom row once the
    /// screen has scrolled up one row, in default colours, with the whole
    /// screen as the scroll region and origin mode off. Every wait on the
    /// pane then ends, as nothing will print in it again.
    pub(super) fn keep_dead(&mut self, pane: PaneId, dead: Dead) {
        let Ok((session, found)) = self.pane_in_session_mut(pane) else {
            tracing::debug!(%pane, "exit of an unknown pane ignored");
            return;
        };
        found.life = Life::Dead(dead);
        found.handle.probe = None;
        found.screen.release_sync();
        found.sync_since = None;
        let size = found.screen.size();
        let line: String = dead_line(dead.exit)
            .chars()
            .take(usize::from(size.cols))
            .collect();
        let rows = size.rows;
        let written = format!("\x1b[r\x1b[?6l\x1b[{rows};1H\n\r\x1b[0m{line}");
        found.screen.feed(written.as_bytes());
        self.mark_dirty(session);
        self.end_waits_on_exit(pane);
    }

    /// Types `bytes` into `pane` for `actor`, as [`State::type_input`]
    /// does, `typed` when it is input rather than a report the server makes
    /// for the pane's program. A dead pane refuses them, unless it was kept
    /// in a key mode and a person typed them: then it closes.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneDead`] for a dead pane that does not close, and
    /// the errors of writing to a live pane.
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
            return Err(CommandError::PaneDead(pane));
        }
        self.type_input(actor, pane, bytes, typed)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_config::RemainOnExit;
    use flummux_protocol::{AgentReply, DetachReason, ServerMessage, Size, WaitEnd};

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, agent, denied_kind, drain, human, split, type_into,
    };
    use super::*;
    use crate::bindings::{Binding, PanePattern};
    use crate::command::{
        Axis, CaptureRange, CommandError, CommandKind, Outcome, PaneFields, PaneScope, PaneTarget,
        WaitFor,
    };
    use crate::model::{ClientId, Life, PaneId, SessionId};
    use crate::outbox::OutboxReceiver;
    use crate::state::Ticket;
    use crate::testing::config_from;

    /// Client 1 (80x24) viewing session `a` (`$0`, holding `%0`) under
    /// `remain-on-exit = "{mode}"` and the `[agents]` lines `agents`.
    fn viewing_under(mode: &str, agents: &str) -> (Harness, OutboxReceiver) {
        let toml = format!("[options]\nremain-on-exit = \"{mode}\"\n[agents]\n{agents}\n");
        Harness::viewing_configured(config_from(&toml), INPUT_BACKLOG, Size::new(80, 24))
    }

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
        match &h.pane(pane).life {
            Life::Dead(dead) => Some(dead.exit),
            Life::Live => None,
        }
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
        let (mut h, _rx) = viewing_under("on", "");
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
    fn off_closes_the_pane_as_before() {
        let mut h = Harness::with_session();
        h.split(0, Axis::LeftRight, false);
        assert!(!h.state.process_exited(P1, PaneExit::Status(1)));
        assert!(h.state.locate(P1).is_none());
    }

    #[test]
    fn a_session_of_dead_panes_lives_on() {
        let (mut h, mut rx) = viewing_under("on", "");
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
        let (mut h, _rx) = viewing_under("on", "");
        *h.foreground.lock().unwrap() = Some("vim".into());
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
    fn a_start_result_after_the_exit_leaves_the_dead_pane_without_a_process() {
        let (mut h, _rx) = viewing_under("on", "");
        h.holding_starts();
        assert_eq!(h.split(0, Axis::LeftRight, false), P1);
        h.state.process_exited(P1, PaneExit::Status(0));
        assert!(!h.start(P1));
        assert_eq!(exit_of(&h, 1), Some(PaneExit::Status(0)));
        assert!(h.pane(1).handle.probe.is_none());
    }

    #[test]
    fn kill_pane_closes_a_dead_pane() {
        let (mut h, _rx) = viewing_under("on", "");
        h.split(0, Axis::LeftRight, false);
        h.state.process_exited(P1, PaneExit::Status(0));
        let killed = h.run(human(1), Command::KillPane { pane: P1 });
        assert_eq!(killed.ok(), Some(Outcome::PaneKilled));
        assert!(h.state.locate(P1).is_none());
    }

    #[test]
    fn a_dead_pane_still_counts_against_the_pane_limit() {
        let (mut h, _rx) = viewing_under("on", "pane-limit = 1");
        assert_eq!(h.agent_split(1, 0), P1);
        h.state.process_exited(P1, PaneExit::Status(1));
        let refused = h.run(agent(1), split(0, Axis::LeftRight, false));
        assert_eq!(denied_kind(&refused), Some(CommandKind::SplitPane));
    }

    #[test]
    fn waits_on_a_pane_that_stays_end_exited() {
        let (mut h, _rx) = viewing_under("on", "");
        let mut rx2 = h.client(2, 80, 24);
        let until = WaitFor {
            pattern: None,
            quiet: None,
            until_exit: false,
            timeout: Duration::from_secs(30),
        };
        let entry = h.state.wait_entry(&agent(1), P0, until, None);
        h.state.pending.hold(Ticket::agent(ClientId(2), 9), entry);
        h.state.pane_output(P0, b"so far");
        h.state.process_exited(P0, PaneExit::Status(0));
        let waited = AgentReply::Waited {
            ended: WaitEnd::Exited,
            text: "so far".to_owned(),
            cut: false,
        };
        let told = ServerMessage::AgentReply {
            id: 9,
            result: Ok(waited),
        };
        assert_eq!(drain(&mut rx2), [told]);
        assert!(h.state.pending.is_empty());
        assert!(h.state.locate(PaneId(0)).is_some(), "the pane stays");
    }

    /// `%1`, split off `%0` and kept dead under `remain-on-exit = "{mode}"`,
    /// with client 1 viewing them. The receiver is client 1's outbox.
    fn dead_split(mode: &str) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = viewing_under(mode, "");
        assert_eq!(h.split(0, Axis::LeftRight, false), P1);
        h.state.process_exited(P1, PaneExit::Status(0));
        (h, rx)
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
        let reported = h.run(human(1), report(1));
        assert!(
            matches!(reported, Err(CommandError::PaneDead(P1))),
            "{reported:?}"
        );
        assert!(h.state.locate(P1).is_some(), "a report is not typing");
        let typed = h.run(human(1), type_into(1));
        assert_eq!(typed.ok(), Some(Outcome::PaneKilled));
        assert!(h.state.locate(P1).is_none());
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
        assert_eq!(CommandError::PaneDead(P1).to_string(), "pane %1 is dead");
    }

    #[test]
    fn an_agents_send_keys_never_closes_a_dead_pane() {
        let (mut h, _rx) = viewing_under("key", "");
        assert_eq!(h.agent_split(1, 0), P1);
        h.state.process_exited(P1, PaneExit::Status(0));
        let refused = h.run(agent(1), type_into(1));
        assert!(
            matches!(refused, Err(CommandError::PaneDead(P1))),
            "{refused:?}"
        );
        assert!(h.state.locate(P1).is_some());
    }
}
