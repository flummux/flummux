//! Agent seats: the connections that said hello as an agent, who they are,
//! and the replies their requests get.
//!
//! Taking a seat is connection bookkeeping, like registering a client. It
//! changes nothing in the multiplexer, so it is not a command.

use flummux_protocol::{AgentReply, ServerMessage};

use super::State;
use crate::command::{Actor, Command, CommandError, CommandKind, CommandTarget, Outcome};
use crate::model::{AgentId, AgentSeat, ClientId, PaneId};

/// The most characters of an MCP client's name a label keeps.
const LABEL_CHARS: usize = 32;

/// Why a connection cannot become an agent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum SeatError {
    /// It already is one.
    #[error("this connection is already an agent")]
    AlreadyAgent,
    /// It shows a session, so it is a person's terminal.
    #[error("a client attached to a session cannot become an agent")]
    Attached,
    /// It is not registered.
    #[error("can't find client: {0}")]
    UnknownClient(ClientId),
}

impl State {
    /// Makes `client` an agent with a fresh id. Its origin pane is
    /// `origin_pane` if that pane exists now, and its label is made from the
    /// untrusted `name`.
    ///
    /// # Errors
    ///
    /// [`SeatError`] if `client` is already an agent, is attached to a
    /// session or is not registered. Nothing changes then.
    pub(crate) fn register_agent(
        &mut self,
        client: ClientId,
        origin_pane: Option<u32>,
        name: Option<String>,
    ) -> Result<AgentId, SeatError> {
        let origin_pane = origin_pane
            .map(PaneId)
            .filter(|&pane| self.locate(pane).is_some());
        let entry = self
            .clients
            .get_mut(&client)
            .ok_or(SeatError::UnknownClient(client))?;
        if entry.agent.is_some() {
            return Err(SeatError::AlreadyAgent);
        }
        if entry.attached.is_some() {
            return Err(SeatError::Attached);
        }
        let id = AgentId(self.next_agent);
        self.next_agent += 1;
        let label = label(name);
        tracing::info!(
            agent = %id,
            label = %label,
            origin = origin_pane.map(tracing::field::display),
            "agent connected"
        );
        entry.agent = Some(AgentSeat {
            id,
            origin_pane,
            label,
        });
        Ok(id)
    }

    /// The actor `client`'s requests run as, if it is an agent.
    pub(crate) fn agent_actor(&self, client: ClientId) -> Option<Actor> {
        let seat = self.clients.get(&client)?.agent.as_ref()?;
        Some(Actor::Agent {
            id: seat.id,
            origin_pane: seat.origin_pane,
        })
    }

    /// The label of `agent`, while it is connected.
    pub(crate) fn agent_label(&self, agent: AgentId) -> Option<&str> {
        self.clients
            .values()
            .filter_map(|entry| entry.agent.as_ref())
            .find(|seat| seat.id == agent)
            .map(|seat| seat.label.as_str())
    }

    /// Answers request `id` from the agent on `client`. Every request is
    /// owed exactly one reply, so if this one cannot be queued the agent's
    /// connection is dropped: its closing is the only answer left.
    pub(crate) fn send_agent_reply(
        &mut self,
        client: ClientId,
        id: u64,
        result: Result<AgentReply, String>,
    ) {
        self.send_or_drop(client, ServerMessage::AgentReply { id, result });
    }
}

/// What is logged about one command an agent dispatches.
pub(super) struct AgentAudit {
    agent: AgentId,
    label: String,
    kind: CommandKind,
    target: Option<CommandTarget>,
}

impl State {
    /// What to log about `cmd` if `actor` is an agent, taken before the
    /// command runs, because running it consumes the command.
    pub(super) fn audit(&self, actor: &Actor, cmd: &Command) -> Option<AgentAudit> {
        let Actor::Agent { id, .. } = *actor else {
            return None;
        };
        Some(AgentAudit {
            agent: id,
            label: self.agent_label(id).unwrap_or_default().to_owned(),
            kind: cmd.kind(),
            target: cmd.target(),
        })
    }
}

impl AgentAudit {
    /// Logs the command and how it went: allowed, denied (and why) or failed.
    pub(super) fn log(&self, result: &Result<Outcome, CommandError>) {
        let target = self
            .target
            .map(|target| target.to_string())
            .unwrap_or_default();
        match result {
            Ok(_) => tracing::info!(
                agent = %self.agent, label = %self.label, kind = %self.kind,
                target = %target, "agent command allowed"
            ),
            Err(CommandError::Denied(denied)) => tracing::info!(
                agent = %self.agent, label = %self.label, kind = %self.kind,
                target = %target, denied = %denied.kind, reason = denied.reason,
                "agent command denied"
            ),
            Err(err) => tracing::info!(
                agent = %self.agent, label = %self.label, kind = %self.kind,
                target = %target, error = %err, "agent command failed"
            ),
        }
    }
}

