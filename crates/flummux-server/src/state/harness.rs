//! A state with fake panes, and shorthands for driving it in tests.

use crate::outbox::{self, OutboxReceiver};
use std::time::Duration;

use flummux_protocol::{
    AgentReply, Attrs, Cell, Color, DetachReason, ReportedState, ServerMessage, Size, Style,
    WaitEnd,
};

use super::{Limits, StartReply, State, Ticket};
pub(super) use crate::command::Command;
use crate::command::{
    Actor, Ask, Axis, CommandError, CommandKind, MessageOverrides, Outcome, PaneTarget, WaitFor,
};
use crate::floating::MAX_FLOATS;
use crate::floating::tests::{Y, float};
use crate::model::{AgentId, ClientId, Pane, PaneExit, Session, SessionId, Window};
pub(super) use crate::model::{PaneId, WindowId};
use crate::policy::Denied;
pub(super) use crate::policy::Policy;
pub(super) use crate::pty::{INPUT_BACKLOG, SpawnError};
use crate::pty::{NextRead, PaneStart, SpawnSpec};
use crate::render::Pulse;
use crate::settings::ServerConfig;
use crate::start_dir::StartDir;
pub(super) use crate::testing::PaneRequest;
use crate::testing::{
    Foreground, ManualClock, Receivers, Spawned, cannot_start, config_from, fake_state_running,
    row_text, test_config,
};
use flummux_config::{Config, InputMode, Options, Status, WindowSize};

/// The working directory sessions are created in.
pub(super) const CWD: &str = "/work";

/// The first panes a test creates, in the order they are created.
pub(super) const P0: PaneId = PaneId(0);
/// See [`P0`].
pub(super) const P1: PaneId = PaneId(1);
/// See [`P0`].
pub(super) const P2: PaneId = PaneId(2);
/// See [`P0`].
pub(super) const P3: PaneId = PaneId(3);

pub(super) struct Harness {
    pub(super) state: State,
    pub(super) spawned: Spawned,
    pub(super) receivers: Receivers,
    pub(super) clock: ManualClock,
    /// What every pane reports as its foreground process.
    pub(super) foreground: Foreground,
    /// Whether pane starts wait for [`Harness::start`] or [`Harness::fail`]
    /// rather than running as soon as a command queues them.
    holding: bool,
}

impl Harness {
    /// The pulse `pane`'s border is drawn with in session `$0`'s view.
    pub(super) fn border(&self, pane: PaneId) -> Option<Pulse> {
        let view = self.state.view(SessionId(0)).unwrap();
        let rects = self.window_of(0).visible_rects();
        let index = rects.iter().position(|(id, _)| *id == pane).unwrap();
        view.panes[index].border
    }

    /// Asserts that `pane`'s border is not marked and nothing animates.
    pub(super) fn assert_unmarked(&self, pane: PaneId) {
        assert_eq!(self.border(pane), None);
        assert!(!self.state.is_animating());
    }

    /// Asserts that `actor` running `command` is told `missing` is not a pane.
    pub(super) fn assert_pane_not_found(
        &mut self,
        actor: Actor,
        command: Command,
        missing: PaneId,
    ) {
        let result = self.run(actor, command);
        assert!(matches!(result, Err(CommandError::PaneNotFound(id)) if id == missing));
    }

    /// Runs `count` ticks of the animation clock.
    pub(super) fn ticks(&mut self, count: u64) {
        for _ in 0..count {
            self.state.tick();
        }
    }

    /// The colour and attributes `pane`'s border has in session `$0`'s view
    /// once any pulse is over.
    pub(super) fn steady_mark(&self, pane: PaneId) -> (Color, Attrs) {
        let drawn = self.border(pane).unwrap().style(Style::DEFAULT);
        (drawn.fg, drawn.attrs)
    }

    /// Asserts that `pane`'s border is the steady mark of an agent's pane.
    pub(super) fn assert_agent_mark_steady(&self, pane: PaneId) {
        assert_eq!(self.steady_mark(pane), (Color::Indexed(3), Attrs::EMPTY));
    }

    pub(super) fn new(policy: Policy, backlog_bytes: usize) -> Harness {
        let config = ServerConfig {
            policy,
            ..test_config()
        };
        Harness::configured(config, backlog_bytes)
    }

    /// A harness run by `config`.
    pub(super) fn configured(config: ServerConfig, backlog_bytes: usize) -> Harness {
        let foreground = Foreground::default();
        let (state, spawned, receivers, clock) =
            fake_state_running(config, backlog_bytes, foreground.clone());
        Harness {
            state,
            spawned,
            receivers,
            clock,
            foreground,
            holding: false,
        }
    }

    /// This harness with the per-pane limits `limits`.
    pub(super) fn with_limits(self, limits: Limits) -> Harness {
        Harness {
            state: self.state.with_limits(limits),
            ..self
        }
    }

    /// Leaves every pane start from now on queued until the test settles it
    /// with [`Harness::start`] or [`Harness::fail`].
    pub(super) fn holding_starts(&mut self) {
        self.holding = true;
    }

    /// Starts `pane`'s held process through the fake. Returns whether a
    /// session ended.
    pub(super) fn start(&mut self, pane: PaneId) -> bool {
        let start = self.held_start(pane);
        let result = self.state.spawner().spawn(start);
        self.state.pane_started(pane, result)
    }

    /// Fails `pane`'s held start with [`cannot_start`]. Returns whether a
    /// session ended.
    pub(super) fn fail(&mut self, pane: PaneId) -> bool {
        drop(self.held_start(pane));
        self.state.pane_started(pane, Err(cannot_start()))
    }

    /// Takes `pane`'s start out of the queue.
    fn held_start(&mut self, pane: PaneId) -> PaneStart {
        let mut held = self.state.take_starts(|queued| queued == pane);
        assert_eq!(held.len(), 1, "one start is queued for {pane}");
        held.remove(0)
    }

