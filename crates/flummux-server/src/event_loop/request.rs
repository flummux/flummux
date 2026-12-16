//! How the state task answers each message: client requests and key presses
//! become commands run as the human. Agents' requests are mapped in
//! `agent.rs`.

use flummux_protocol::{ClientMessage, ServerMessage, Size};

use super::agent::AGENT_ONLY;
use super::{Flow, StateMsg, UNATTACHED_SIZE};
use crate::bindings::{Binding, command_for, rename_prompt, search_prompt, send_keys_command};
use crate::command::{Actor, Command, CommandError, Outcome, Requester};
use crate::floating::{ReadSoFar, Renaming, Searching};
use crate::keys::InputAction;
use crate::model::{ClientId, Focus, PaneId};
use crate::outbox;
use crate::pty::PaneEvent;
use crate::state::{Choice, Pick, StartReply, State, TreeTake};

/// What the box on a client's screen did with an input action.
enum Boxed {
    /// Nothing: the action goes on as if no box were up.
    Pass,
    /// The box took it, and it does nothing else.
    Taken,
    /// A tree took the key that chose this line.
    Chose(Choice),
}

/// The failures of one read's actions, kept until every action has run.
#[derive(Default)]
pub(crate) struct Failures {
    /// The last bound key's failure.
    failed_key: Option<CommandError>,
    /// The first busy pane that refused typing.
    refused: Option<PaneId>,
    /// The last other failure to forward typing.
    lost: Option<CommandError>,
}

impl Failures {
    /// Keeps `err`, the failure of `client`'s key when `is_key`, else of its
    /// typing, logging the failure it replaces.
    fn note(&mut self, client: ClientId, err: CommandError, is_key: bool) {
        if is_key {
            if let Some(replaced) = self.failed_key.replace(err) {
                tracing::debug!(%client, "key press failed: {replaced}");
            }
        } else if let (CommandError::PaneBusy(pane), None) = (&err, self.refused) {
            self.refused = Some(*pane);
        } else if let Some(dropped) = self.lost.replace(err) {
            tracing::debug!(%client, "key press failed: {dropped}");
        }
    }

    /// The failure to show on `client`'s screen, the last key's else a busy
    /// pane's refusal, and the failure to return when none is shown, with
    /// the rest logged.
    fn settle(self, client: ClientId) -> (Option<CommandError>, Option<CommandError>) {
        let busy = self.refused.map(CommandError::PaneBusy);
        if let (Some(_), Some(busy)) = (&self.failed_key, &busy) {
            tracing::debug!(%client, "key press failed: {busy}");
        }
        let shown = self.failed_key.or(busy);
        if let (Some(_), Some(lost)) = (&shown, &self.lost) {
            tracing::debug!(%client, "key press failed: {lost}");
        }
        (shown, self.lost)
    }
}

/// [`Flow::Removed`] when a session `ended`, else [`Flow::Continue`].
fn removed_if(ended: bool) -> Flow {
    if ended { Flow::Removed } else { Flow::Continue }
}

/// The actor a client's requests run as.
pub(super) fn human(client: ClientId) -> Actor {
    Actor::Human { client }
}

/// Whether `actions` hold a pasted part of a read.
fn holds_paste_action(actions: &[InputAction]) -> bool {
    actions
        .iter()
        .any(|action| matches!(action, InputAction::Paste { .. }))
}

/// What a key press does.
enum KeyAction {
    /// Runs a command as the person who pressed it.
    Run(Command),
    /// Asks the person for a new name, which only a key can do.
    Prompt(Renaming),
    /// Asks the person for the text of a search, which only a key can do.
    Search(Searching),
    /// Does nothing: the key is unbound or has nothing to run.
    Nothing,
}

/// The reply a client gets for a successful command, if any: only creating
/// a session and attaching to one are answered.
fn reply(outcome: Outcome) -> Option<ServerMessage> {
    match outcome {
        Outcome::SessionCreated { name, .. } => Some(ServerMessage::SessionCreated { name }),
        Outcome::Attached { name, .. } => Some(ServerMessage::Attached { name }),
        _ => None,
    }
}

