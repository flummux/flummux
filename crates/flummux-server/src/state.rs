//! The server's state and the one place it changes: [`State::dispatch`].

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use flummux_config::WindowSize;
use flummux_protocol::{HostColors, Size};

use crate::buffers::Buffers;
use crate::clock::Clock;
use crate::command::{
    ActivityRow, Actor, Command, CommandError, CommandKind, MAX_OUTPUT_BYTES, Outcome,
};
use crate::floating::Boxes;
use crate::format::UserValues;
use crate::job::JobStart;
use crate::keys::{PrefixDecoder, Taker};
use crate::model::{
    ClientEntry, ClientId, FrameOffsets, History, HostModesSent, Pane, PaneId, Session, SessionId,
    Window, WindowId,
};
use crate::outbox::OutboxSender;
use crate::peer::Lineage;
use crate::pty::{INPUT_BACKLOG, PaneSpawner, PaneStart, ProcessProbe};
use crate::screen::{FEED_BUDGET, MouseReport};
use crate::settings::{ConfigLoader, ServerConfig};

/// The limits on what one pane, read or listing may take. A test may shrink
/// them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    /// Cells of output fed to a pane in one turn.
    pub(crate) feed_budget: usize,
    /// Bytes of writes that may queue for one pane before it is busy.
    pub(crate) input_backlog: usize,
    /// Bytes of text one read may print.
    pub(crate) output_bytes: usize,
    /// Cells, lines times columns, one capture may read.
    pub(crate) capture_cells: usize,
    /// Rows one listing may have.
    pub(crate) listing_rows: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            feed_budget: FEED_BUDGET,
            input_backlog: INPUT_BACKLOG,
            output_bytes: MAX_OUTPUT_BYTES,
            capture_cells: CAPTURE_CELLS,
            listing_rows: MAX_LISTING_ROWS,
        }
    }
}

mod activity;
mod agent_history;
mod agent_state;
mod agents;
mod aim;
mod arrange;
mod authorize;
mod bells;
mod buffers;
mod capture;
mod clipboard;
mod copy_mode;
mod dead;
mod describe;
mod environment;
mod events;
mod floating;
mod focus;
#[cfg(test)]
mod harness;
mod highlight;
mod host_colors;
mod join;
mod kill;
mod launch;
mod layouts;
mod mouse;
mod naming;
mod notices;
mod notifications;
mod options;
mod output;
mod panes;
mod pending;
mod picker;
mod prompt;
mod reads;
mod reload;
mod rename;
mod respawn;
mod respawn_check;
mod sender;
mod sessions;
mod sizing;
mod spawn;
mod status;
mod tree;
mod unattached;
mod warnings;
mod windows;

use agent_history::AgentHistory;
#[cfg(test)]
pub(crate) use agent_history::{AgentEvent, EntryResult};
pub(crate) use authorize::Confirmed;
use capture::CAPTURE_CELLS;
use highlight::HighlightLog;
use output::Backlog;
pub(crate) use pending::{
    Asking, Awaiting, MAX_PENDING, Matcher, PendingReplies, Questions, Reload, Start, StartReply,
    Then, Ticket, WaitReport, Waited,
};
#[cfg(test)]
pub(crate) use pending::{ORPHAN_LIMIT, Probe};
use reads::MAX_LISTING_ROWS;
pub(crate) use sessions::is_safe_name;
pub(crate) use status::{StatusReport, StatusWork};
use tree::Listings;