    /// A harness whose `[options]` table `edit` has changed from the
    /// defaults with the status bar off.
    pub(super) fn with_options(edit: impl FnOnce(&mut Options)) -> Harness {
        Harness::configured(options_config(edit), INPUT_BACKLOG)
    }

    /// Client 1 (80x24) attached to a new session `a`, settled, run by the
    /// built-in configuration (the status bar on) with `edit` applied. The
    /// receiver is client 1's outbox.
    pub(super) fn viewing_config(edit: impl FnOnce(&mut Config)) -> (Harness, OutboxReceiver) {
        let mut config = Config::default();
        edit(&mut config);
        let resolved = ServerConfig::resolve(&config, Some("/bin/sh")).unwrap();
        Harness::viewing_configured(resolved, INPUT_BACKLOG, Size::new(80, 24))
    }

    /// Like [`Harness::viewing_config`], with `edit` applied to the
    /// `[options]` table.
    pub(super) fn viewing_options(edit: impl FnOnce(&mut Options)) -> (Harness, OutboxReceiver) {
        Harness::viewing_config(|config| edit(&mut config.options))
    }

    pub(super) fn safe() -> Harness {
        Harness::new(Policy::safe(), INPUT_BACKLOG)
    }

    /// A [`Harness::safe`] with one unnamed session, `$0`, and its pane `%0`.
    pub(super) fn with_session() -> Harness {
        let mut h = Harness::safe();
        h.create(None);
        h
    }

    /// A [`Harness::safe`] with client 1 at 80x24, attached to nothing, and
    /// the person's sessions `a` (`$0`) and `b` (`$1`), created in that
    /// order. The receiver is client 1's outbox.
    pub(super) fn client_and_a_and_b() -> (Harness, OutboxReceiver) {
        let mut h = Harness::safe();
        let rx = h.client(1, 80, 24);
        h.create(Some("a"));
        h.create(Some("b"));
        (h, rx)
    }

    /// Client 1 (80x24) attached to session `a`, whose pane's input backlog
    /// holds `backlog_bytes` bytes of typed input. The receiver is client 1's
    /// outbox.
    pub(super) fn viewing(backlog_bytes: usize) -> (Harness, OutboxReceiver) {
        Harness::viewing_sized(backlog_bytes, Size::new(80, 24))
    }

    /// A [`Harness::safe`] with clients 1 and 2 at 80x24 and the person's
    /// session `a`, attached by neither.
    pub(super) fn two_clients_and_a() -> (Harness, [OutboxReceiver; 2]) {
        let mut h = Harness::safe();
        let rxs = [h.client(1, 80, 24), h.client(2, 80, 24)];
        h.create(Some("a"));
        (h, rxs)
    }

