//! Replies answered later than their request arrived, such as a pane
//! start's, which waits for the pane's process. Each is held in one registry,
//! [`PendingReplies`], under the [`Ticket`] of the request it answers, and is
//! ended exactly once: by its own event, which finds it by its kind, or by
//! the registry, when its pane closes, when it is due, when the agent
//! cancels it, when its connection goes or when the server stops. An agent
//! may have at most [`MAX_PENDING`] requests waiting at once.
//!
//! Each kind of late reply is one type in its own file under `pending/`
//! that implements [`Awaiting`]. The registry asks each entry for its pane
//! and its deadline and has it answer for itself, so it never matches on
//! kinds and a new kind changes nothing here.

mod confirm;
mod question;
mod reload;
mod start;
mod wait;

use std::any::Any;
use std::fmt;
use std::time::Instant;

use flummux_protocol::AgentReply;

use super::State;
use super::reload::SERVER_EXITED;
use crate::command::{Actor, Command, CommandError};
use crate::model::{ClientId, PaneId};
use crate::policy::Denied;

pub(crate) use confirm::Then;
#[cfg(test)]
pub(crate) use question::ORPHAN_LIMIT;
pub(crate) use question::{Asking, Questions, Waited};
pub(crate) use reload::Reload;
pub(crate) use start::{Start, StartReply};
pub(crate) use wait::{Matcher, WaitReport};

/// The most requests of one agent connection that may wait for their reply.
pub(crate) const MAX_PENDING: usize = 32;

/// Why an entry the policy allowed is ended by a reload whose policy would ask
/// the user about it. It is not asked: the agent calls again to be asked.
const NOW_ASKS: &str =
    "the policy changed and now needs the user's confirmation, so call again to ask them";

/// Why an agent's request is refused before it runs.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PendingError {
    /// A request with this id is still waiting for its reply.
    #[error("request id {0} is already waiting for a reply")]
    IdInUse(u64),
    /// As many of the connection's requests wait as may.
    #[error(
        "too many requests waiting for a reply, at most {MAX_PENDING} at once: \
         cancel one or wait for one to be answered"
    )]
    Full,
}

/// Who a late reply is owed to: a connection, and the request it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ticket {
    /// The connection the request came on.
    pub(crate) client: ClientId,
    /// The request.
    pub(crate) request: RequestId,
}

impl Ticket {
    /// The ticket of request `id` from the agent on `client`.
    pub(crate) fn agent(client: ClientId, id: u64) -> Ticket {
        Ticket {
            client,
            request: RequestId::Agent(id),
        }
    }
}

/// Which request a late reply answers, on its connection. Agents' ids and
/// the registry's are kept apart, so neither can be mistaken for the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestId {
    /// An agent's request, by the id the agent gave it.
    Agent(u64),
    /// A request that came without an id (a command line's command, `new -d`,
    /// `new -P`), by one the registry gave it.
    Server(u64),
}

/// Why the registry ends an entry instead of its own event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// The entry's pane closed.
    PaneClosed(PaneId),
    /// The entry's deadline came.
    Due,
    /// The agent cancelled the request.
    Cancelled,
    /// The connection went, so nothing can be sent.
    Gone,
    /// The server is stopping.
    Stopping,
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            End::PaneClosed(pane) => write!(f, "{pane} closed"),
            End::Due => f.write_str("timed out"),
            End::Cancelled => f.write_str("request cancelled"),
            End::Gone => f.write_str("connection gone"),
            End::Stopping => f.write_str(SERVER_EXITED),
        }
    }
}

/// One kind of late reply. Each kind is one type in its own file under
/// `state/pending/`.
pub(crate) trait Awaiting: Any + Send + fmt::Debug {
    /// The pane whose closing ends this entry with [`End::PaneClosed`].
    fn pane(&self) -> Option<PaneId> {
        None
    }

    /// When this entry is due, ending it with [`End::Due`].
    fn deadline(&self) -> Option<Instant> {
        None
    }

    /// Called once, by `State::deliver_agent_reply` just before it holds an
    /// agent's `Reply::Later` entry: an entry that has work to start with
    /// `state` starts it here. Entries held elsewhere, and an entry held
    /// again, are not begun.
    fn begin(&mut self, _state: &mut State) {}

    /// Answers this entry's request, already taken from the registry, because
    /// of `why`. For [`End::Gone`] the connection is already removed: it
    /// answers nothing and only lets go of what it keeps elsewhere.
    fn end(self: Box<Self>, state: &mut State, ticket: Ticket, why: End);
}

/// Every reply owed later than its request arrived, in arrival order.
#[derive(Debug, Default)]
pub(crate) struct PendingReplies {
    /// The entries, oldest first.
    entries: Vec<(Ticket, Box<dyn Awaiting>)>,
    /// The id the next request without one is given.
    next_server_id: u64,
}