impl State {
    /// Handles one message. Nothing a client or pane sends can make this
    /// fail: problems are replied to or logged. Every pending reply whose
    /// pane the message closed is then ended, whether a command closed it or
    /// its process exited or failed to start. Then, if no confirmation
    /// prompt is up, the next waiting is put up: an answer, a timeout, a
    /// cancel or a client going is followed by the next prompt once the
    /// message is done, never from inside the ending.
    ///
    /// [`Flow::Stop`] once the state is stopping, whatever stopped it: a
    /// signal, or a `kill-server` from a command line, a key press or an
    /// expired Escape. What the stop queued for the clients, a command
    /// line's reply included, is sent before their connections close.
    pub(super) fn handle(&mut self, msg: StateMsg) -> Flow {
        let flow = self.handle_message(msg);
        self.settle_closed_panes();
        self.ask_next_confirmation();
        if self.is_stopping() { Flow::Stop } else { flow }
    }

    /// Handles one message and returns how the loop goes on, except that a
    /// stop is left to [`State::handle`], which sees it in the state.
    fn handle_message(&mut self, msg: StateMsg) -> Flow {
        match msg {
            StateMsg::ClientConnected { client, tx } => {
                self.add_client(client, tx, UNATTACHED_SIZE);
                Flow::Continue
            }
            StateMsg::ClientRequest { client, msg } => {
                self.client_request(client, msg);
                Flow::Continue
            }
            StateMsg::ClientGone { client } => {
                // Only a removal may end the server: an unregistered client
                // leaving must not stop a server that has just started.
                if !self.has_client(client) {
                    tracing::debug!(%client, "unknown client gone");
                    return Flow::Continue;
                }
                self.remove_client(client);
                Flow::Removed
            }
            StateMsg::Pane(PaneEvent::Output { pane, bytes, next }) => {
                self.pane_read(pane, bytes, next);
                Flow::Continue
            }
            StateMsg::Pane(PaneEvent::Exited { pane, exit }) => {
                removed_if(self.tracking_focus(|state| state.process_exited(pane, exit)))
            }
            StateMsg::PaneStarted { pane, result } => {
                removed_if(self.tracking_focus(|state| state.pane_started(pane, result)))
            }
            StateMsg::OutboxDrained { client } => {
                // The render after every batch offers the owed host modes.
                tracing::trace!(%client, "outbox drained");
                Flow::Continue
            }
            StateMsg::ConnectionEnded => Flow::Continue,
            StateMsg::Tick => {
                self.tick();
                Flow::Continue
            }
            StateMsg::Deadline => {
                self.on_deadline();
                Flow::Continue
            }
            StateMsg::Turn => {
                self.take_turn();
                Flow::Continue
            }
            StateMsg::ConfigLoaded { seq, result } => {
                self.config_loaded(seq, *result);
                Flow::Continue
            }
            StateMsg::WaitSearched(report) => {
                self.wait_searched(report);
                Flow::Continue
            }
            StateMsg::Status(report) => {
                self.status_report(report);
                Flow::Continue
            }
            StateMsg::Shutdown => {
                self.stop_server();
                Flow::Continue
            }
        }
    }

    /// Translates a client request into commands and replies with the
    /// result.
    fn client_request(&mut self, client: ClientId, msg: ClientMessage) {
        // A request can arrive after its client was removed (for example
        // when its outbox was found closed); it must not act for nobody.
        if !self.has_client(client) {
            tracing::debug!(%client, "request from an unknown client ignored");
            return;
        }
        let answered = outbox::is_answered(&msg);
        let result = match msg {
            ClientMessage::AgentHello { origin_pane, name } => {
                Ok(Some(self.agent_hello(client, origin_pane, name)))
            }
            ClientMessage::AgentRequest { id, request } => {
                self.agent_request(client, id, request);
                Ok(None)
            }
            msg if self.agent_actor(client).is_some()
                && !matches!(msg, ClientMessage::Hello { .. }) =>
            {
                Ok(Some(ServerMessage::Error {
                    message: AGENT_ONLY.to_owned(),
                }))
            }
            ClientMessage::Hello { .. } => Ok(Some(ServerMessage::Error {
                message: "unexpected hello: the handshake is already done".to_owned(),
            })),
            ClientMessage::NewSession {
                name,
                command,
                cwd,
                size,
                attach,
            } => self.new_session_request(client, name, command, cwd, size, attach),
            ClientMessage::AttachSession { target, size } => {
                self.attach_request(client, target, size)
            }
            ClientMessage::Input(bytes) => {
                self.client_input(client, &bytes);
                Ok(None)
            }
            ClientMessage::Resize(size) => {
                let size = Size::new(size.cols, size.rows);
                let cmd = Command::ResizeClient { client, size };
                self.dispatch(&human(client), cmd).map(reply)
            }
            ClientMessage::Command { args, pane } => {
                Ok(self.command_line_request(client, &args, pane))
            }
        };
        let reply = match result {
            Ok(reply) => reply,
            Err(err) => Some(ServerMessage::Error {
                message: err.to_string(),
            }),
        };
        match reply {
            Some(msg) if answered => self.answer(client, msg),
            Some(msg @ ServerMessage::Attached { .. }) => {
                self.send_to(client, msg);
                self.send_host_modes(client);
            }
            Some(msg) => self.send_to(client, msg),
            None => {}
        }
    }