    /// Like [`Harness::viewing`], with agent 7's pane `%1` split off the
    /// person's `%0` without focus.
    pub(super) fn viewing_agent_split() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
        assert_eq!(h.agent_split(7, 0), PaneId(1));
        (h, rx)
    }

    /// Client 1 viewing the person's `$0`, whose `@0` holds the person's `%0`
    /// and agent 7's `%1`, and agent 7's own session `$1`, whose `@1` holds
    /// its `%2`.
    pub(super) fn an_agents_session_beside_a_persons() -> Harness {
        let (mut h, _rx) = Harness::viewing_agent_split();
        let created = h.run(agent(7), new_session(Some("b")));
        assert!(matches!(
            created,
            Ok(Outcome::SessionCreated {
                session: SessionId(1),
                ..
            })
        ));
        assert_eq!(h.session(1).active, WindowId(1));
        h
    }

    /// Like [`Harness::viewing`], with `%1` split off `%0` and its start
    /// held, and client 2 (80x24), a command line, owed the split's reply.
    /// The receivers are client 1's and client 2's outboxes.
    pub(super) fn owing_a_start() -> (Harness, OutboxReceiver, OutboxReceiver) {
        let (mut h, viewer) = Harness::viewing(INPUT_BACKLOG);
        let starter = h.client(2, 80, 24);
        h.holding_starts();
        assert_eq!(h.split(0, Axis::LeftRight, false), PaneId(1));
        h.state
            .owe_start_reply(PaneId(1), ClientId(2), StartReply::CommandResult);
        (h, viewer, starter)
    }

    /// Like [`Harness::viewing`], with each `(pane, axis, focus)` split
    /// then run as a human, in order.
    pub(super) fn viewing_split(splits: &[(u32, Axis, bool)]) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
        h.splits(splits);
        h.settle();
        (h, rx)
    }

    /// Like [`Harness::viewing_split`], with the mouse on.
    pub(super) fn viewing_split_with_mouse(
        splits: &[(u32, Axis, bool)],
    ) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_with_options(|o| o.mouse = true);
        h.splits(splits);
        h.settle();
        (h, rx)
    }

    /// Client 1 viewing session `$0` split into `%0 | %1`, with `%0` active
    /// and nothing waiting to be drawn.
    pub(super) fn viewing_pair() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        h.take_dirty(0);
        (h, rx)
    }

    /// Client 1 viewing session `$0` split into `%0 | %1 | %2`, each active
    /// in that order.
    pub(super) fn viewing_three_panes() -> (Harness, OutboxReceiver) {
        Harness::viewing_split(&[(0, Axis::LeftRight, true), (1, Axis::LeftRight, true)])
    }

    /// Client 1 viewing session `$0` with windows `@0`, `@1` and `@2`, each
    /// active in that order.
    pub(super) fn viewing_three_windows() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, true);
        h.new_window(0, true);
        (h, rx)
    }

    /// Under the options `edit` sets, clients 1 and 2, of `sizes`, attached
    /// in that order to session `a` (`$0`), with nothing fitted yet.
    pub(super) fn viewed_by(
        edit: impl FnOnce(&mut Options),
        sizes: [Size; 2],
    ) -> (Harness, [OutboxReceiver; 2]) {
        let mut h = Harness::with_options(edit);
        let [one, two] = sizes;
        let outboxes = [
            h.client(1, one.cols, one.rows),
            h.client(2, two.cols, two.rows),
        ];
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        h.attach(2, Some("a")).unwrap();
        (h, outboxes)
    }

    /// Clients 1 (80x24) and 2 (`second`) both attached to session `a`.
    pub(super) fn viewed_twice(second: Size) -> (Harness, [OutboxReceiver; 2]) {
        Harness::viewed_twice_configured(test_config(), second)
    }

    /// Like [`Harness::viewed_twice`], run by `config`.
    pub(super) fn viewed_twice_configured(
        config: ServerConfig,
        second: Size,
    ) -> (Harness, [OutboxReceiver; 2]) {
        let mut h = Harness::configured(config, INPUT_BACKLOG);
        let rxs = [h.client(1, 80, 24), h.client(2, second.cols, second.rows)];
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        h.attach(2, Some("a")).unwrap();
        h.settle();
        (h, rxs)
    }

    /// Like [`Harness::viewing`], with client 1 at `size`.
    pub(super) fn viewing_sized(backlog_bytes: usize, size: Size) -> (Harness, OutboxReceiver) {
        Harness::viewing_under(Policy::safe(), backlog_bytes, size)
    }

    /// Like [`Harness::viewing_sized`], with the agents held to `policy`.
    pub(super) fn viewing_under(
        policy: Policy,
        backlog_bytes: usize,
        size: Size,
    ) -> (Harness, OutboxReceiver) {
        let config = ServerConfig {
            policy,
            ..test_config()
        };
        Harness::viewing_configured(config, backlog_bytes, size)
    }

    /// Like [`Harness::viewing_sized`], run by `config`.
    pub(super) fn viewing_configured(
        config: ServerConfig,
        backlog_bytes: usize,
        size: Size,
    ) -> (Harness, OutboxReceiver) {
        let mut h = Harness::configured(config, backlog_bytes);
        let rx = h.client(1, size.cols, size.rows);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        h.settle();
        (h, rx)
    }

    /// Client 1 of 80x24 viewing under the config `toml` a window drawn with
    /// `%0`, whose program asked for clicks and drags, on the left of `%1`.
    /// The receiver is client 1's outbox.
    pub(super) fn pointing_beside(toml: &str) -> (Harness, OutboxReceiver) {
        let config = config_from(toml);
        let size = Size::new(80, 24);
        let (mut h, rx) = Harness::viewing_configured(config, INPUT_BACKLOG, size);
        h.split(0, Axis::LeftRight, false);
        h.state.pane_output(P0, b"\x1b[?1002h\x1b[?1006h");
        h.state.render_dirty();
        (h, rx)
    }

    /// Like [`Harness::viewing`], with the `[options]` table `edit` has
    /// changed from the defaults with the status bar off.
    pub(super) fn viewing_with_options(
        edit: impl FnOnce(&mut Options),
    ) -> (Harness, OutboxReceiver) {
        Harness::viewing_configured(options_config(edit), INPUT_BACKLOG, Size::new(80, 24))
    }

    /// Runs `cmd` as `actor`, then starts the panes it queued unless the
    /// harness is holding starts.
    pub(super) fn run(&mut self, actor: Actor, cmd: Command) -> Result<Outcome, CommandError> {
        let result = self.state.dispatch(&actor, cmd);
        if !self.holding {
            self.state.start_queued_panes();
        }
        result
    }

    /// Has client `n`, an agent, report `state`, then works out what is
    /// shown, as after every message.
    pub(super) fn report(&mut self, n: u64, state: ReportedState) {
        let reporter = self.state.agent_actor(ClientId(n)).unwrap();
        self.run(reporter, Command::ReportState { state }).unwrap();
        self.state.settle_agent_states();
    }

    /// Connects client `n`, 80x24, as an agent started in `%pane`, and has
    /// it report `state`. The receiver is client `n`'s outbox.
    pub(super) fn agent_in(&mut self, n: u64, pane: u32, state: ReportedState) -> OutboxReceiver {
        let rx = self.client(n, 80, 24);
        self.state
            .register_agent(ClientId(n), Some(pane), None)
            .unwrap();
        self.report(n, state);
        rx
    }

    pub(super) fn create(&mut self, name: Option<&str>) -> Outcome {
        self.run(human(0), new_session(name)).unwrap()
    }

    pub(super) fn client(&mut self, n: u64, cols: u16, rows: u16) -> OutboxReceiver {
        let (tx, rx) = outbox::recording(8);
        self.state
            .add_client(ClientId(n), tx, Size::new(cols, rows));
        rx
    }

    /// Clients 1 and 2 (80x24) attached to a new session `a`: client 1's
    /// outbox keeps only the latest frame, client 2's records them all.
    pub(super) fn attach_two_clients(&mut self) -> [OutboxReceiver; 2] {
        let (tx, one) = outbox::channel(8);
        self.state.add_client(ClientId(1), tx, Size::new(80, 24));
        let two = self.client(2, 80, 24);
        self.create(Some("a"));
        self.attach(1, Some("a")).unwrap();
        self.attach(2, Some("a")).unwrap();
        [one, two]
    }

    /// Client 2 runs `cmd` and the screens are drawn; client 1's frame of the
    /// result waits in its outbox ([`Harness::attach_two_clients`]).
    pub(super) fn run_as_client_2(&mut self, cmd: Command) {
        self.run(human(2), cmd).unwrap();
        self.state.render_dirty();
        assert!(self.state.clients[&ClientId(1)].tx.frame_waiting());
    }

    /// Client `n`'s human shows it `text` as a message.
    pub(super) fn show_message(&mut self, n: u64, text: &str) {
        let show = Command::DisplayMessage {
            client: ClientId(n),
            text: text.into(),
            overrides: MessageOverrides::default(),
        };
        self.run(human(n), show).unwrap();
    }

    pub(super) fn attach(&mut self, n: u64, target: Option<&str>) -> Result<Outcome, CommandError> {
        let session = self.state.find_session(target.map(str::to_owned))?;
        self.run(human(n), Command::show_session(ClientId(n), session))
    }

    pub(super) fn detach(&mut self, n: u64) {
        let cmd = Command::DetachClient {
            client: ClientId(n),
            from: None,
        };
        self.run(human(n), cmd).unwrap();
    }

    /// Queues on client `n` as many boxes that ask for an answer as a client
    /// can hold, named `0` to `7`.
    pub(super) fn fill_with_asking_boxes(&mut self, n: u64) {
        for name in 0..MAX_FLOATS {
            let asking = float(&name.to_string(), &[Y], None);
            self.state.open_float(ClientId(n), asking);
        }
    }

    pub(super) fn resize(&mut self, n: u64, size: Size) -> Result<Outcome, CommandError> {
        let cmd = Command::ResizeClient {
            client: ClientId(n),
            size,
        };
        self.run(human(n), cmd)
    }

    /// Delivers `bytes` as client `n`'s input as the event loop does, then
    /// starts the panes that queued unless the harness is holding starts.
    pub(super) fn input(&mut self, n: u64, bytes: &[u8]) {
        self.state.client_input(ClientId(n), bytes);
        if !self.holding {
            self.state.start_queued_panes();
        }
    }

    /// Fits the panes to their layouts as the next render would, without
    /// sending frames.
    pub(super) fn settle(&mut self) {
        self.state.settle_sizes();
    }

    /// What the state sent `pane` since the last look: its writes in order,
    /// then its newest size if it was sent one. Sizes travel apart from
    /// writes, so their order against the writes is not recorded, and several
    /// sizes sent between looks show as the newest only.
    pub(super) fn requests(&self, pane: u32) -> Vec<PaneRequest> {
        self.receivers
            .lock()
            .unwrap()
            .get_mut(&PaneId(pane))
            .unwrap()
            .take()
    }

    /// What was typed into `%n` since the last look.
    pub(super) fn typed(&self, n: u32) -> Vec<Vec<u8>> {
        self.requests(n)
            .into_iter()
            .filter_map(|request| match request {
                PaneRequest::Write(bytes) => Some(bytes),
                PaneRequest::Resize(_) => None,
            })
            .collect()
    }

    /// Whether the handle `%n`'s process was last started with is gone, which
    /// closes the terminal of a real pane.
    pub(super) fn let_go(&self, n: u32) -> bool {
        self.receivers.lock().unwrap()[&PaneId(n)].let_go()
    }

    /// Asserts that `%n` and its screen take the size its layout gives them
    /// once client 1 is resized to 40x10.
    pub(super) fn assert_follows_its_layout(&mut self, n: u32) {
        assert!(self.resize(1, Size::new(40, 10)).is_ok());
        self.settle();
        let fitted = self
            .window_of(n)
            .layout
            .rect_of(PaneId(n))
            .map(crate::layout::Rect::size);
        assert_eq!(Some(self.pane(n).size), fitted);
        assert_eq!(Some(self.pane(n).screen.snapshot().size), fitted);
    }

    /// Asserts that `bytes` alone were typed into `%n` since the last look,
    /// and that `%n` keeps none of its output: no agent was handed a cursor
    /// on it.
    pub(super) fn assert_typed_unkept(&self, n: u32, bytes: &[u8]) {
        assert_eq!(self.typed(n), [bytes.to_vec()]);
        assert!(!self.pane(n).output.is_kept());
    }

    /// Checks that `%0` exiting frees whatever writes it had queued.
    pub(super) fn assert_exit_frees_queued_writes(&mut self) {
        let mut pane = self.receivers.lock().unwrap().remove(&P0).unwrap();
        self.state.pane_exited(P0);
        let left = pane.take();
        assert!(
            !left.iter().any(|r| matches!(r, PaneRequest::Write(_))),
            "the queued writes were freed: {left:?}"
        );
    }

    /// Has `%n` print `count` lines, so that most of them are history.
    pub(super) fn print_lines(&mut self, n: u32, count: usize) {
        self.state
            .pane_output(PaneId(n), "line\r\n".repeat(count).as_bytes());
    }

    /// The text of `%pane`'s first row, without trailing blanks.
    pub(super) fn row0(&self, pane: u32) -> String {
        let snapshot = self.pane(pane).screen.snapshot();
        let cols = usize::from(snapshot.size.cols);
        let row: String = snapshot.cells[..cols].iter().map(|c| c.ch).collect();
        row.trim_end().to_owned()
    }

    /// Renders what is dirty, then gives the characters of row `row` of
    /// client `n`'s last frame.
    pub(super) fn frame_row(&mut self, n: u64, row: u16) -> String {
        self.state.render_dirty();
        let frame = self.state.clients[&ClientId(n)]
            .last_frame
            .as_ref()
            .unwrap();
        row_text(frame, row)
    }

    /// The live pane `%n`.
    pub(super) fn pane(&self, n: u32) -> &Pane {
        let loc = self.state.locate(PaneId(n)).unwrap();
        &self.state.sessions[&loc.session].windows[&loc.window].panes[&PaneId(n)]
    }

    /// Session `$n`.
    pub(super) fn session(&self, n: u32) -> &Session {
        &self.state.sessions[&SessionId(n)]
    }

    /// Whether session `$n` has changes waiting to be drawn, clearing the
    /// flags so the next check sees only what happens after this one.
    pub(super) fn take_dirty(&mut self, n: u32) -> bool {
        let session = self.state.sessions.get_mut(&SessionId(n)).unwrap();
        let printed = std::mem::take(&mut session.printed);
        std::mem::take(&mut session.dirty) || printed
    }

    /// The window `%pane` is in.
    pub(super) fn window_of(&self, pane: u32) -> &Window {
        let loc = self.state.locate(PaneId(pane)).unwrap();
        &self.state.sessions[&loc.session].windows[&loc.window]
    }

    /// The active and last active pane of the window `%pane` is in.
    pub(super) fn focus_of(&self, pane: u32) -> (PaneId, Option<PaneId>) {
        let window = self.window_of(pane);
        (window.active, window.last_panes.previous())
    }

    /// The active and the last window of session `$n`.
    pub(super) fn window_focus(&self, n: u32) -> (WindowId, Option<WindowId>) {
        let session = self.session(n);
        (session.active, session.last_windows.previous())
    }

    /// The window `%pane` is in, for changing.
    pub(super) fn window_of_mut(&mut self, pane: u32) -> &mut Window {
        let loc = self.state.locate(PaneId(pane)).unwrap();
        self.state
            .sessions
            .get_mut(&loc.session)
            .unwrap()
            .windows
            .get_mut(&loc.window)
            .unwrap()
    }

    /// Exits `pane`, asserting that session `$0` survives, and returns the
    /// session's active window afterwards.
    pub(super) fn active_after_exit(&mut self, pane: PaneId) -> WindowId {
        assert!(!self.state.pane_exited(pane), "session $0 ended");
        self.session(0).active
    }

    /// The most recent spawn: pane, what it runs and its size.
    pub(super) fn last_spawn(&self) -> (PaneId, SpawnSpec, Size) {
        self.spawned.lock().unwrap().last().cloned().unwrap()
    }

    /// Holds agent request 9 of client `n`, a new 80x24 client, waiting up
    /// to 30 s on `pane`'s output. The receiver is client `n`'s outbox.
    pub(super) fn agent_waiting_on(&mut self, pane: PaneId, n: u64) -> OutboxReceiver {
        self.agent_waiting_after(pane, n, None)
    }

    /// As [`Harness::agent_waiting_on`], from output cursor `after` when
    /// given.
    pub(super) fn agent_waiting_after(
        &mut self,
        pane: PaneId,
        n: u64,
        after: Option<u64>,
    ) -> OutboxReceiver {
        let rx = self.client(n, 80, 24);
        let until = wait_30_s(after);
        let entry = self.state.wait_entry(&agent(1), pane, until, None);
        self.state
            .pending
            .hold(Ticket::agent(ClientId(n), 9), entry);
        rx
    }

    /// What the last message box in paint order says on client `n`, or
    /// its message line when there is no such box.
    pub(super) fn shown(&self, n: u64) -> Option<String> {
        let entry = &self.state.clients[&ClientId(n)];
        let line = entry.message.as_ref().map(crate::model::Message::text);
        entry.boxes.texts().pop().or(line)
    }

    /// Asserts agent `n` may type into `%pane` and agent `n + 1` may not.
    pub(super) fn assert_agent_owns(&mut self, n: u64, pane: u32) {
        assert!(self.run(agent(n), type_into(pane)).is_ok());
        assert!(matches!(
            self.run(agent(n + 1), type_into(pane)),
            Err(CommandError::Denied(_))
        ));
    }

    /// Splits `%0` left/right as a human, without focus, and asserts that
    /// `%0` is told nothing until `fit` runs and is then told it is 40x24.
    pub(super) fn assert_split_resizes_p0_after(&mut self, fit: impl FnOnce(&mut Harness)) {
        self.split(0, Axis::LeftRight, false);
        assert_eq!(self.requests(0), [] as [PaneRequest; 0]);
        fit(self);
        assert_eq!(self.requests(0), [PaneRequest::Resize(Size::new(40, 24))]);
    }

    /// Client 1's human zooms `@0`, or unzooms it.
    pub(super) fn zoom(&mut self) {
        let window = WindowId(0);
        self.run(human(1), Command::ZoomPane { window, pane: None })
            .unwrap();
    }

    /// Asserts that `%0` has no room to be split left/right.
    pub(super) fn assert_too_small_to_split(&mut self) {
        assert!(matches!(
            self.run(human(1), split(0, Axis::LeftRight, false)),
            Err(CommandError::PaneTooSmall(P0))
        ));
    }

    /// Runs each `(pane, axis, focus)` split as a human, in order.
    pub(super) fn splits(&mut self, splits: &[(u32, Axis, bool)]) {
        for &(pane, axis, focus) in splits {
            self.split(pane, axis, focus);
        }
    }

    /// Splits `%pane` as a human, expecting success.
    pub(super) fn split(&mut self, pane: u32, axis: Axis, focus: bool) -> PaneId {
        self.split_as(human(0), split(pane, axis, focus))
    }

    /// Agent `n` splits `%pane` left/right without focus, expecting success.
    pub(super) fn agent_split(&mut self, n: u64, pane: u32) -> PaneId {
        self.split_as(agent(n), split(pane, Axis::LeftRight, false))
    }

    /// Runs the split `cmd` as `actor`, expecting success.
    fn split_as(&mut self, actor: Actor, cmd: Command) -> PaneId {
        match self.run(actor, cmd) {
            Ok(Outcome::PaneCreated { pane }) => pane,
            other => panic!("split failed: {other:?}"),
        }
    }

    /// Client 1's human selects `%pane` in its window, expecting success.
    pub(super) fn human_selects(&mut self, pane: u32) {
        let cmd = Command::SelectPane {
            window: self.state.locate(PaneId(pane)).unwrap().window,
            origin: None,
            target: PaneTarget::Id(PaneId(pane)),
        };
        assert!(self.run(human(1), cmd).is_ok());
    }

    /// Opens a window in session `$n` as a human, expecting success.
    pub(super) fn new_window(&mut self, n: u32, focus: bool) -> (WindowId, PaneId) {
        self.new_window_as(human(0), n, focus)
    }

    /// Agent `n` opens a window in session `$0` without focus, expecting
    /// success.
    pub(super) fn agent_new_window(&mut self, n: u64) -> (WindowId, PaneId) {
        self.new_window_as(agent(n), 0, false)
    }

    /// Opens a window in session `$session` as `actor`, expecting success.
    fn new_window_as(&mut self, actor: Actor, session: u32, focus: bool) -> (WindowId, PaneId) {
        match self.run(actor, new_window(session, focus)) {
            Ok(Outcome::WindowCreated { window, pane }) => (window, pane),
            other => panic!("new-window failed: {other:?}"),
        }
    }

    /// Runs each `select-window` or `select-pane` command in turn as client
    /// 1's human, asserting that it reports the paired outcome and that
    /// client 1's focus is then on the window or pane it names.
    pub(super) fn assert_selects(&mut self, steps: &[(Command, Outcome)]) {
        for (cmd, expected) in steps {
            let outcome = self.run(human(1), cmd.clone());
            assert_eq!(
                outcome.as_ref().ok(),
                Some(expected),
                "{cmd:?}: {outcome:?}"
            );
            let focus = self.state.focus(ClientId(1)).unwrap();
            let focused = match *expected {
                Outcome::WindowSelected { window } => focus.window == window,
                Outcome::PaneSelected { pane } => focus.pane == pane,
                _ => false,
            };
            assert!(focused, "{cmd:?} left client 1's focus at {focus:?}");
        }
    }

    /// Runs `pane` and then `window`, which move client 1's focus to `%1`
    /// in `@0` and then to window `@1` (holding `%2`), as an agent. In safe
    /// mode both are denied, spawn nothing and leave the focus on `%0` in
    /// `@0`; once `[agents] allow` lists the focus moves, both run.
    pub(super) fn assert_agent_focus_moves_need_allow(&mut self, pane: Command, window: Command) {
        let spawned = self.spawned.lock().unwrap().len();
        let pane_denied = self.run(agent(7), pane.clone());
        assert_eq!(denied_kind(&pane_denied), Some(CommandKind::SelectPane));
        let window_denied = self.run(agent(7), window.clone());
        assert_eq!(denied_kind(&window_denied), Some(CommandKind::SelectWindow));
        assert_eq!(self.spawned.lock().unwrap().len(), spawned);
        let focus = self.state.focus(ClientId(1)).unwrap();
        assert_eq!((focus.window, focus.pane), (WindowId(0), PaneId(0)));

        self.state.config.policy = Policy::with_dangerous(
            [CommandKind::SelectPane, CommandKind::SelectWindow],
            InputMode::OwnPanes,
        );
        self.run(agent(7), pane).unwrap();
        assert_eq!(self.focus_of(0), (P1, Some(P0)));
        self.run(agent(7), window).unwrap();
        let focus = self.state.focus(ClientId(1)).unwrap();
        assert_eq!((focus.window, focus.pane), (WindowId(1), P2));
    }
}

