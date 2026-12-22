//! Reloads an agent asked for: the reply to a `source-file`, owed until the
//! file it queued has been read and applied, or has failed. At most the
//! latest reload has entries waiting: a newer `source-file` answers the
//! older ones as superseded, as it tells an older command line.

use flummux_protocol::AgentReply;

use super::{Awaiting, End, Ticket};
use crate::state::State;

/// The reply an agent is owed once the reload in force ends.
#[derive(Debug)]
pub(crate) struct Reload;

impl Reload {
    /// A reload an agent waits for: answered `Done` once the file is
    /// applied, or with why it was not.
    pub(crate) fn agent() -> Box<dyn Awaiting> {
        Box::new(Reload)
    }
}

impl Awaiting for Reload {
    fn end(self: Box<Self>, state: &mut State, ticket: Ticket, why: End) {
        if why != End::Gone {
            state.reply_to_agent(ticket, Err(why.to_string()));
        }
    }
}

impl State {
    /// Answers every agent waiting for a reload with `result`: `Ok` once the
    /// configuration was applied, `Err` with why it was not.
    pub(in crate::state) fn answer_reloads(&mut self, result: &Result<String, String>) {
        for (ticket, _) in self.pending.take_each(|_: &Reload| true) {
            let reply = result.clone().map(|_| AgentReply::Done);
            self.reply_to_agent(ticket, reply);
        }
    }
}