impl PendingReplies {
    /// Whether no reply is owed.
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// A ticket for a request from `client` that came without an id.
    pub(crate) fn server_ticket(&mut self, client: ClientId) -> Ticket {
        let id = self.next_server_id;
        self.next_server_id += 1;
        Ticket {
            client,
            request: RequestId::Server(id),
        }
    }

    /// Whether a request with `ticket` may run: its id is not waiting, and
    /// fewer than `most` of its connection's requests are, if there is such a
    /// bound (there is none for `Cancel` and `WithdrawPrompt`). An entry held
    /// for no request of the agent's, such as the prompt that asks the person
    /// to allow a question, is not counted.
    ///
    /// # Errors
    ///
    /// [`PendingError::IdInUse`] when an entry is held for `ticket`, and
    /// [`PendingError::Full`] when the connection is at the bound.
    pub(crate) fn check(&self, ticket: Ticket, most: Option<usize>) -> Result<(), PendingError> {
        if self.entries.iter().any(|(held, _)| *held == ticket) {
            let (RequestId::Agent(id) | RequestId::Server(id)) = ticket.request;
            return Err(PendingError::IdInUse(id));
        }
        let held = self
            .entries
            .iter()
            .filter(|(held, _)| held.client == ticket.client)
            .filter(|(held, _)| matches!(held.request, RequestId::Agent(_)))
            .count();
        if most.is_some_and(|most| held >= most) {
            return Err(PendingError::Full);
        }
        Ok(())
    }

    /// Holds `entry`, the reply owed to `ticket`, until it is ended.
    pub(crate) fn hold(&mut self, ticket: Ticket, entry: Box<dyn Awaiting>) {
        self.entries.push((ticket, entry));
    }

    /// Takes the first entry, in arrival order, of kind `T` that `wanted` picks.
    pub(crate) fn take_first<T: Awaiting>(
        &mut self,
        wanted: impl Fn(&T) -> bool,
    ) -> Option<(Ticket, Box<T>)> {
        let index = self.entries.iter().position(|(_, entry)| {
            let any: &dyn Any = entry.as_ref();
            any.downcast_ref::<T>().is_some_and(&wanted)
        })?;
        let (ticket, entry) = self.entries.remove(index);
        let any: Box<dyn Any> = entry;
        let Ok(found) = any.downcast::<T>() else {
            tracing::warn!(?ticket, "a pending reply changed kind while taken");
            return None;
        };
        Some((ticket, found))
    }

    /// Takes every entry of kind `T` that `wanted` picks, in arrival order.
    /// `wanted` is asked once of each entry of kind `T`, in that order.
    pub(crate) fn take_each<T: Awaiting>(
        &mut self,
        mut wanted: impl FnMut(&T) -> bool,
    ) -> Vec<(Ticket, Box<T>)> {
        let mut taken = Vec::new();
        for (ticket, entry) in std::mem::take(&mut self.entries) {
            let any: &dyn Any = entry.as_ref();
            if any.downcast_ref::<T>().is_some_and(&mut wanted) {
                let any: Box<dyn Any> = entry;
                if let Ok(found) = any.downcast::<T>() {
                    taken.push((ticket, found));
                } else {
                    tracing::warn!(?ticket, "a pending reply changed kind while taken");
                }
            } else {
                self.entries.push((ticket, entry));
            }
        }
        taken
    }

    /// Every entry of kind `T`, in arrival order, for changing.
    pub(crate) fn each_mut<T: Awaiting>(&mut self) -> impl Iterator<Item = &mut T> {
        self.entries.iter_mut().filter_map(|(_, entry)| {
            let any: &mut dyn Any = entry.as_mut();
            any.downcast_mut::<T>()
        })
    }

    /// The first entry, in arrival order, of kind `T` that `wanted` picks,
    /// left in place.
    pub(crate) fn find_mut<T: Awaiting>(&mut self, wanted: impl Fn(&T) -> bool) -> Option<&mut T> {
        self.each_mut::<T>().find(|found| wanted(found))
    }

    /// The earliest deadline of any entry.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.entries
            .iter()
            .filter_map(|(_, entry)| entry.deadline())
            .min()
    }
}

impl State {
    /// Sends `result` as the reply to agent request `ticket`. A ticket that
    /// is not an agent's is a server bug: logged and dropped.
    pub(crate) fn reply_to_agent(&mut self, ticket: Ticket, result: Result<AgentReply, String>) {
        match ticket.request {
            RequestId::Agent(id) => self.send_agent_reply(ticket.client, id, result),
            RequestId::Server(_) => {
                tracing::warn!(?ticket, "an agent's reply owed to a request not an agent's");
            }
        }
    }