/// The kind of command policy refused, if it did.
pub(super) fn denied_kind(result: &Result<Outcome, CommandError>) -> Option<CommandKind> {
    match result {
        Err(CommandError::Denied(Denied { kind, .. })) => Some(*kind),
        _ => None,
    }
}

/// The ask `result` must be.
pub(super) fn asked(result: Result<Outcome, CommandError>) -> Ask {
    match result {
        Err(CommandError::NeedsConfirmation(ask)) => *ask,
        other => panic!("expected an ask, got {other:?}"),
    }
}

/// Client 1 (80x24) viewing session `a` (`$0`, holding `%0`) under
/// `remain-on-exit = "{mode}"` and the `[agents]` lines `agents`, with the
/// status bar off. The receiver is client 1's outbox.
pub(super) fn viewing_remaining(mode: &str, agents: &str) -> (Harness, OutboxReceiver) {
    let toml =
        format!("[options]\nstatus = \"off\"\nremain-on-exit = \"{mode}\"\n[agents]\n{agents}\n");
    Harness::viewing_configured(config_from(&toml), INPUT_BACKLOG, Size::new(80, 24))
}

/// `%0` under `remain-on-exit = "off"`, fed one step of output a turn, its
/// output kept when `kept`, having read output of which only the first
/// step, `o`, is fed: the rest waits as its backlog.
pub(super) fn with_a_backlog(kept: bool) -> Harness {
    with_a_backlog_under("off", kept, b"o\x1b[2b\x1b[3b")
}