    /// Creates a session and, if asked, attaches the client to it. The
    /// session starts at the client's `size` when attaching, else at
    /// `default-size`. The reply is `Attached`, at once, when attaching.
    /// Otherwise the client is owed `SessionCreated`, or the error, once the
    /// session's first pane has started or failed to.
    fn new_session_request(
        &mut self,
        client: ClientId,
        name: Option<String>,
        command: Option<Vec<String>>,
        cwd: Option<std::path::PathBuf>,
        size: Size,
        attach: bool,
    ) -> Result<Option<ServerMessage>, CommandError> {
        let size = Size::new(size.cols, size.rows);
        let cmd = Command::NewSession {
            name,
            command,
            cwd,
            size: if attach { size } else { self.default_size() },
        };
        let outcome = self.dispatch(&human(client), cmd)?;
        let Outcome::SessionCreated {
            session,
            name,
            pane,
        } = outcome
        else {
            return Ok(reply(outcome));
        };
        if !attach {
            self.owe_start_reply(pane, client, StartReply::SessionCreated { name });
            return Ok(None);
        }
        self.attach_request(client, Some(session.to_string()), size)
    }

    /// Records the client's real size, then attaches it, so the session is
    /// sized for it before its first frame.
    fn attach_request(
        &mut self,
        client: ClientId,
        target: Option<String>,
        size: Size,
    ) -> Result<Option<ServerMessage>, CommandError> {
        let size = Size::new(size.cols, size.rows);
        self.dispatch(&human(client), Command::ResizeClient { client, size })?;
        let outcome = self.dispatch(&human(client), Command::AttachClient { client, target })?;
        Ok(reply(outcome))
    }

    /// Takes down the messages, floating boxes, pane numbers and requested
    /// highlights whose time is up, acts on every Escape the clients held that is now due, as if it
    /// had just been typed, and ends every pending reply that is due.
    pub(crate) fn on_deadline(&mut self) {
        self.expire_messages();
        self.expire_floats();
        self.rename_due();
        self.expire_pickers();
        self.mouse_due();
        self.expire_pane_timers();
        self.status_tick();
        self.act_on_due_keys();
        self.settle_due();
    }

    /// Acts on every key the clients held that is now due, as
    /// [`State::client_input`] acts on a read in which nothing more arrived.
    pub(crate) fn act_on_due_keys(&mut self) {
        let now = self.now();
        for client in self.clients_due(now, |entry| entry.keys.deadline()) {
            self.client_input(client, &[]);
        }
    }

    /// Runs one read of `client`'s input, as [`State::run_read`] does,
    /// logging what failed. Under `window-size = "latest"` its session is
    /// fitted to it only once the whole read has been acted on: a click is
    /// placed in the layout the client was shown, not in one refitted to it.
    pub(crate) fn client_input(&mut self, client: ClientId, bytes: &[u8]) {
        if let Err(err) = self.run_read(client, bytes) {
            tracing::debug!(%client, "key press failed: {err}");
        }
        self.fit_to_latest(client);
    }

