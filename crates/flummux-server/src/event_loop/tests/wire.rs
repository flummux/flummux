//! A synchronous harness for the wire path: a state the test drives through
//! `State::handle` on its own thread, with no task, ticker or timer. Nothing
//! runs between two calls, so whatever a client is told has been queued by
//! the time the call that caused it returns.

use flummux_protocol::{AgentReply, AgentRequest};

use super::*;
use crate::command::{Actor, Command};
use crate::event_loop::command_line::activity_listing;
use crate::peer::Lineage;
use crate::start_dir::StartDir;
use crate::state::{Effect, Matcher};
use crate::testing::{config_from, fake_state_running, outsider};

/// A state with clients 1 to `n` connected through recording outboxes.
pub(super) struct Wire {
    /// The state, for what a test drives or checks past the wire.
    pub(super) state: State,
    /// The writer ends of the panes the state has started, until the test
    /// takes them.
    pub(super) receivers: Receivers,
    /// Every start the fake spawner was asked for.
    spawned: Spawned,
    /// The foreground process every pane reports.
    pub(super) foreground: Foreground,
    /// The clock the state reads, which only the test moves.
    pub(super) clock: ManualClock,
    /// The outboxes of the connected clients, client 1's first.
    outboxes: Vec<OutboxReceiver>,
    /// The waits' matchers the state has started, in the order it started
    /// them.
    matchers: Vec<Matcher>,
}

impl Wire {
    /// A state run by `config`, whose panes' input backlogs hold `backlog`
    /// bytes, with clients 1 to `clients` connected.
    pub(super) fn connect(config: ServerConfig, backlog: usize, clients: u64) -> Wire {
        let foreground = Foreground::default();
        let (state, spawned, receivers, clock) =
            fake_state_running(config, backlog, foreground.clone());
        let mut wire = Wire {
            state,
            receivers,
            spawned,
            foreground,
            clock,
            outboxes: Vec::new(),
            matchers: Vec::new(),
        };
        for n in 1..=clients {
            wire.join(n);
        }
        wire
    }

    /// Client 1 alone, attached to a new session whose pane has started,
    /// under the test config.
    pub(super) fn in_session() -> Wire {
        let mut wire = Wire::connect(test_config(), INPUT_BACKLOG, 1);
        wire.request(1, new_session(true));
        wire.state.start_queued_panes();
        wire
    }

    /// Like [`Wire::connect`], under the `[agents]` lines `agents` (none for
    /// the defaults), with the status bar off.
    pub(super) fn with_agents(agents: &str, backlog: usize, clients: u64) -> Wire {
        let config = config_from(&format!(
            "[options]\nstatus = \"off\"\n[agents]\n{agents}\n"
        ));
        Wire::connect(config, backlog, clients)
    }

    /// The same wire with the state held within `limits`.
    pub(super) fn within(mut self, limits: Limits) -> Wire {
        self.state = self.state.with_limits(limits);
        self
    }