    /// The text of the denial of each command of `asked`, judged for its actor
    /// by the policy now in force, and `None` for one that it plainly allows:
    /// the one a new request would get, or, when it would ask the user, one
    /// that says so ([`NOW_ASKS`]), without asking.
    fn denials(&self, asked: Vec<(Actor, Command)>) -> Vec<Option<String>> {
        let denial = |(actor, cmd)| {
            let denial = match self.authorize(&actor, &cmd) {
                Ok(asks) => asks.first().map(|&kind| {
                    CommandError::Denied(Denied {
                        kind,
                        reason: NOW_ASKS,
                    })
                }),
                Err(denial) => Some(denial),
            };
            denial.map(|denial| denial.to_string())
        };
        asked.into_iter().map(denial).collect()
    }

    /// Judges every entry of kind `T` again, as [`State::denials`] does the
    /// actor and the command `runs` gives for it, and takes, in arrival order,
    /// each that is denied, with the text of the denial.
    fn take_denied<T: Awaiting>(
        &mut self,
        runs: impl Fn(&T) -> (Actor, Command),
    ) -> Vec<(Ticket, Box<T>, String)> {
        let asked: Vec<_> = self
            .pending
            .each_mut::<T>()
            .map(|held| runs(held))
            .collect();
        let mut denials = self.denials(asked).into_iter();
        let mut refused = Vec::new();
        let taken = self.pending.take_each::<T>(|_| {
            let denial = denials.next().flatten();
            refused.extend(denial.clone());
            denial.is_some()
        });
        let denied = taken.into_iter().zip(refused);
        denied
            .map(|((ticket, held), denial)| (ticket, held, denial))
            .collect()
    }

    /// Ends, with [`End::PaneClosed`], every entry whose pane no longer
    /// exists.
    pub(crate) fn settle_closed_panes(&mut self) {
        self.settle(|state, _, entry| {
            let pane = entry.pane()?;
            state
                .locate(pane)
                .is_none()
                .then_some(End::PaneClosed(pane))
        });
    }

    /// Ends, with [`End::Due`], every entry whose deadline has come by the
    /// state's clock, then takes down the questions no call has waited for
    /// long enough.
    pub(crate) fn settle_due(&mut self) {
        let now = self.clock.now();
        self.settle(|_, _, entry| {
            let at = entry.deadline()?;
            (at <= now).then_some(End::Due)
        });
        self.expire_unawaited();
    }

    /// Ends the entry of `ticket`, if one waits, with [`End::Cancelled`].
    pub(crate) fn cancel_request(&mut self, ticket: Ticket) {
        self.settle(|_, held, _| (held == ticket).then_some(End::Cancelled));
    }

    /// Ends, with [`End::Gone`], every entry of `client`, which has been
    /// removed.
    pub(super) fn settle_gone(&mut self, client: ClientId) {
        self.settle(|_, ticket, _| (ticket.client == client).then_some(End::Gone));
    }

    /// Ends every entry left with [`End::Stopping`].
    pub(super) fn settle_stopping(&mut self) {
        self.settle(|_, _, _| Some(End::Stopping));
    }

    /// Ends, in arrival order, every entry `ends` gives a reason to end.
    /// They are all taken out of the registry before the first is ended, so
    /// an entry's [`Awaiting::end`] may hold new entries or read the
    /// registry.
    fn settle(&mut self, ends: impl Fn(&State, Ticket, &dyn Awaiting) -> Option<End>) {
        let any_ends = self
            .pending
            .entries
            .iter()
            .any(|(ticket, entry)| ends(self, *ticket, entry.as_ref()).is_some());
        if !any_ends {
            return;
        }
        let mut ended = Vec::new();
        for (ticket, entry) in std::mem::take(&mut self.pending.entries) {
            match ends(self, ticket, entry.as_ref()) {
                Some(why) => ended.push((ticket, entry, why)),
                None => self.pending.entries.push((ticket, entry)),
            }
        }
        for (ticket, entry, why) in ended {
            entry.end(self, ticket, why);
        }
    }
}

/// A kind of late reply for tests: it ends when its pane closes or at its
/// deadline, and answers an agent's request with why it ended.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct Probe {
    /// The pane whose closing ends it.
    pub(crate) pane: Option<PaneId>,
    /// When it is due.
    pub(crate) deadline: Option<Instant>,
}

#[cfg(test)]
impl Awaiting for Probe {
    fn pane(&self) -> Option<PaneId> {
        self.pane
    }

    fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    fn end(self: Box<Self>, state: &mut State, ticket: Ticket, why: End) {
        if why != End::Gone {
            state.reply_to_agent(ticket, Err(format!("probe: {why}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_protocol::ServerMessage;

    use super::*;
    use crate::clock::Clock;
    use crate::command::Axis;
    use crate::state::harness::{Command, Harness, INPUT_BACKLOG, P1, drain, human, type_into};

    /// What agent request `id` is told when a probe ends because `why`.
    fn probe_reply(id: u64, why: &str) -> ServerMessage {
        ServerMessage::AgentReply {
            id,
            result: Err(format!("probe: {why}")),
        }
    }

    /// Holds a probe that ends when `pane` closes or at `deadline`, as agent
    /// request `id` from client `client`.
    fn hold(h: &mut Harness, client: u64, id: u64, pane: Option<PaneId>, at: Option<Instant>) {
        let probe = Probe { pane, deadline: at };
        let ticket = Ticket::agent(ClientId(client), id);
        h.state.pending.hold(ticket, Box::new(probe));
    }

    #[test]
    fn the_bound_counts_only_the_asking_connections_entries() {
        let mut h = Harness::safe();
        for id in 0..32 {
            hold(&mut h, 2, id, None, None);
        }
        let pending = &h.state.pending;
        let full = pending.check(Ticket::agent(ClientId(2), 32), Some(MAX_PENDING));
        assert_eq!(full, Err(PendingError::Full));
        let cancel = pending.check(Ticket::agent(ClientId(2), 32), None);
        assert_eq!(cancel, Ok(()), "a cancel is not bounded");
        let in_use = pending.check(Ticket::agent(ClientId(2), 5), None);
        assert_eq!(in_use, Err(PendingError::IdInUse(5)));
        let other = pending.check(Ticket::agent(ClientId(3), 5), Some(MAX_PENDING));
        assert_eq!(other, Ok(()), "client 3 holds none");
    }

    #[test]
    fn two_entries_due_at_once_are_both_answered_in_the_order_they_came() {
        let mut h = Harness::safe();
        let mut rx = h.client(2, 80, 24);
        let now = h.clock.now();
        let soon = Some(now + Duration::from_secs(1));
        hold(&mut h, 2, 7, None, soon);
        hold(&mut h, 2, 8, None, soon);
        hold(&mut h, 2, 9, None, Some(now + Duration::from_secs(5)));
        assert_eq!(h.state.next_deadline(), soon);
        h.clock.advance(Duration::from_secs(1));
        h.state.settle_due();
        let due = [probe_reply(7, "timed out"), probe_reply(8, "timed out")];
        assert_eq!(drain(&mut rx), due);
        assert_eq!(h.state.next_deadline(), Some(now + Duration::from_secs(5)));
    }

    #[test]
    fn a_connection_gone_ends_only_its_own_entries_and_sends_nothing() {
        let mut h = Harness::safe();
        let (mut rx2, mut rx3) = (h.client(2, 80, 24), h.client(3, 80, 24));
        hold(&mut h, 2, 1, None, None);
        hold(&mut h, 3, 1, None, None);
        h.state.remove_client(ClientId(2));
        assert_eq!(drain(&mut rx2), []);
        assert_eq!(h.state.pending.entries.len(), 1, "client 3's is held");
        h.state.settle_stopping();
        assert_eq!(drain(&mut rx3), [probe_reply(1, "server exited")]);
        assert!(h.state.pending.is_empty());
    }

    #[test]
    fn stopping_answers_a_start_as_closed_and_every_other_entry_server_exited() {
        let (mut h, _viewer, mut rx2) = Harness::owing_a_start();
        let mut rx3 = h.client(3, 80, 24);
        hold(&mut h, 3, 4, None, None);
        h.state.stop_server();
        let closed = ServerMessage::CommandResult {
            error: Some("%1 was closed before its process started".into()),
            output: String::new(),
        };
        assert_eq!(drain(&mut rx2), [closed]);
        assert_eq!(drain(&mut rx3), [probe_reply(4, "server exited")]);
        assert!(h.state.pending.is_empty());
    }

    #[test]
    fn an_entry_whose_pane_is_killed_is_ended_once() {
        let (mut h, _viewer) = Harness::viewing(INPUT_BACKLOG);
        let mut rx = h.client(2, 80, 24);
        assert_eq!(h.split(0, Axis::LeftRight, false), P1);
        hold(&mut h, 2, 5, Some(P1), None);
        h.run(human(1), Command::KillPane { pane: P1 }).unwrap();
        assert_eq!(drain(&mut rx), [probe_reply(5, "%1 closed")]);
        h.run(human(1), type_into(0)).unwrap();
        assert_eq!(drain(&mut rx), [], "ended once");
        assert!(h.state.pending.is_empty());
    }
}