    /// Decodes one action of `client`'s read of `bytes`, acts on it, then
    /// decodes the next, so that whatever a key changes (a key table, the
    /// focus, copy mode, a box or the pane numbers coming or going) holds
    /// for every key after it, wherever the client's reads happen to split.
    /// The whole read arrived at one moment, however long its commands take.
    ///
    /// A read that held a paste, or began inside one, never lets a key in it
    /// answer or close a box, and once a key ends a box that takes a line of
    /// text or a tree, or ends a box and uncovers another, the keys after it
    /// in the read are swallowed, and what they leave in the decoder is
    /// forgotten with them, as [`State::forget_typed_rest`] forgets it.
    ///
    /// # Errors
    ///
    /// The one failure of the read that [`State::show_failures`] picks, for
    /// the caller to log, never to send back.
    pub(crate) fn run_read(&mut self, client: ClientId, bytes: &[u8]) -> Result<(), CommandError> {
        let now = self.now();
        let mut read = ReadSoFar::new(self.read_holds_paste(client, bytes));
        let mut failures = Failures::default();
        let mut rest = bytes;
        loop {
            let step = self.decode_step(client, rest, now, &mut read);
            read.pasted |= holds_paste_action(&step.actions);
            let swallowed = read.typed_out;
            self.act_on_read(client, step.actions, &mut read, &mut failures);
            if swallowed {
                self.forget_typed_rest(client);
            }
            if step.done {
                break;
            }
            rest = rest.get(step.used..).unwrap_or_default();
        }
        self.show_failures(client, failures)
    }

    /// Acts on what `client`'s input decoded to, in order, as one read.
    /// See [`State::act_on_read`].
    pub(crate) fn act_on(
        &mut self,
        client: ClientId,
        actions: Vec<InputAction>,
    ) -> Result<(), CommandError> {
        let mut read = ReadSoFar::new(holds_paste_action(&actions));
        let mut failures = Failures::default();
        self.act_on_read(client, actions, &mut read, &mut failures);
        self.show_failures(client, failures)
    }

    /// Acts on what `client`'s input decoded to, in order, so bytes typed
    /// after a detach go nowhere. `read` says what the boxes made of the read
    /// they came from so far, whatever part of it `actions` are: whether it
    /// held a paste, and whether a key ended a box so that the rest of the
    /// read is swallowed. The failures of the actions are added to
    /// `failures`, which the caller shows with [`State::show_failures`] once
    /// the whole read has been acted on.
    pub(crate) fn act_on_read(
        &mut self,
        client: ClientId,
        actions: Vec<InputAction>,
        read: &mut ReadSoFar,
        failures: &mut Failures,
    ) {
        for action in actions {
            let Some(focus) = self.focus(client) else {
                continue;
            };
            let result = match self.box_takes(client, &action, read) {
                Boxed::Taken => continue,
                Boxed::Chose(choice) => Some((true, self.run_choice(client, &choice))),
                Boxed::Pass => self.run_action(client, focus, action),
            };
            // A failure must not stop later actions, such as a detach, so
            // the one to report is kept until every action has run.
            if let Some((is_key, Err(err))) = result {
                failures.note(client, err, is_key);
            }
        }
    }

    /// Shows one failure of a read on `client`'s screen: the last bound
    /// key's failure, else a busy pane's refusal of typing. Returns that
    /// failure, else the last other failure to forward typing (a pane that
    /// is gone), for the caller to log, never to send back.
    fn show_failures(&mut self, client: ClientId, failures: Failures) -> Result<(), CommandError> {
        let (shown, lost) = failures.settle(client);
        if let Some(err) = shown {
            self.show_failed_key(client, &err);
            return Err(err);
        }
        lost.map_or(Ok(()), Err)
    }

    /// What the box on `client`'s screen, if any, does with `action`, one of
    /// the actions of `read`: a tree takes it as [`State::tree_takes`] says,
    /// any other box as [`State::float_takes`] says. Once a key has ended a
    /// box so that the rest of the read is swallowed
    /// ([`State::end_float_by_key`]), it is swallowed as `float_takes`
    /// swallows it, whichever box came forward.
    fn box_takes(&mut self, client: ClientId, action: &InputAction, read: &mut ReadSoFar) -> Boxed {
        if read.typed_out && self.float_takes(client, action, read) {
            return Boxed::Taken;
        }
        match self.tree_takes(client, action, read) {
            TreeTake::NotTree if self.float_takes(client, action, read) => Boxed::Taken,
            TreeTake::NotTree | TreeTake::Pass => Boxed::Pass,
            TreeTake::Taken => Boxed::Taken,
            TreeTake::Chose(choice) => Boxed::Chose(choice),
        }
    }