    /// Has every pane report `name` as its foreground process.
    pub(super) fn run_in_every_pane(&self, name: &str) {
        *self.foreground.lock().unwrap() = Some(name.into());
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

    /// How many answers to counted requests client `n`'s outbox has settled
    /// ([`OutboxReceiver::answers_settled`]).
    pub(super) fn answers_settled(&self, n: u64) -> u64 {
        self.outboxes[index_of(n)].answers_settled()
    }

    /// What has been typed into `%pane` since the last look.
    pub(super) fn typed(&self, pane: u32) -> Vec<u8> {
        let mut receivers = self.receivers.lock().unwrap();
        let writer = receivers.get_mut(&PaneId(pane)).expect("the pane started");
        writer.take_written()
    }

    /// The texts of the clipboards queued for client `n` since the last look.
    pub(super) fn clipboards(&mut self, n: u64) -> Vec<String> {
        self.queued(n)
            .into_iter()
            .filter_map(|msg| match msg {
                ServerMessage::SetClipboard { text } => Some(text),
                _ => None,
            })
            .collect()
    }

    /// Has client `n` run the command line `line` in `pane` and returns its
    /// error, if any.
    pub(super) fn run(&mut self, n: u64, line: &[&str], pane: Option<u32>) -> Option<String> {
        self.request(n, command(line, pane));
        match self.queued(n).as_slice() {
            [ServerMessage::CommandResult { error, .. }] => error.clone(),
            told => panic!("{line:?}: {told:?}"),
        }
    }

    /// Has client `n` run the command line `line` in no pane and returns
    /// what it printed, checking it succeeded.
    pub(super) fn command_line(&mut self, n: u64, line: &[&str]) -> String {
        self.request(n, command(line, None));
        self.write_listings();
        match self.queued(n).as_slice() {
            [
                ServerMessage::CommandResult {
                    error: None,
                    output,
                },
            ] => output.clone(),
            told => panic!("{line:?}: {told:?}"),
        }
    }

    /// Has client `n` say hello as an agent started in `origin`. Its welcome
    /// is left queued.
    pub(super) fn hello(&mut self, n: u64, origin: Option<u32>) {
        self.request(n, agent::hello(origin, Some("test agent")));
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
    /// `n`'s newest frame holds, if it holds any, and why `n` was detached,
    /// if it was.
    pub(super) fn shown(&mut self, n: u64) -> (Option<String>, Option<DetachReason>) {
        self.state.render_dirty();
        let told = self.queued(n);
        let detached = told.iter().find_map(|msg| match msg {
            ServerMessage::Detached { reason } => Some(reason.clone()),
            _ => None,
        });
        let bottom = told.into_iter().rev().find_map(|msg| match msg {
            ServerMessage::Frame(update) => message::bottom(&update)
                .map(|(row, _)| row)
                .filter(|row| !row.trim().is_empty()),
            _ => None,
        });
        (bottom, detached)
    }

    /// Asserts that each of `clients` was told it detached on request from
    /// the session named `session`.
    #[track_caller]
    pub(super) fn assert_detached_from(&mut self, session: &str, clients: &[u64]) {
        let requested = Some(DetachReason::Requested {
            session: session.into(),
        });
        for &n in clients {
            assert_eq!(self.shown(n).1, requested, "client {n}");
        }
    }

    /// Runs the waits' matchers on this thread, as the event loop would off
    /// the state task, and has the state handle what each reports, until
    /// none has anything left to search. Each matcher searches all that is
    /// queued for it, in the order the matchers started, and then the state
    /// hears their reports in that order.
    pub(super) fn search(&mut self) {
        loop {
            self.matchers.extend(self.state.take_matchers());
            let mut reports = Vec::new();
            for matcher in &mut self.matchers {
                while let Some(chunk) = matcher.try_next() {
                    reports.extend(matcher.search(chunk));
                }
            }
            if reports.is_empty() {
                return;
            }
            for report in reports {
                self.state.handle(StateMsg::WaitSearched(report));
            }
        }
    }

    /// Writes the queued listings of what agents did on this thread, as the
    /// event loop would off the state task, but with each time as its Unix
    /// seconds, and has the state handle each text.
    pub(super) fn write_listings(&mut self) {
        let listing = |effect: &Effect| matches!(effect, Effect::WriteActivity { .. });
        for effect in self.state.take_queued(listing) {
            let Effect::WriteActivity {
                ticket,
                rows,
                dropped,
            } = effect
            else {
                continue;
            };
            let text = activity_listing(&rows, dropped, |time| time.to_string());
            let result = Ok(text);
            self.state
                .handle(StateMsg::ActivityWritten { ticket, result });
        }
    }

    /// Has client `n`, a person, close `pane`.
    pub(super) fn close(&mut self, n: u64, pane: u32) {
        let person = Actor::Human {
            client: ClientId(n),
        };
        let kill = Command::KillPane { pane: PaneId(pane) };
        assert!(self.state.dispatch(&person, kill).is_ok());
    }

    /// Asserts that no reply is held any more.
    pub(super) fn settled(&self) {
        assert!(self.state.pending.is_empty(), "no reply is held");
    }

    /// How many starts the fake spawner was asked for.
    pub(super) fn started(&self) -> usize {
        self.spawned.lock().unwrap().len()
    }

    /// The size each pane the fake spawner started was given, in the order
    /// they started.
    pub(super) fn start_sizes(&self) -> Vec<Size> {
        let spawned = self.spawned.lock().unwrap();
        spawned.iter().map(|(_, _, size)| *size).collect()
    }

    /// The directory each pane the fake spawner started was given, in the
    /// order they started.
    pub(super) fn start_dirs(&self) -> Vec<StartDir> {
        let spawned = self.spawned.lock().unwrap();
        spawned
            .iter()
            .map(|(_, spec, _)| spec.cwd.clone())
            .collect()
    }

    /// The program and arguments each pane the fake spawner started runs, in
    /// the order they started.
    pub(super) fn start_argvs(&self) -> Vec<Vec<String>> {
        let spawned = self.spawned.lock().unwrap();
        spawned
            .iter()
            .map(|(_, spec, _)| spec.argv.clone())
            .collect()
    }

    /// The variables of a client that the pane the fake spawner started last
    /// was given.
    pub(super) fn last_environment(&self) -> Option<ClientEnvironment> {
        let spawned = self.spawned.lock().unwrap();
        let (_, spec, _) = spawned.last().expect("a pane started");
        spec.environment.clone()
    }

    /// Connects client `n`, which must be the next one, from outside every
    /// pane.
    pub(super) fn join(&mut self, n: u64) {
        self.join_from(n, Some(outsider()));
    }

    /// Connects client `n`, which must be the next one, from the process
    /// `peer`, or from one the server cannot identify.
    pub(super) fn join_from(&mut self, n: u64, peer: Option<Lineage>) {
        assert_eq!(index_of(n), self.outboxes.len(), "client {n}");
        let (tx, rx) = outbox::recording(OUTBOX);
        self.outboxes.push(rx);
        let client = ClientId(n);
        self.state
            .handle(StateMsg::ClientConnected { client, tx, peer });
    }

    /// The outbox of client `n`.
    fn outbox(&mut self, n: u64) -> &mut OutboxReceiver {
        &mut self.outboxes[index_of(n)]
    }
}

/// Where client `n`'s outbox is kept: clients are numbered from 1.
fn index_of(n: u64) -> usize {
    n.checked_sub(1)
        .and_then(|index| usize::try_from(index).ok())
        .unwrap_or_else(|| panic!("clients are numbered from 1, not {n}"))
}

#[test]
#[should_panic(expected = "clients are numbered from 1, not 0")]
fn client_zero_is_not_a_client() {
    Wire::connect(test_config(), 0, 1).queued(0);
}
