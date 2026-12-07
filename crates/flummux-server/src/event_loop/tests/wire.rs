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
    /// Every start the fake spawner was asked for.
    spawned: Spawned,
    /// The outboxes of the connected clients, client 1's first.
    outboxes: Vec<OutboxReceiver>,
}

impl Wire {
    /// A state run by `config`, whose panes' input backlogs hold `backlog`
    /// bytes, with clients 1 to `clients` connected.
    pub(super) fn connect(config: ServerConfig, backlog: usize, clients: u64) -> Wire {
        let (state, spawned, receivers, _clock) = fake_state(config, backlog);
        let mut wire = Wire {
            state,
            receivers,
            spawned,
            outboxes: Vec::new(),
        };
        for n in 1..=clients {
            wire.join(n);
        }
        wire
    }

    /// Like [`Wire::connect`], under the `[agents]` lines `agents` (none for
    /// the defaults).
    pub(super) fn with_agents(agents: &str, backlog: usize, clients: u64) -> Wire {
        let config = config_from(&format!("[agents]\n{agents}\n"));
        Wire::connect(config, backlog, clients)
    }

    /// Connects client `n`, the next one, and attaches it to `session` at
    /// [`SIZE`], with what it was sent while attaching taken out.
    pub(super) fn attach(&mut self, n: u64, session: &str) {
        self.join(n);
        self.request(n, attach_session(session, SIZE));
        self.state.render_dirty();
        self.queued(n);
    }

    /// Has the state handle `msg` from client `n`, and returns how the event
    /// loop goes on.
    pub(super) fn request(&mut self, n: u64, msg: ClientMessage) -> Flow {
        let client = ClientId(n);
        self.state.handle(StateMsg::ClientRequest { client, msg })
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

    /// Sends `request` as request `id` from agent client `n`, starts the
    /// panes it queued and returns the result of the reply, checking it is
    /// the one message queued for `n`.
    pub(super) fn ask(
        &mut self,
        n: u64,
        id: u64,
        request: AgentRequest,
    ) -> Result<AgentReply, String> {
        self.request(n, ClientMessage::AgentRequest { id, request });
        self.state.start_queued_panes();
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

    /// Draws what changed and returns the text the bottom row of client
    /// `n`'s newest frame holds, if it holds any, and whether `n` was
    /// detached.
    pub(super) fn shown(&mut self, n: u64) -> (Option<String>, bool) {
        self.state.render_dirty();
        let told = self.queued(n);
        let detached = told
            .iter()
            .any(|msg| matches!(msg, ServerMessage::Detached { .. }));
        let bottom = told.into_iter().rev().find_map(|msg| match msg {
            ServerMessage::Frame(update) => message::bottom(&update)
                .map(|(row, _)| row)
                .filter(|row| !row.trim().is_empty()),
            _ => None,
        });
        (bottom, detached)
    }

    /// How many starts the fake spawner was asked for.
    pub(super) fn started(&self) -> usize {
        self.spawned.lock().unwrap().len()
    }

    /// Connects client `n`, which must be the next one.
    fn join(&mut self, n: u64) {
        assert_eq!(
            usize::try_from(n - 1),
            Ok(self.outboxes.len()),
            "client {n}"
        );
        let (tx, rx) = outbox::recording(OUTBOX);
        self.outboxes.push(rx);
        let client = ClientId(n);
        self.state.handle(StateMsg::ClientConnected { client, tx });
    }

    /// The outbox of client `n`.
    fn outbox(&mut self, n: u64) -> &mut OutboxReceiver {
        let index = usize::try_from(n - 1).expect("a small client id");
        &mut self.outboxes[index]
    }
}
