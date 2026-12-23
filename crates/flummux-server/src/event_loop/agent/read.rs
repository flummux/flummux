//! What an agent reads (issue #18): `CapturePane`, a pane's lines, and
//! `ListSessions`, `ListWindows` and `ListPanes`, the listings that give it
//! the ids its other requests name. Each runs the command the command line
//! runs, so policy and bounds are the same: a read past a bound is refused
//! whole, never cut.
//!
//! `WaitPane` (issue #19), a wait for what a pane prints, runs
//! `Command::WaitPane`, judged as reading the pane as a capture is. Its
//! reply comes later, from the registry of pending replies, once the wait
//! ends, or at once when the pane is already dead.
//!
//! An agent's pane listing always asks for the name of each pane's foreground
//! process, a system call per pane, and never for the directory it is in,
//! which its reply does not hold. The longest listing
//! (4096 panes) holds the server for about 20 ms (measured on an Apple M2,
//! release build).

use flummux_protocol::{
    AgentReply, AgentRequest, PaneInfo, PanesOf, SessionInfo, WindowInfo, WindowsOf,
};

use super::{Reply, unmapped};
use crate::command::{
    Actor, CaptureRange, Command, CommandError, LineBound, Outcome, PaneFields, PaneRow, PaneScope,
    SessionRow, WaitFor, WindowRow, WindowScope,
};
use crate::model::{Focus, PaneExit, PaneId, SessionId, WindowId, hidden_marked};
use crate::state::State;

/// The reply to `request`, a read from `actor`, whose origin pane is
/// `origin`.
///
/// [`route`](super::State::route) hands this only the capture, the three
/// listings and the wait (`WaitPane`). The last arm answers any other
/// request with [`unmapped`], so that the match is exhaustive: `route`
/// never reaches it.
pub(super) fn answer(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    request: AgentRequest,
) -> Reply {
    let aim = Aim { state, origin };
    match request {
        AgentRequest::CapturePane {
            pane,
            start,
            end,
            styles,
        } => {
            let range = CaptureRange {
                start: line(start),
                end: line(end),
            };
            let cmd = aim.pane(pane).map(|pane| Command::CapturePane {
                pane,
                range,
                escapes: styles,
            });
            state.run(actor, cmd, read)
        }
        AgentRequest::ListSessions => state.run(actor, Ok(Command::ListSessions), read),
        AgentRequest::ListWindows { scope } => {
            let cmd = aim
                .windows(scope)
                .map(|scope| Command::ListWindows { scope });
            state.run(actor, cmd, read)
        }
        AgentRequest::ListPanes { scope } => {
            let cmd = aim.panes(scope).map(|scope| Command::ListPanes {
                scope,
                fields: PaneFields::CURRENT_COMMAND,
            });
            state.run(actor, cmd, read)
        }
        AgentRequest::WaitPane {
            pane,
            pattern,
            quiet_ms,
            until_exit,
            timeout_ms,
            after,
        } => {
            let cmd = aim.pane(pane).and_then(|pane| {
                let until = WaitFor::from_wire(pattern, quiet_ms, until_exit, timeout_ms, after)?;
                Ok(Command::WaitPane { pane, until })
            });
            let owner = *actor;
            state.run(actor, cmd, move |state, outcome| {
                wait(state, &owner, outcome)
            })
        }
        request => unmapped(state, actor, origin, request),
    }
}

/// The end of a capture's range `bound` stands for: `None` is the edge of
/// the history or screen.
fn line(bound: Option<i32>) -> LineBound {
    bound.map_or(LineBound::Edge, LineBound::At)
}

/// What an agent's targets stand for: what `None` means depends on the
/// agent's origin pane.
struct Aim<'a> {
    state: &'a State,
    origin: Option<PaneId>,
}

impl Aim<'_> {
    /// The pane `id` names, or the origin pane.
    fn pane(&self, id: Option<u32>) -> Result<PaneId, CommandError> {
        self.state.target(id, self.origin, PaneId, |f| f.pane)
    }

    /// The session `id` names, or the one holding the origin pane.
    fn session(&self, id: Option<u32>) -> Result<SessionId, CommandError> {
        self.state.target(id, self.origin, SessionId, |f| f.session)
    }

    /// The windows `scope` names.
    fn windows(&self, scope: WindowsOf) -> Result<WindowScope, CommandError> {
        match scope {
            WindowsOf::All => Ok(WindowScope::All),
            WindowsOf::Session(id) => self.session(id).map(WindowScope::Session),
        }
    }

    /// The panes `scope` names.
    fn panes(&self, scope: PanesOf) -> Result<PaneScope, CommandError> {
        match scope {
            PanesOf::All => Ok(PaneScope::All),
            PanesOf::Session(id) => self.session(id).map(PaneScope::Session),
            PanesOf::Window(id) => {
                let window = |f: Focus| f.window;
                let target = self.state.target(id, self.origin, WindowId, window);
                target.map(PaneScope::Window)
            }
        }
    }
}

/// The reply to a read: the lines of a capture, each followed by `\n`, or
/// the rows of a listing, each pane's creator named by its label while that
/// agent is connected.
fn read(state: &mut State, outcome: Outcome) -> Result<Reply, Outcome> {
    let reply = match outcome {
        Outcome::PaneCaptured { lines } => AgentReply::Captured {
            text: lines.iter().flat_map(|line| [line, "\n"]).collect(),
        },
        Outcome::SessionsListed { rows } => AgentReply::Sessions {
            sessions: rows.iter().map(session_info).collect(),
        },
        Outcome::WindowsListed { rows, .. } => AgentReply::Windows {
            windows: rows.iter().map(window_info).collect(),
        },
        Outcome::PanesListed { rows, .. } => AgentReply::Panes {
            panes: rows.into_iter().map(|row| pane_info(state, row)).collect(),
        },
        other => return Err(other),
    };
    Ok(Reply::Now(Ok(reply)))
}