/// Work the state needs the event loop to do, because the state itself never
/// waits: not on the disk, the time zone included, not on a process
/// starting, and not on a search.
#[derive(Debug)]
pub(crate) enum Effect {
    /// Load the configuration on a blocking task, then report back with
    /// `StateMsg::ConfigLoaded` carrying the same `seq`.
    LoadConfig {
        /// Which request this is: only the latest one's result is used.
        seq: u64,
        /// What loads it.
        loader: ConfigLoader,
    },
    /// Start this pane's process on a blocking task, then report back with
    /// `StateMsg::PaneStarted`. The pane is already in its window.
    StartPane(PaneStart),
    /// Check on a blocking task that a process can start in this directory,
    /// then report back with `StateMsg::DirectoryChecked` carrying the same
    /// `pane` and `id`.
    CheckDirectory {
        /// The pane to be respawned there.
        pane: PaneId,
        /// Which check this is: a respawn waits for one alone.
        id: u64,
        /// The directory.
        dir: PathBuf,
    },
    /// Run this wait's matcher, each search on a blocking task, reporting
    /// back with `StateMsg::WaitSearched`, until its wait ends or it
    /// matches.
    Match(Matcher),
    /// Write the listing of these rows, with their local times, on a blocking
    /// task, then report back with `StateMsg::ActivityWritten` carrying the
    /// same `ticket`.
    WriteActivity {
        /// The request the text answers.
        ticket: Ticket,
        /// The rows, oldest first.
        rows: Vec<ActivityRow>,
        /// How many entries were dropped from the history.
        dropped: u64,
    },
    /// Run this notification command as a task. Nothing is reported back.
    Notify(JobStart),
    /// Read the system's time zone on a blocking task for the view of what
    /// agents did on this client's screen, then report back with
    /// `StateMsg::ZoneRead`.
    ReadZone(ClientId),
    /// Do this status bar work on a task of its own, reporting back with
    /// `StateMsg::Status`.
    Status(StatusWork),
}

/// What a person's yes lets through when a command runs: the kinds they were
/// asked about, and which client answered.
#[derive(Debug, Clone, Copy)]
struct Grant<'a> {
    /// The kinds the person confirmed.
    kinds: &'a [CommandKind],
    /// The client that confirmed them.
    by: ClientId,
}

/// Where a pane lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PaneLoc {
    /// The session that owns it.
    session: SessionId,
    /// The window it is in.
    window: WindowId,
}

/// Everything the server knows: sessions, clients and how to start panes.
pub(crate) struct State {
    sessions: BTreeMap<SessionId, Session>,
    clients: HashMap<ClientId, ClientEntry>,
    config: ServerConfig,
    spawner: Arc<dyn PaneSpawner>,
    pane_env: Vec<(String, String)>,
    next_pane: u32,
    next_window: u32,
    next_session: u32,
    next_agent: u64,
    /// What agents did, for as long as the server runs.
    pub(crate) agent_history: AgentHistory,
    /// Sessions in the order a person last created or attached them, most
    /// recent last, so an attach that names no session picks the most recent
    /// one still alive. A session an agent creates starts least recent.
    usage: Vec<SessionId>,
    /// Clients to drop at the end of the current event: their connection
    /// closed, or a message ending their attachment could not be queued.
    gone: Vec<ClientId>,
    /// How many ticks the state has counted: what steps highlight pulses,
    /// which end by `clock` at the latest.
    tick: u64,
    /// Where the time comes from: of input's arrival, of timers and of a
    /// session's last use.
    clock: Box<dyn Clock>,
    /// When each agent started its latest highlights.
    highlights: HighlightLog,
    /// What loads the configuration: the server's own source, home and shell.
    reload: ConfigLoader,
    /// Work for the event loop, queued by commands.
    effects: Vec<Effect>,
    /// How many reloads have been requested; the latest is the one in force.
    reloads_issued: u64,
    /// How many directory checks have been queued: the last one's id.
    directory_checks: u64,
    /// The latest reload, until its result arrives.
    pending_reload: Option<reload::PendingReload>,
    /// What the configuration the server started with warns about, until
    /// the first client attaches or a reload replaces the configuration.
    start_warnings: Vec<String>,
    /// The output read from panes and not yet fed, in the order the panes'
    /// turns come. At most one per pane.
    backlogs: VecDeque<Backlog>,
    /// The bounds on a pane's input and output, a read and a listing.
    limits: Limits,
    /// Every reply owed later than its request arrived.
    pub(crate) pending: PendingReplies,
    /// How many waits' matchers have been started: the last one's number.
    matchers_started: u64,
    /// How many times a client has been used, by typing or attaching: each
    /// use stamps the client with the count, so the highest stamp is the
    /// client used most recently.
    touches: u64,
    /// The number the next confirmation prompt is given.
    next_prompt: u64,
    /// The questions agents asked, and the results they have not taken.
    pub(crate) questions: Questions,
    /// Set by [`State::stop_server`]: the event loop stops after the message
    /// that set it.
    stopping: bool,
    /// The paste buffers, which outlive every session and client.
    buffers: Buffers,
    /// The windows whose panes rang a bell since the last render, each once,
    /// with their sessions.
    rung: Vec<(SessionId, WindowId)>,
    /// Whether a command ran since the last render, so every tree on show
    /// is drawn again, even when its rows are as they were: a command can
    /// change what a tree draws beyond its rows, such as a user option its
    /// format reads. The view of what agents did, over a tree, reads none.
    pub(crate) trees_stale: bool,
    /// The rows the trees on show were last drawn from. A tree is drawn again
    /// when its own rows differ, whatever changed them, as it is when a pane
    /// it previews has changed ([`State::preview_is_stale`]).
    trees_drawn_from: Listings,
    /// What the status bar keeps between renders.
    status: status::StatusState,
}