/// What `name` is logged as: only alphanumeric characters, ASCII punctuation
/// and plain spaces are kept and every other character (control characters,
/// bidirectional overrides and other invisible format characters among them)
/// becomes U+FFFD, so a name cannot forge log lines, reorder them or drive a
/// terminal that shows the log. At most [`LABEL_CHARS`] characters are kept.
fn label(name: Option<String>) -> String {
    let name = name.unwrap_or_default();
    name.chars()
        .take(LABEL_CHARS)
        .map(|ch| {
            if ch.is_alphanumeric() || ch.is_ascii_punctuation() || ch == ' ' {
                ch
            } else {
                '\u{FFFD}'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::harness::{Harness, P0, agent, human, split};
    use super::*;
    use crate::command::Axis;
    use crate::pty::INPUT_BACKLOG;
    use crate::testing::capture_info;

    #[test]
    fn label_keeps_only_visible_characters_and_keeps_32() {
        assert_eq!(label(Some("a\nb\x1b[31m".into())), "a\u{FFFD}b\u{FFFD}[31m");
        assert_eq!(
            label(Some("a\u{202E}b\u{200B}c\td".into())),
            "a\u{FFFD}b\u{FFFD}c\u{FFFD}d"
        );
        assert_eq!(
            label(Some("Claude Code 1.0 (x)".into())),
            "Claude Code 1.0 (x)"
        );
        assert_eq!(label(Some("é".repeat(40))), "é".repeat(32));
        assert_eq!(label(None), "");
    }

    #[test]
    fn origin_is_kept_only_if_the_pane_exists() {
        let mut h = Harness::with_session();
        let (inside, outside) = (ClientId(1), ClientId(2));
        let _rxs = [h.client(1, 80, 24), h.client(2, 80, 24)];
        assert_eq!(
            h.state.register_agent(inside, Some(0), None).ok(),
            Some(AgentId(0))
        );
        assert_eq!(
            h.state.register_agent(outside, Some(5), None).ok(),
            Some(AgentId(1))
        );
        let seated = |id, origin_pane| {
            Some(Actor::Agent {
                id: AgentId(id),
                origin_pane,
            })
        };
        assert_eq!(h.state.agent_actor(inside), seated(0, Some(P0)));
        assert_eq!(h.state.agent_actor(outside), seated(1, None));
    }

    #[test]
    fn a_seat_is_found_by_its_agent_and_a_person_has_none() {
        let mut h = Harness::with_session();
        let _rxs = [h.client(1, 80, 24), h.client(2, 80, 24)];
        let named = Some("claude\x07".to_owned());
        h.state.register_agent(ClientId(2), None, named).unwrap();
        assert_eq!(h.state.agent_label(AgentId(0)), Some("claude\u{FFFD}"));
        assert_eq!(h.state.agent_label(AgentId(1)), None);
        assert_eq!(h.state.agent_actor(ClientId(1)), None);
    }

    #[test]
    fn a_reply_that_cannot_be_queued_drops_the_agent() {
        let mut h = Harness::with_session();
        let rx = h.client(1, 80, 24);
        h.state.register_agent(ClientId(1), None, None).unwrap();
        drop(rx);
        let created = Ok(AgentReply::PaneCreated { pane: 0 });
        h.state.send_agent_reply(ClientId(1), 3, created);
        assert!(h.state.render_dirty(), "the agent was dropped");
        assert!(!h.state.has_client(ClientId(1)));
    }

    #[test]
    fn a_queued_reply_keeps_the_agent() {
        let mut h = Harness::with_session();
        let mut rx = h.client(1, 80, 24);
        h.state.register_agent(ClientId(1), None, None).unwrap();
        h.state.send_agent_reply(ClientId(1), 3, Err("no".into()));
        let sent = ServerMessage::AgentReply {
            id: 3,
            result: Err("no".into()),
        };
        assert_eq!(rx.try_recv().ok(), Some(sent));
        assert!(!h.state.render_dirty());
        assert!(h.state.has_client(ClientId(1)));
    }

    /// Runs `cmd` as `actor` and returns the `agent command` lines it logged.
    fn agent_lines(h: &mut Harness, actor: Actor, cmd: Command) -> Vec<String> {
        let (_, lines) = capture_info(|| h.run(actor, cmd));
        lines
            .into_iter()
            .filter(|line| line.contains("agent command"))
            .collect()
    }

    /// Runs `cmd` as `actor`, which must log exactly one `agent command`
    /// line holding every one of `parts`.
    fn assert_logged(h: &mut Harness, actor: Actor, cmd: Command, parts: &[&str]) {
        let lines = agent_lines(h, actor, cmd);
        assert_eq!(lines.len(), 1, "{lines:?}");
        for part in parts {
            assert!(lines[0].contains(part), "{part} in {lines:?}");
        }
    }

    #[test]
    fn agent_commands_are_logged_once_with_their_verdict() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let _rx2 = h.client(2, 80, 24);
        h.state
            .register_agent(ClientId(2), None, Some("cc".into()))
            .unwrap();
        let split_p0 = || split(0, Axis::LeftRight, false);
        let allowed = [
            "agent command allowed",
            "agent=agent 0",
            "label=cc",
            "kind=pane.split",
            "target=%0",
        ];
        assert_logged(&mut h, agent(0), split_p0(), &allowed);
        let reason = "reason=agents may not close a pane they did not create unless allowed in [agents] allow";
        let denied = [
            "agent command denied",
            "kind=pane.kill",
            "target=%0",
            reason,
        ];
        assert_logged(&mut h, agent(0), Command::KillPane { pane: P0 }, &denied);
        let failed = [
            "agent command failed",
            "target=%99",
            "error=can't find pane: %99",
        ];
        assert_logged(&mut h, agent(0), split(99, Axis::LeftRight, false), &failed);
        assert_eq!(
            agent_lines(&mut h, human(1), split_p0()),
            Vec::<String>::new()
        );
        assert_logged(&mut h, agent(9), split_p0(), &["label= "]);
    }
}