/// The reply to a wait: the entry that answers one that began once it ends,
/// or the answer to one that was over as it began.
fn wait(state: &State, actor: &Actor, outcome: Outcome) -> Result<Reply, Outcome> {
    match outcome {
        Outcome::WaitStarted { pane, until, exit } => {
            Ok(Reply::Later(state.wait_entry(actor, pane, until, exit)))
        }
        Outcome::WaitEnded { ended, text, cut } => {
            Ok(Reply::Now(Ok(AgentReply::Waited { ended, text, cut })))
        }
        other => Err(other),
    }
}

/// A count as the wire carries it.
fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// `row` as the wire describes a session.
fn session_info(row: &SessionRow) -> SessionInfo {
    SessionInfo {
        id: row.id.0,
        name: row.name.clone(),
        windows: count(row.windows),
        attached: count(row.attached),
    }
}

/// `row` as the wire describes a window.
fn window_info(row: &WindowRow) -> WindowInfo {
    WindowInfo {
        id: row.id.0,
        session: row.session.id.0,
        index: row.index,
        name: row.name.clone(),
        active: row.active,
        zoomed: row.zoomed,
        panes: count(row.panes),
        size: row.size,
    }
}

/// `row` as the wire describes a pane, with the label `state` has for the
/// agent that created it.
///
/// The title and the foreground command's name are set by the program in
/// the pane, so each control, bidi formatting or zero-width character in
/// them is made U+FFFD ([`hidden_marked`]): an agent's host may show them to
/// a person in a terminal. The command line escapes the same fields its own
/// way, when it formats them.
fn pane_info(state: &State, row: PaneRow) -> PaneInfo {
    let label = row
        .owner
        .and_then(|agent| state.agent_label(agent))
        .map(str::to_owned);
    let (dead_status, dead_signal) = match row.exit {
        Some(PaneExit::Status(status)) => (Some(status), None),
        Some(PaneExit::Signal(signal)) => (None, Some(signal)),
        Some(PaneExit::Unknown) | None => (None, None),
    };
    PaneInfo {
        id: row.id.0,
        window: row.window.id.0,
        session: row.window.session.id.0,
        active: row.active,
        size: row.size,
        title: hidden_marked(row.title),
        command: row.command.map(hidden_marked),
        pid: row.pid,
        history: count(row.history),
        agent: row.owner.map(|agent| agent.0),
        agent_label: label,
        dead: row.exit.is_some(),
        dead_status,
        dead_signal,
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{ServerMessage, Size, write_message};

    use super::super::NO_REPLY;
    use super::*;
    use crate::command::MAX_OUTPUT_BYTES;
    use crate::event_loop::OUTBOX;
    use crate::model::ClientId;
    use crate::outbox;
    use crate::pty::INPUT_BACKLOG;
    use crate::screen::MAX_TITLE_BYTES;
    use crate::state::{Limits, Start};
    use crate::testing::{fake_state, test_config};

    #[test]
    fn a_read_owed_a_start_is_answered_at_once() {
        let (mut state, _spawned, _receivers, _clock) = fake_state(test_config(), INPUT_BACKLOG);
        let (tx, mut rx) = outbox::channel(OUTBOX);
        state.add_client(ClientId(1), tx, Size::new(80, 24));
        let reply = Reply::Later(Start::agent(PaneId(0), AgentReply::Done));
        state.deliver_agent_reply(ClientId(1), 7, reply, true);
        let answer = ServerMessage::AgentReply {
            id: 7,
            result: Err(NO_REPLY.to_owned()),
        };
        assert_eq!(rx.answers_settled(), 0, "queued, not yet taken");
        assert_eq!(rx.try_recv(), Ok(answer));
        assert_eq!(rx.answers_settled(), 1, "settled once taken");
    }

    /// A text of exactly `bytes` bytes.
    fn text(bytes: usize) -> String {
        "x".repeat(bytes)
    }

    /// Writes `reply` as the answer to request `u64::MAX`, which fails if
    /// the message passes the longest one allowed.
    async fn written(reply: AgentReply) {
        let message = ServerMessage::AgentReply {
            id: u64::MAX,
            result: Ok(reply),
        };
        let mut wire = Vec::new();
        write_message(&mut wire, &message)
            .await
            .expect("the largest reply fits a message");
    }

    #[tokio::test]
    async fn the_largest_read_replies_fit_a_message() {
        let rows = Limits::default().listing_rows;
        let pane = PaneInfo {
            id: u32::MAX,
            window: u32::MAX,
            session: u32::MAX,
            active: true,
            size: Size::new(u16::MAX, u16::MAX),
            title: hidden_marked("\u{7f}".repeat(MAX_TITLE_BYTES)),
            command: Some(text(128)),
            pid: Some(u32::MAX),
            history: u32::MAX,
            agent: Some(u64::MAX),
            agent_label: Some(text(128)),
            dead: true,
            dead_status: Some(i32::MIN),
            dead_signal: Some(i32::MIN),
        };
        written(AgentReply::Panes {
            panes: vec![pane; rows],
        })
        .await;
        let window = WindowInfo {
            id: u32::MAX,
            session: u32::MAX,
            index: u32::MAX,
            name: text(128),
            active: true,
            zoomed: true,
            panes: u32::MAX,
            size: Size::new(u16::MAX, u16::MAX),
        };
        written(AgentReply::Windows {
            windows: vec![window; rows],
        })
        .await;
        written(AgentReply::Captured {
            text: text(MAX_OUTPUT_BYTES),
        })
        .await;
    }
}
