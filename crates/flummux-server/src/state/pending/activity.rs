//! Listings of what agents did: the reply to a `list-agent-activity`, owed
//! until its text has been written off the state task, since writing a local
//! time reads the time zone.

use flummux_protocol::ServerMessage;

use super::{Awaiting, End, Ticket};
use crate::command::{ActivityRow, Requester};
use crate::model::ClientId;
use crate::state::{Effect, State};

/// The reply a command line is owed once its listing is written: the text,
/// else why there is none. It holds its own ticket, by which the text finds
/// it.
#[derive(Debug)]
struct ActivityListing(Ticket);

impl Awaiting for ActivityListing {
    fn end(self: Box<Self>, state: &mut State, ticket: Ticket, why: End) {
        if why != End::Gone {
            let requester = Requester::Cli(ticket.client);
            state.report(Some(requester), Err(why.to_string()));
        }
    }
}

impl State {
    /// Has the listing of `rows`, for the command line of `client`, written
    /// off the state task, `dropped` entries being gone from the history.
    pub(crate) fn write_activity(
        &mut self,
        client: ClientId,
        rows: Vec<ActivityRow>,
        dropped: u64,
    ) {
        let ticket = self.pending.server_ticket(client);
        let owed = Box::new(ActivityListing(ticket));
        self.pending.hold(ticket, owed);
        self.effects.push(Effect::WriteActivity {
            ticket,
            rows,
            dropped,
        });
    }

    /// Answers the command line of `ticket` with the text of its listing, or
    /// with why it was not written. Nothing happens when the reply is no
    /// longer owed: the client has left, or was told that the server stops.
    pub(crate) fn activity_written(&mut self, ticket: Ticket, result: Result<String, String>) {
        let owed = |held: &ActivityListing| held.0 == ticket;
        if self.pending.take_first(owed).is_none() {
            tracing::debug!(?ticket, "a listing nobody waits for any more dropped");
            return;
        }
        let (error, output) = match result {
            Ok(text) => (None, text),
            Err(why) => (Some(why), String::new()),
        };
        self.answer(
            ticket.client,
            ServerMessage::CommandResult { error, output },
        );
    }
}