/// `%0` under `remain-on-exit = "{remain}"`, fed one step of output a
/// turn, its output kept when `kept`, having read `read`, of which only the
/// first step is fed: the rest waits as its backlog.
pub(super) fn with_a_backlog_under(remain: &str, kept: bool, read: &[u8]) -> Harness {
    let (h, _rx) = viewing_remaining(remain, "");
    let mut h = h.with_limits(Limits {
        feed_budget: 1,
        ..Limits::default()
    });
    if kept {
        h.state.pane_mut(P0).unwrap().output.keep();
    }
    h.state.pane_read(P0, read.to_vec(), NextRead::new().0);
    assert!(h.state.has_backlog(), "fed one step per turn");
    h
}

/// Asserts that `close`, which drops the backlog of `%0` from
/// [`with_a_backlog`] and ends its waits as `ended`, marks cut only a wait
/// whose start lies in that backlog: one from before it keeps what was fed
/// (`o`), and one from after it lost nothing.
pub(super) fn assert_unfed_start_cut(
    mut h: Harness,
    ended: WaitEnd,
    close: impl FnOnce(&mut Harness),
) {
    let fed = h.pane(0).output.end();
    let read = h.state.output_cursor(P0).unwrap();
    assert!(fed < read, "some of the read is left unfed");
    let mut before = h.agent_waiting_after(P0, 2, Some(0));
    let mut within = h.agent_waiting_after(P0, 3, Some(fed));
    let mut past = h.agent_waiting_after(P0, 4, Some(read));
    close(&mut h);
    assert_eq!(drain(&mut before), [wait_ended(ended, "o", false)]);
    assert_eq!(drain(&mut within), [wait_ended(ended, "", true)]);
    assert_eq!(drain(&mut past), [wait_ended(ended, "", false)]);
}