impl State {
    /// An empty state run by `config`. `pane_env` is added to every pane's
    /// environment, and `reload` is what `source-file` loads with.
    pub(crate) fn new(
        config: ServerConfig,
        spawner: Arc<dyn PaneSpawner>,
        pane_env: Vec<(String, String)>,
        clock: Box<dyn Clock>,
        reload: ConfigLoader,
    ) -> State {
        State {
            sessions: BTreeMap::new(),
            clients: HashMap::new(),
            config,
            spawner,
            pane_env,
            next_pane: 0,
            next_window: 0,
            next_session: 0,
            next_agent: 0,
            agent_history: AgentHistory::default(),
            usage: Vec::new(),
            gone: Vec::new(),
            tick: 0,
            clock,
            highlights: HighlightLog::default(),
            reload,
            effects: Vec::new(),
            reloads_issued: 0,
            directory_checks: 0,
            pending_reload: None,
            start_warnings: Vec::new(),
            backlogs: VecDeque::new(),
            limits: Limits::default(),
            pending: PendingReplies::default(),
            matchers_started: 0,
            touches: 0,
            next_prompt: 0,
            questions: Questions::default(),
            stopping: false,
            buffers: Buffers::default(),
            rung: Vec::new(),
            trees_stale: false,
            trees_drawn_from: Listings::new(),
            status: status::StatusState::default(),
        }
    }

    /// This state with the limits `limits` in place of the real ones, so a
    /// test can watch a read fed over several turns, fill an input backlog
    /// or pass the bounds on what a read prints, what a capture reads and
    /// how many rows a listing has.
    #[cfg(test)]
    pub(crate) fn with_limits(mut self, limits: Limits) -> State {
        self.limits = limits;
        self
    }

    /// The most bytes of text one read may print.
    pub(crate) fn output_bytes(&self) -> usize {
        self.limits.output_bytes
    }