    /// Runs `action` of `client`, who is looking at `focus`: the pane
    /// numbers on its screen take it first, then a mouse or focus report is
    /// handled, and anything else does what it stands for, a key that repeats
    /// opening its repeat window as it runs. Returns whether
    /// it counts as a key, with the result of what it did; `None` when it
    /// did nothing. A digit that picked a pane counts as a key.
    fn run_action(
        &mut self,
        client: ClientId,
        focus: Focus,
        action: InputAction,
    ) -> Option<(bool, Result<(), CommandError>)> {
        if let Some(pick) = self.picker_takes(client, &action) {
            let Pick::Pane(cmd) = pick else {
                return None;
            };
            return Some((true, self.dispatch(&human(client), cmd).map(|_| ())));
        }
        if let InputAction::Key { key, table } = &action {
            self.key_ran(client, key, *table);
        }
        match action {
            InputAction::Mouse(event) => {
                self.mouse(client, event);
                None
            }
            InputAction::Focus(gained) => {
                self.host_focus(client, gained);
                None
            }
            action => {
                let is_key = matches!(action, InputAction::Key { .. });
                let result = self
                    .command_for_action(client, focus, action)
                    .and_then(|key_action| self.run_key_action(client, key_action));
                Some((is_key, result))
            }
        }
    }

    /// Does `action` for `client`: runs the command or opens the prompt.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of the command, or of a prompt for a window or
    /// session that is gone.
    fn run_key_action(&mut self, client: ClientId, action: KeyAction) -> Result<(), CommandError> {
        match action {
            KeyAction::Nothing => Ok(()),
            KeyAction::Run(cmd) => self.dispatch(&human(client), cmd).map(|_| ()),
            KeyAction::Prompt(renaming) => self.open_rename_prompt(client, renaming),
            KeyAction::Search(searching) => self.open_search_prompt(client, searching),
        }
    }

    /// What `action` does when `client` is looking at `focus`.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of a bound key whose `-t` or `-s` target names
    /// nothing.
    fn command_for_action(
        &self,
        client: ClientId,
        focus: Focus,
        action: InputAction,
    ) -> Result<KeyAction, CommandError> {
        match action {
            InputAction::Mouse(_) | InputAction::Focus(_) => Ok(KeyAction::Nothing),
            InputAction::Forward(bytes) | InputAction::Paste { bytes, .. } => {
                Ok(KeyAction::Run(Command::SendInput {
                    pane: focus.pane,
                    bytes,
                    typed: true,
                }))
            }
            InputAction::Key { key, table } => {
                let Some(bound) = self.binding(key, table) else {
                    tracing::trace!(?key, ?table, "key is not bound");
                    return Ok(KeyAction::Nothing);
                };
                let Some(binding) = self.resolve_binding(&bound.binding, focus) else {
                    return Ok(KeyAction::Nothing);
                };
                let aimed = self.aim(binding, focus)?;
                if let Some(renaming) = rename_prompt(binding, aimed) {
                    return Ok(KeyAction::Prompt(renaming));
                }
                if let Some(searching) = search_prompt(binding, aimed) {
                    return Ok(KeyAction::Search(searching));
                }
                let requester = Requester::Attached(client);
                let command = self.command_for_binding(binding, requester, focus)?;
                Ok(command.map_or(KeyAction::Nothing, KeyAction::Run))
            }
        }
    }

    /// The command a resolved `binding` stands for when `requester` is
    /// looking at `focus`, aimed at the focus its `-t` target names, or
    /// `None` when it has nothing to run. Key presses and command lines both
    /// come through here.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of a `-t` or `-s` target that names nothing.
    pub(crate) fn command_for_binding(
        &self,
        binding: &Binding,
        requester: Requester,
        focus: Focus,
    ) -> Result<Option<Command>, CommandError> {
        let current = focus;
        let focus = self.aim(binding, focus)?;
        let pane = focus.pane;
        Ok(match binding {
            Binding::SendPrefix { second } => {
                let byte = if *second {
                    self.prefix2_byte()
                } else {
                    Some(self.prefix_byte())
                };
                byte.map(|byte| Command::SendInput {
                    pane,
                    bytes: vec![byte],
                    typed: true,
                })
            }
            Binding::SendKeys(keys) => self
                .pane_modes(pane)
                .and_then(|modes| send_keys_command(pane, keys, modes)),
            Binding::JoinPane {
                source,
                axis,
                focus: select,
                ..
            } => Some(Command::JoinPane {
                pane: self.source_pane(source.as_ref(), current)?,
                beside: pane,
                axis: *axis,
                focus: *select,
            }),
            Binding::Arrange(arrange) => Some(self.arrange_command(arrange, focus)?),
            Binding::RespawnPane { .. } => self.respawn_command(binding, focus),
            binding => command_for(binding, requester, focus),
        })
    }
}