/// `%1`, split off `%0` and kept dead under `remain-on-exit = "{mode}"`,
/// with client 1 viewing them. The receiver is client 1's outbox.
pub(super) fn dead_split(mode: &str) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = viewing_remaining(mode, "");
    assert_eq!(h.split(0, Axis::LeftRight, false), P1);
    h.state.process_exited(P1, PaneExit::Status(0));
    (h, rx)
}

/// `%1`, split off `%0` under `remain-on-exit = "on"` with every start
/// from then on held, with client 1 viewing them. The receiver is client
/// 1's outbox.
pub(super) fn held_split() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = viewing_remaining("on", "");
    h.holding_starts();
    assert_eq!(h.split(0, Axis::LeftRight, false), P1);
    (h, rx)
}

/// A [`held_split`] whose `%1` exited, and was kept dead, before its start
/// was reported.
pub(super) fn dead_before_its_start() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = held_split();
    h.state.process_exited(P1, PaneExit::Status(0));
    (h, rx)
}

/// What `result`'s error says; it must be an error.
pub(super) fn failure(result: Result<Outcome, CommandError>) -> String {
    match result {
        Err(err) => err.to_string(),
        Ok(outcome) => panic!("expected a failure, got {outcome:?}"),
    }
}

/// With the mouse on, under `window-size = "largest"`, clients 1 (80x24) and
/// 2 (40x24) viewing `%0` (columns 0 to 39) and the active `%1` (columns 41 to 79), with a
/// border on column 40: `%1`'s cursor is past the middle of the window, so
/// client 2 is shown it from column 40.
pub(super) fn panned() -> (Harness, [OutboxReceiver; 2]) {
    let (mut h, outboxes) = viewed_by_largest([Size::new(80, 24), Size::new(40, 24)]);
    split_and_shown(&mut h);
    (h, outboxes)
}