    /// The user options that formats showing something of `session` read: its
    /// own over the configuration's, or the configuration's alone once it
    /// has gone.
    pub(crate) fn user_values(&self, session: SessionId) -> UserValues<'_> {
        let own = self.sessions.get(&session).map(|s| s.options.user());
        UserValues::new(&self.config.user_options, own)
    }

    /// Runs `cmd` on behalf of `actor`, once `State::authorize` has let it
    /// through, so that no front end can change state without being checked.
    /// Whatever the result, every pending reply whose pane is now gone is
    /// ended. Every command an agent runs is logged here, once, with its
    /// verdict, and noted in the history of what agents did, unless it is
    /// still to be confirmed.
    ///
    /// # Errors
    ///
    /// [`CommandError`] if policy refuses the actor or the command cannot be
    /// carried out. Unknown ids are errors, never panics. A command the
    /// policy asks the user about is handed back, unrun, as
    /// [`CommandError::NeedsConfirmation`].
    pub(crate) fn dispatch(
        &mut self,
        actor: &Actor,
        cmd: Command,
    ) -> Result<Outcome, CommandError> {
        self.dispatch_granted(actor, cmd, None)
    }

    /// [`Self::dispatch`]es `commands` in order on behalf of `actor`, and
    /// gives the outcome of the last, or `None` when there are none.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of the first that fails, after which none runs.
    pub(crate) fn dispatch_all(
        &mut self,
        actor: &Actor,
        commands: Vec<Command>,
    ) -> Result<Option<Outcome>, CommandError> {
        let mut last = None;
        for cmd in commands {
            last = Some(self.dispatch(actor, cmd)?);
        }
        Ok(last)
    }

    /// [`Self::dispatch`], with the asks `grant` covers let through. An
    /// agent's command is noted in the history before what it closed is
    /// settled, so what that ends comes after it.
    fn dispatch_granted(
        &mut self,
        actor: &Actor,
        cmd: Command,
        grant: Option<Grant<'_>>,
    ) -> Result<Outcome, CommandError> {
        let audit = self.audit(actor, &cmd, grant.map(|grant| grant.by));
        self.trees_stale = true;
        let result = self.tracking_focus(|state| {
            state.permit(actor, &cmd, grant)?;
            state.execute(actor, grant, cmd)
        });
        if let Some(audit) = audit {
            audit.log(&result);
            if let Some(event) = audit.event(&result) {
                self.note_agent(actor.agent(), event);
            }
        }
        self.status.stale = true;
        self.settle_closed_panes();
        self.end_hidden_gestures();
        result
    }

    /// Carries out `cmd` for `actor`, whom the policy has let run it.
    fn execute(
        &mut self,
        actor: &Actor,
        grant: Option<Grant<'_>>,
        cmd: Command,
    ) -> Result<Outcome, CommandError> {
        match cmd {
            Command::NewSession {
                name,
                command,
                cwd,
                size,
            } => self.new_session(actor, name, command, cwd, size),
            Command::AttachClient { client, session } => self.attach_client(client, session),
            Command::DetachClient { client, .. } => self.detach_client(client),
            Command::ResizeClient { client, size } => self.resize_client(client, size),
            Command::SendInput { pane, bytes, typed } => self.type_into(actor, pane, bytes, typed),
            Command::SplitPane { pane, .. } | Command::RespawnPane { pane, .. } => {
                self.execute_launch(actor, pane, cmd)
            }
            Command::HighlightPane { pane, duration_ms } => {
                self.highlight_pane(actor, pane, duration_ms)
            }
            Command::NewWindow { session, .. } => self.new_window(actor, session, cmd),
            Command::SelectWindow { session, target } => self.select_window(session, target),
            Command::SelectPane {
                window,
                origin,
                target,
            } => self.select_pane(window, origin, target),
            Command::ResizePane {
                pane,
                direction,
                cells,
            } => self.resize_pane(pane, direction, cells),
            Command::ZoomPane { window, pane } => self.zoom_pane(window, pane),
            Command::SelectLayout { window, choice } => self.select_layout(window, choice),
            Command::SwapPane { pane, with, focus } => self.swap_panes(pane, with, focus),
            Command::RotateWindow { window, down } => self.rotate_window(window, down),
            Command::KillPane { pane } => self.kill_pane(pane),
            Command::BreakPane { pane, to, focus } => self.break_pane(pane, to, focus),
            Command::JoinPane {
                pane,
                beside,
                axis,
                focus,
            } => self.join_pane(pane, beside, axis, focus),
            Command::ScrollPane { pane, lines } => self.scroll_pane(pane, lines),
            Command::DisplayMessage { client, .. }
            | Command::DisplayPanes { client }
            | Command::ChooseTree { client, .. } => self.execute_display(actor, client, cmd),
            Command::SourceFile { path, requester } => self.source_file(path.as_deref(), requester),
            Command::KillSession { session } => self.kill_session(session),
            Command::KillWindow { window } => self.kill_window(window),
            Command::RenameSession { session, name } => self.rename_session(session, name),
            Command::RenameWindow { window, name } => self.rename_window(window, name),
            Command::SetOption {
                session,
                name,
                value,
            } => self.set_option(actor, grant, session, &name, value),
            Command::KillServer => Ok(self.kill_server()),
            Command::SwitchClient { client, table } => self.switch_client(client, &table),
            Command::PromptUser(_) | Command::ReportState { .. } => self.agent_only(actor, &cmd),

            Command::ListSessions
            | Command::ListWindows { .. }
            | Command::ListPanes { .. }
            | Command::HasSession { .. }
            | Command::ListAgentActivity { .. }
            | Command::CapturePane { .. }
            | Command::WaitPane { .. } => self.execute_read(cmd),

            Command::SetBuffer { .. }
            | Command::RenameBuffer { .. }
            | Command::DeleteBuffer { .. }
            | Command::ListBuffers
            | Command::PasteBuffer { .. } => self.execute_buffer(actor, cmd),
            Command::EnterCopyMode { pane, .. }
            | Command::CopyModeAction { pane, .. }
            | Command::CopyModeAt { pane, .. }
            | Command::CopyModeSearch { pane, .. } => self.execute_copy_mode(actor, pane, &cmd),
        }
    }

    /// Registers a connected client. The event loop passes
    /// `default-size` and sends `ResizeClient` with the size of the client's
    /// terminal before attaching it.
    pub(crate) fn add_client(&mut self, id: ClientId, tx: OutboxSender, size: Size) {
        self.clients.insert(
            id,
            ClientEntry {
                tx,
                size: Size::new(size.cols, size.rows),
                host_colors: HostColors::default(),
                environment: None,
                attached: None,
                needs_full: true,
                host_modes: HostModesSent::Current {
                    mouse: MouseReport::Off,
                    focus_events: false,
                },
                last_frame: None,
                offsets: FrameOffsets::default(),
                title: None,
                keys: PrefixDecoder::default(),
                message: None,
                boxes: Boxes::default(),
                picker: None,
                pickers_shown: 0,
                grab: None,
                clicks: None,
                waiting_copy: None,
                host_focused: None,
                paste_taker: Taker::default(),
                agent: None,
                peer: None,
                touched: 0,
            },
        );
    }

    /// Records the process behind a client's connection, which decides
    /// whether its command line is an agent's.
    pub(crate) fn set_peer(&mut self, client: ClientId, peer: Option<Lineage>) {
        if let Some(entry) = self.clients.get_mut(&client) {
            entry.peer = peer;
        }
    }

    /// Records the erase character of a client's terminal, which is read as
    /// the Backspace key from the next key on.
    pub(crate) fn set_erase(&mut self, client: ClientId, erase: u8) {
        if let Some(entry) = self.clients.get_mut(&client) {
            entry.keys.set_erase(erase);
        }
    }

    /// Forgets a client, detaching it first so its session's size is
    /// recomputed without it, then ends every reply still pending for it,
    /// which can no longer be sent. Panes it is owed a reply for carry on,
    /// and the panes an agent created stay its own. The pane it ran in has an
    /// agent no longer, unless another connection of one is there. That an
    /// agent left is noted last, after whatever its leaving ended.
    pub(crate) fn remove_client(&mut self, id: ClientId) {
        let actor = Actor::Human { client: id };
        if let Err(err) = self.dispatch(
            &actor,
            Command::DetachClient {
                client: id,
                from: None,
            },
        ) {
            tracing::debug!(%err, "removing a client that is not registered");
        }
        let removed = self.clients.remove(&id);
        let seat = removed.and_then(|entry| entry.agent);
        if let Some(seat) = &seat {
            self.highlights.forget(seat.id);
            tracing::info!(agent = %seat.id, label = %seat.label, "agent disconnected");
            self.drop_questions(seat.id);
            if let Some(pane) = seat.origin_pane {
                self.seats_changed(pane);
            }
        }
        self.settle_gone(id);
        self.settle_agent_states();
        if let Some(seat) = seat {
            let time = self.clock.unix_seconds();
            self.agent_history.leave(time, seat.id);
        }
    }

    /// The work queued since the last call, for the event loop to carry out.
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// Takes the queued work `wanted` picks, in order, leaving every other
    /// effect queued in order.
    #[cfg(test)]
    pub(crate) fn take_queued(&mut self, wanted: impl Fn(&Effect) -> bool) -> Vec<Effect> {
        let (taken, left) = self.take_effects().into_iter().partition(wanted);
        self.effects = left;
        taken
    }

    /// What starts panes' processes, for the event loop to run off the state
    /// task.
    pub(crate) fn spawner(&self) -> Arc<dyn PaneSpawner> {
        Arc::clone(&self.spawner)
    }

    /// Drops a session, for example because its process exited. Clients that
    /// were attached to it are left unattached, their boxes closed,
    /// their mouse gestures ended and their pane numbers taken down; telling
    /// them is the caller's job because only it knows why the session went.
    pub(crate) fn remove_session(&mut self, id: SessionId) {
        self.sessions.remove(&id);
        self.forget_unused_status_dirs();
        let mut unattached = Vec::new();
        for (&client, entry) in &mut self.clients {
            if entry.attached == Some(id) {
                entry.attached = None;
                entry.picker = None;
                unattached.push(client);
            }
        }
        unattached.sort_unstable();
        for client in unattached {
            self.close_floats(client);
            self.end_gesture(client);
        }
        self.usage.retain(|used| *used != id);
    }

    /// Marks `client` as the client used most recently, which under
    /// `window-size = "latest"` sizes the session it is attached to.
    fn touch_client(&mut self, client: ClientId) {
        self.mark_used(client);
        self.fit_to_latest(client);
    }

    /// Marks `client` as the client used most recently, without fitting its
    /// session to it.
    fn mark_used(&mut self, client: ClientId) {
        if let Some(entry) = self.clients.get_mut(&client) {
            self.touches += 1;
            entry.touched = self.touches;
        }
    }

    /// Under `window-size = "latest"`, fits the session `client` is attached
    /// to to the client used most recently.
    pub(crate) fn fit_to_latest(&mut self, client: ClientId) {
        let attached = self.clients.get(&client).and_then(|entry| entry.attached);
        if let (WindowSize::Latest, Some(session)) = (self.config.sizing.mode, attached) {
            self.recompute_size(session);
        }
    }

    /// Marks `id` as the session a person created or attached to last.
    fn touch(&mut self, id: SessionId) {
        self.usage.retain(|used| *used != id);
        self.usage.push(id);
    }

    /// True when there are no sessions and no clients.
    pub(crate) fn is_empty(&self) -> bool {
        self.sessions.is_empty() && self.clients.is_empty()
    }

    /// Where `pane` lives, if it exists.
    fn locate(&self, pane: PaneId) -> Option<PaneLoc> {
        self.sessions.values().find_map(|session| {
            session
                .windows
                .values()
                .find(|window| window.panes.contains_key(&pane))
                .map(|window| PaneLoc {
                    session: session.id,
                    window: window.id,
                })
        })
    }

    /// Window `id` and the session it is in, for changing.
    fn window_by_id_mut(&mut self, id: WindowId) -> Result<(SessionId, &mut Window), CommandError> {
        self.sessions
            .values_mut()
            .find_map(|session| Some((session.id, session.windows.get_mut(&id)?)))
            .ok_or(CommandError::WindowNotFound(id))
    }

    /// Where `pane` lives and its window, for changing.
    fn pane_window_mut(&mut self, pane: PaneId) -> Result<(PaneLoc, &mut Window), CommandError> {
        let loc = self.locate(pane).ok_or(CommandError::PaneNotFound(pane))?;
        let window = self
            .window_mut(loc)
            .ok_or(CommandError::PaneNotFound(pane))?;
        Ok((loc, window))
    }

    /// `pane` and the session it is in, for changing.
    fn pane_in_session_mut(
        &mut self,
        pane: PaneId,
    ) -> Result<(SessionId, &mut Pane), CommandError> {
        let (loc, window) = self.pane_window_mut(pane)?;
        let found = window
            .panes
            .get_mut(&pane)
            .ok_or(CommandError::PaneNotFound(pane))?;
        Ok((loc.session, found))
    }

    /// Session `id`.
    fn session(&self, id: SessionId) -> Result<&Session, CommandError> {
        self.sessions
            .get(&id)
            .ok_or(CommandError::UnknownSession(id))
    }

    /// Session `id`, for changing.
    fn session_mut(&mut self, id: SessionId) -> Result<&mut Session, CommandError> {
        self.sessions
            .get_mut(&id)
            .ok_or(CommandError::UnknownSession(id))
    }

    /// The window at `loc`.
    fn window(&self, loc: PaneLoc) -> Option<&Window> {
        self.sessions.get(&loc.session)?.windows.get(&loc.window)
    }

    /// The window at `loc`, for changing.
    fn window_mut(&mut self, loc: PaneLoc) -> Option<&mut Window> {
        self.sessions
            .get_mut(&loc.session)?
            .windows
            .get_mut(&loc.window)
    }

    /// Every pane, session by session and window by window.
    fn panes(&self) -> impl Iterator<Item = &Pane> {
        self.sessions
            .values()
            .flat_map(|session| session.windows.values())
            .flat_map(|window| window.panes.values())
    }

    /// The live pane `pane`.
    fn pane(&self, pane: PaneId) -> Option<&Pane> {
        self.window(self.locate(pane)?)?.panes.get(&pane)
    }

    /// What reports on the processes of the live pane `pane`, once its
    /// process has started.
    fn probe(&self, pane: PaneId) -> Option<&dyn ProcessProbe> {
        self.pane(pane)?.handle.probe.as_deref()
    }

    /// Window `id` and the session that holds it.
    fn window_in_session(&self, id: WindowId) -> Option<(&Session, &Window)> {
        self.sessions
            .values()
            .find_map(|session| Some((session, session.windows.get(&id)?)))
    }

    /// The live pane `pane`, for changing.
    fn pane_mut(&mut self, pane: PaneId) -> Option<&mut Pane> {
        let loc = self.locate(pane)?;
        self.window_mut(loc)?.panes.get_mut(&pane)
    }

    /// Uses up the next window id.
    fn take_window_id(&mut self) -> WindowId {
        let id = WindowId(self.next_window);
        self.next_window += 1;
        id
    }

    /// Marks `session` as needing new frames.
    fn mark_dirty(&mut self, session: SessionId) {
        if let Some(session) = self.sessions.get_mut(&session) {
            session.dirty = true;
        }
    }
}

/// Moves focus to `to`, remembering where it was if it actually moved.
fn move_focus<T: Copy + PartialEq>(active: &mut T, history: &mut History<T>, to: T) {
    if *active != to {
        history.forget(to);
        history.visit(*active);
        *active = to;
    }
}

/// Forgets `gone`, which has closed or left. If it had focus, focus goes to
/// the most recent one in `history`, or with none to `nearest`; with neither
/// it stays.
fn leave_focus<T: Copy + PartialEq>(
    active: &mut T,
    history: &mut History<T>,
    gone: T,
    nearest: Option<T>,
) {
    history.forget(gone);
    if *active != gone {
        return;
    }
    if let Some(next) = history.previous().or(nearest) {
        history.forget(next);
        *active = next;
    }
}
