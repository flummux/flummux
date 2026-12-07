//! A synchronous harness for the wire path: a state the test drives through
//! `State::handle` on its own thread, with no task, ticker or timer. Nothing
//! runs between two calls, so whatever a client is told has been queued by
//! the time the call that caused it returns.

use flummux_protocol::{AgentReply, AgentRequest};

use super::*;
use crate::testing::config_from;

/// A state with clients 1 to `n` connected through recording outboxes.
pub(super) struct Wire {
    /// The state, for what a test drives or checks past the wire.
    pub(super) state: State,
    /// The writer ends of the panes the state has started, until the test
    /// takes them.
    pub(super) receivers: Receivers,
    /// The outboxes of clients 1 to `n`, in order.
    outboxes: Vec<OutboxReceiver>,
}

impl Wire {
    /// A state run by `config`, whose panes' input backlogs hold `backlog`
    /// bytes, with clients 1 to `clients` connected.
    pub(super) fn connect(config: ServerConfig, backlog: usize, clients: u64) -> Wire {
        let (mut state, _spawned, receivers, _clock) = fake_state(config, backlog);
        let mut outboxes = Vec::new();
        for n in 1..=clients {
            let (tx, rx) = outbox::recording(OUTBOX);
            outboxes.push(rx);
            let client = ClientId(n);
            state.handle(StateMsg::ClientConnected { client, tx });
        }
        Wire {
            state,
            receivers,
            outboxes,
        }
    }

    /// Like [`Wire::connect`], under the `[agents]` lines `agents` (none for
    /// the defaults).
    pub(super) fn with_agents(agents: &str, backlog: usize, clients: u64) -> Wire {
        let config = config_from(&format!("[agents]\n{agents}\n"));
        Wire::connect(config, backlog, clients)
    }

    /// Has the state handle `msg` from client `n`.
    pub(super) fn request(&mut self, n: u64, msg: ClientMessage) {
        let client = ClientId(n);
        self.state.handle(StateMsg::ClientRequest { client, msg });
    }

    /// Everything queued for client `n` since the last look.
    pub(super) fn queued(&mut self, n: u64) -> Vec<ServerMessage> {
        queued(self.outbox(n))
    }

    /// Has client `n` say hello as an agent started in `origin`. Its welcome
    /// is left queued.
    pub(super) fn hello(&mut self, n: u64, origin: Option<u32>) {
        let hello = ClientMessage::AgentHello {
            origin_pane: origin,
            name: Some("test agent".into()),
        };
        self.request(n, hello);
    }

    /// Sends `request` as request `id` from agent client `n` and returns the
    /// result of the reply, checking it is the one message queued for `n`.
    pub(super) fn ask(
        &mut self,
        n: u64,
        id: u64,
        request: AgentRequest,
    ) -> Result<AgentReply, String> {
        self.request(n, ClientMessage::AgentRequest { id, request });
        match self.queued(n).as_slice() {
            [
                ServerMessage::AgentReply {
                    id: replied,
                    result,
                },
            ] if *replied == id => result.clone(),
            told => panic!("expected one reply to request {id}, got {told:?}"),
        }
    }

    /// The outbox of client `n`.
    fn outbox(&mut self, n: u64) -> &mut OutboxReceiver {
        let index = usize::try_from(n - 1).expect("a small client id");
        &mut self.outboxes[index]
    }
}