/// Splits `%0` into `%0 | %1`, `%1` active, fits the panes and renders, so
/// that every client's mouse is placed with a frame that shows both.
pub(super) fn split_and_shown(h: &mut Harness) {
    h.split(0, Axis::LeftRight, true);
    h.settle();
    h.state.render_dirty();
}

/// With the mouse on, under `window-size = "largest"`, clients 1 and 2, of
/// `sizes`, viewing session `a`.
pub(super) fn viewed_by_largest(sizes: [Size; 2]) -> (Harness, [OutboxReceiver; 2]) {
    let largest = |o: &mut Options| {
        o.mouse = true;
        o.window_size = WindowSize::Largest;
    };
    Harness::viewed_by(largest, sizes)
}

/// With the mouse on, client 1 looking at `%0` (columns 0 to 39, active) and
/// `%1` (columns 41 to 79) with a border on column 40, and every request so
/// far drained.
pub(super) fn side_by_side() -> (Harness, OutboxReceiver) {
    let (h, rx) = Harness::viewing_split_with_mouse(&[(0, Axis::LeftRight, false)]);
    h.requests(0);
    h.requests(1);
    (h, rx)
}

/// Client 1 respawns `pane` with `-k`, and the new program starts once
/// the old one exits.
pub(super) fn respawn_restarted(h: &mut Harness, pane: PaneId) {
    let respawn = Command::RespawnPane {
        pane,
        kill: true,
        command: None,
        cwd: None,
    };
    h.run(human(1), respawn).unwrap();
    h.state.process_exited(pane, PaneExit::Status(0));
    h.state.start_queued_panes();
}

/// With the mouse on, client 1 viewing `%0` at 80x24, whose history of
/// 14,000 full lines holds more than a buffer may. The receiver is client 1's outbox.
pub(super) fn past_the_buffer_limit() -> (Harness, OutboxReceiver) {
    let config = config_from("[options]\nmouse = true\nhistory-limit = 20000\n");
    let (mut h, rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    let line = format!("{}\r\n", "x".repeat(79));
    for _ in 0..14 {
        h.state.pane_output(P0, line.repeat(1000).as_bytes());
    }
    (h, rx)
}

/// Asserts every session is gone and `rx`'s client was told its own ended.
pub(super) fn assert_session_ended(h: &Harness, rx: &mut OutboxReceiver) {
    let detached = ServerMessage::Detached {
        reason: DetachReason::SessionExited,
    };
    assert!(drain(rx).contains(&detached));
    assert!(h.state.sessions.is_empty());
}

/// Client 1 viewing `$0`, which holds `%0`, once a person has run `cmd`,
/// which takes `%1` out of session `b`, where client 2 was; and what `cmd`
/// did. Asserts that `b` ended, and client 2 alone was told so.
pub(super) fn emptied_a_session(cmd: Command) -> (Harness, Outcome) {
    let (mut h, mut rx1) = Harness::viewing(INPUT_BACKLOG);
    h.create(Some("b"));
    let mut rx2 = h.client(2, 80, 24);
    h.attach(2, Some("b")).unwrap();
    let outcome = h.run(human(1), cmd).unwrap();
    let detached = ServerMessage::Detached {
        reason: DetachReason::SessionExited,
    };
    assert!(drain(&mut rx2).contains(&detached));
    assert!(!drain(&mut rx1).contains(&detached));
    assert_eq!(h.state.sessions.len(), 1);
    (h, outcome)
}

/// Asserts that the command line `cli`, owed `%1`'s start by
/// [`Harness::owing_a_start`], was told once that `%1` closed before its
/// process started, that nothing is left pending, and that the start, when
/// it comes, finds no pane.
pub(super) fn assert_start_answered(h: &mut Harness, cli: &mut OutboxReceiver) {
    assert_eq!(
        drain(cli),
        [ServerMessage::CommandResult {
            error: Some("%1 was closed before its process started".into()),
            output: String::new(),
        }]
    );
    assert!(h.state.pending.is_empty());
    assert!(!h.start(P1));
    assert_eq!(drain(cli), []);
    assert!(h.state.locate(P1).is_none());
}

/// The text on client 1's message line, if it shows one.
pub(super) fn row_message(h: &Harness) -> Option<String> {
    h.state.line_on(ClientId(1))
}

/// A wait of up to 30 s with no other end, from output cursor `after` when
/// given.
pub(super) fn wait_30_s(after: Option<u64>) -> WaitFor {
    WaitFor {
        pattern: None,
        quiet: None,
        until_exit: false,
        timeout: Duration::from_secs(30),
        after,
    }
}

/// The reply to agent request 9 for a wait that ended `exited` with `text`.
pub(super) fn wait_exited(text: &str) -> ServerMessage {
    wait_ended(WaitEnd::Exited, text, false)
}

/// The reply to agent request 9 for a wait that `ended` with `text`, `cut`
/// saying whether its start was dropped.
pub(super) fn wait_ended(ended: WaitEnd, text: &str, cut: bool) -> ServerMessage {
    let waited = AgentReply::Waited {
        ended,
        text: text.to_owned(),
        cut,
    };
    ServerMessage::AgentReply {
        id: 9,
        result: Ok(waited),
    }
}

/// Every message queued for a client so far.
pub(super) fn drain(rx: &mut OutboxReceiver) -> Vec<ServerMessage> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

/// What `pick` makes of each message queued for a client so far; one it
/// makes nothing of is dropped.
pub(super) fn drain_picked<T>(
    rx: &mut OutboxReceiver,
    pick: impl FnMut(ServerMessage) -> Option<T>,
) -> Vec<T> {
    drain(rx).into_iter().filter_map(pick).collect()
}

/// A human at client `n`.
pub(super) fn human(n: u64) -> Actor {
    Actor::Human {
        client: ClientId(n),
    }
}

/// `select-window` of `window` in session `$0`.
pub(super) fn select_window(window: WindowId) -> Command {
    Command::SelectWindow {
        session: SessionId(0),
        target: crate::command::WindowTarget::Id(window),
    }
}

/// Agent `n`, not running inside a pane.
pub(super) fn agent(n: u64) -> Actor {
    Actor::Agent {
        id: AgentId(n),
        origin_pane: None,
    }
}

/// The built-in configuration with the status bar off and the `[options]`
/// table `edit` has changed.
fn options_config(edit: impl FnOnce(&mut Options)) -> ServerConfig {
    let mut config = Config::default();
    config.options.status = Status::Off;
    edit(&mut config.options);
    ServerConfig::resolve(&config, Some("/bin/sh")).unwrap()
}

/// Creates an 80x24 session running the default command in [`CWD`].
pub(super) fn new_session(name: Option<&str>) -> Command {
    Command::NewSession {
        name: name.map(str::to_owned),
        command: None,
        cwd: StartDir::Remembered(Some(CWD.into())),
        size: Size::new(80, 24),
    }
}

/// Sets the option `name` of session `$session` to `value`, or unsets it.
pub(super) fn set_option(session: u32, name: &str, value: Option<&str>) -> Command {
    Command::SetOption {
        session: SessionId(session),
        name: name.into(),
        value: value.map(str::to_owned),
    }
}

/// Types `x` into `%pane`.
pub(super) fn type_into(pane: u32) -> Command {
    type_bytes_into(pane, b"x")
}

/// The default policy with `pane.read` in `[agents] deny`: agents may still
/// type into their own panes, but not read them.
pub(super) fn denying_pane_read() -> Policy {
    config_from("[agents]\ndeny = [\"pane.read\"]\n").policy
}

/// Typing `bytes` into `%0`, as a person types (`typed`).
pub(super) fn type_bytes(bytes: &[u8]) -> Command {
    type_bytes_into(0, bytes)
}

/// Typing `bytes` into `%pane`, as a person types (`typed`).
pub(super) fn type_bytes_into(pane: u32, bytes: &[u8]) -> Command {
    Command::SendInput {
        pane: PaneId(pane),
        bytes: bytes.to_vec(),
        typed: true,
    }
}

/// The session name a create or attach reported.
pub(super) fn session_name(outcome: &Outcome) -> &str {
    match outcome {
        Outcome::SessionCreated { name, .. } | Outcome::Attached { name, .. } => name,
        other => panic!("unexpected outcome {other:?}"),
    }
}

/// Splits `%pane` along `axis`, running the default command.
pub(super) fn split(pane: u32, axis: Axis, focus: bool) -> Command {
    Command::SplitPane {
        pane: PaneId(pane),
        axis,
        command: None,
        cwd: None,
        focus,
    }
}

/// Opens a window in session `$session`, running the default command.
pub(super) fn new_window(session: u32, focus: bool) -> Command {
    Command::NewWindow {
        session: SessionId(session),
        index: None,
        command: None,
        cwd: None,
        focus,
    }
}

/// What a client's terminal shows, built only from the frames it was sent.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Painted {
    pub(super) size: Size,
    pub(super) cells: Vec<Cell>,
}

impl Painted {
    /// A blank screen of `size`.
    pub(super) fn new(size: Size) -> Painted {
        let count = usize::from(size.cols) * usize::from(size.rows);
        Painted {
            size,
            cells: vec![Cell::blank(); count],
        }
    }

    /// Renders what is dirty and paints every frame `rx` was sent.
    pub(super) fn take(&mut self, rx: &mut OutboxReceiver, h: &mut Harness) {
        h.state.render_dirty();
        for msg in drain(rx) {
            let ServerMessage::Frame(update) = msg else {
                continue;
            };
            if update.size != self.size {
                *self = Painted::new(update.size);
            }
            for run in update.runs {
                let start =
                    usize::from(run.row) * usize::from(self.size.cols) + usize::from(run.col);
                self.cells[start..start + run.cells.len()].clone_from_slice(&run.cells);
            }
        }
    }

    /// The cells of row `row`.
    pub(super) fn row(&self, row: u16) -> &[Cell] {
        let cols = usize::from(self.size.cols);
        let start = usize::from(row) * cols;
        &self.cells[start..start + cols]
    }

    /// The characters of row `row`.
    pub(super) fn row_text(&self, row: u16) -> String {
        self.row(row).iter().map(|cell| cell.ch).collect()
    }
}
