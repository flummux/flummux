//! The commands that read the state: listing sessions, windows and panes,
//! and testing for a session. They change nothing, and return rows as data.
//! `State::execute_read` also sends on captures, waits and the listing of
//! what agents did, which are carried out elsewhere; a wait is held as a
//! pending reply.

use std::collections::HashMap;

use super::State;
use crate::command::{
    AgentRow, Command, CommandError, Outcome, PaneFields, PaneRow, PaneScope, SessionRow,
    WindowRow, WindowScope,
};
use crate::format::{Budget, Context, Format, MAX_STEPS};
use crate::model::{PaneAgent, PaneId, Session, SessionId, Window, WindowId};
use crate::pty::ProcessProbe;

/// The most rows one listing may have. It bounds how long a listing holds
/// the server, which the bound on a reply's size does not: every row is
/// built, and each pane's foreground process and its directory looked up if
/// the format may show them, before any text is written. At about 4 µs a
/// lookup, up to two a pane, the longest listing it allows holds the server
/// for about 75 ms when its format shows both: about 16 ms of lookups for
/// each, up to about 40 ms to expand its rows within the listing's step
/// budget, and the rest to build them, measured without session options,
/// which add a lookup to each step that reads a user option. On macOS a
/// directory on a network mount that does not answer can hold it for longer
/// ([`ProcessProbe::directory`]). It is as many PTYs
/// as Linux allows by default (`kernel.pty.max`); macOS allows 511
/// (`kern.tty.ptmx_max`), so only a raised system limit reaches it.
pub(crate) const MAX_LISTING_ROWS: usize = 4096;

/// How to narrow a listing of windows or panes, in the command line's flags.
const NARROW: Option<&str> = Some("list less with -t");

impl State {
    /// Carries out `cmd`, one of the commands that read.
    ///
    /// # Errors
    ///
    /// As the read `cmd` stands for. [`CommandError::NoSessions`] for any
    /// other command, which [`State::execute`] never passes.
    pub(super) fn execute_read(&mut self, cmd: Command) -> Result<Outcome, CommandError> {
        match cmd {
            Command::ListSessions => self.list_sessions(),
            Command::ListWindows { scope } => self.list_windows(scope),
            Command::ListPanes { scope, fields } => self.list_panes(scope, fields),
            Command::HasSession { session } => self.has_session(session),
            Command::ListAgentActivity { agent, refused } => {
                Ok(self.list_agent_activity(agent, refused))
            }
            Command::CapturePane { pane, .. } | Command::WaitPane { pane, .. } => {
                self.read_pane(pane, cmd)
            }
            _ => Err(CommandError::NoSessions),
        }
    }

    /// Every session, by name.
    ///
    /// # Errors
    ///
    /// [`CommandError::ListingTooLong`] if there are more sessions than a
    /// listing may have.
    pub(super) fn list_sessions(&self) -> Result<Outcome, CommandError> {
        self.check_rows(self.sessions.len(), None)?;
        let attached = self.attached_counts();
        let rows = self
            .sessions_by_name()
            .into_iter()
            .map(|session| session_row(session, &attached))
            .collect();
        Ok(Outcome::SessionsListed { rows })
    }

    /// The windows `scope` names, by session name, then by index.
    ///
    /// # Errors
    ///
    /// [`CommandError::UnknownSession`] if the scope's session does not
    /// exist, [`CommandError::ListingTooLong`] if it has more windows than a
    /// listing may have.
    pub(super) fn list_windows(&self, scope: WindowScope) -> Result<Outcome, CommandError> {
        let count = match scope {
            WindowScope::Session(id) => self.session(id)?.windows.len(),
            WindowScope::All => self.sessions.values().map(|s| s.windows.len()).sum(),
        };
        self.check_rows(count, NARROW)?;
        let sessions = match scope {
            WindowScope::Session(id) => vec![self.session(id)?],
            WindowScope::All => self.sessions_by_name(),
        };
        let attached = self.attached_counts();
        let rows = sessions
            .into_iter()
            .flat_map(|session| {
                let row = session_row(session, &attached);
                by_index(session).map(move |window| window_row(&row, session, window))
            })
            .collect();
        Ok(Outcome::WindowsListed { scope, rows })
    }

    /// The panes `scope` names, by session name, then by window index, then
    /// in each window's layout order, with the costly `fields` filled in.
    ///
    /// # Errors
    ///
    /// [`CommandError::UnknownSession`], [`CommandError::WindowNotFound`] or
    /// [`CommandError::PaneNotFound`] if the scope's session, window or pane
    /// does not exist, [`CommandError::ListingTooLong`] if it has more panes
    /// than a listing may have.
    pub(super) fn list_panes(
        &self,
        scope: PaneScope,
        fields: PaneFields,
    ) -> Result<Outcome, CommandError> {
        let rows = self.pane_listing(scope, fields)?;
        Ok(Outcome::PanesListed { scope, rows })
    }

    /// The row `list-panes` gives `pane` alone, with the costly `fields`
    /// filled in.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneNotFound`] if the pane does not exist.
    pub(super) fn pane_row(
        &self,
        pane: PaneId,
        fields: PaneFields,
    ) -> Result<PaneRow, CommandError> {
        self.pane_listing(PaneScope::Pane(pane), fields)?
            .pop()
            .ok_or(CommandError::PaneNotFound(pane))
    }

    /// The line `format` makes of `pane`, with its newline.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneNotFound`] if the pane does not exist, and
    /// [`CommandError::Format`] if the expansion passes a bound.
    pub(crate) fn pane_line(&self, pane: PaneId, format: &Format) -> Result<String, CommandError> {
        let row = self.pane_row(pane, PaneFields::written_by(Some(format)))?;
        let ctx = Context {
            row: &row,
            user: self.user_values(row.window.session.id),
            now: self.unix_seconds(),
        };
        let mut line = String::new();
        format.expand_text(&ctx, &mut line, &mut Budget::new(MAX_STEPS))?;
        line.push('\n');
        Ok(line)
    }

    /// The rows of [`State::list_panes`].
    fn pane_listing(
        &self,
        scope: PaneScope,
        fields: PaneFields,
    ) -> Result<Vec<PaneRow>, CommandError> {
        self.check_rows(self.panes_in(scope)?, NARROW)?;
        let (sessions, only) = match scope {
            PaneScope::Window(id) => (vec![self.lone_window(id)?], None),
            PaneScope::Pane(id) => {
                let focus = self.focus_of_pane(id);
                let window = focus.ok_or(CommandError::PaneNotFound(id))?.window;
                (vec![self.lone_window(window)?], Some(id))
            }
            PaneScope::Session(id) => {
                let session = self.session(id)?;
                (vec![(session, by_index(session).collect())], None)
            }
            PaneScope::All => {
                let sessions = self.sessions_by_name().into_iter();
                let windows = |session| (session, by_index(session).collect());
                (sessions.map(windows).collect(), None)
            }
        };
        let attached = self.attached_counts();
        let base = self.config.windows.pane_base_index;
        Ok(sessions
            .into_iter()
            .flat_map(|(session, windows)| {
                let row = session_row(session, &attached);
                windows.into_iter().flat_map(move |window| {
                    pane_rows(
                        &window_row(&row, session, window),
                        window,
                        base,
                        fields,
                        only,
                    )
                })
            })
            .collect())
    }

    /// `window` and the session that holds it, as the one window of a
    /// listing.
    ///
    /// # Errors
    ///
    /// [`CommandError::WindowNotFound`] if the window does not exist.
    fn lone_window(&self, id: WindowId) -> Result<(&Session, Vec<&Window>), CommandError> {
        let (session, window) = self
            .window_in_session(id)
            .ok_or(CommandError::WindowNotFound(id))?;
        Ok((session, vec![window]))
    }

    /// How many panes `scope` holds, counted without collecting or sorting
    /// anything.
    ///
    /// # Errors
    ///
    /// As [`State::list_panes`], when the scope's session or window does not
    /// exist.
    fn panes_in(&self, scope: PaneScope) -> Result<usize, CommandError> {
        let in_session = |session: &Session| -> usize {
            session
                .windows
                .values()
                .map(|window| window.panes.len())
                .sum()
        };
        Ok(match scope {
            PaneScope::Window(id) => {
                let (_, window) = self
                    .window_in_session(id)
                    .ok_or(CommandError::WindowNotFound(id))?;
                window.panes.len()
            }
            PaneScope::Session(id) => in_session(self.session(id)?),
            PaneScope::All => self.sessions.values().map(in_session).sum(),
            PaneScope::Pane(id) => {
                self.focus_of_pane(id)
                    .ok_or(CommandError::PaneNotFound(id))?;
                1
            }
        })
    }

    /// Refuses a listing of `count` rows when that is more than a listing may
    /// have, naming how to `narrow` it.
    fn check_rows(&self, count: usize, narrow: Option<&'static str>) -> Result<(), CommandError> {
        let limit = self.limits.listing_rows;
        if count > limit {
            return Err(CommandError::ListingTooLong { limit, narrow });
        }
        Ok(())
    }

    /// One row per window of `session`, by index: the window's active
    /// pane, with the costly `fields` filled in. None when the session does
    /// not exist.
    pub(super) fn status_rows(&self, session: SessionId, fields: PaneFields) -> Vec<PaneRow> {
        let Some(session) = self.sessions.get(&session) else {
            return Vec::new();
        };
        let row = session_row(session, &self.attached_counts());
        let base = self.config.windows.pane_base_index;
        by_index(session)
            .flat_map(|window| {
                let window_row = window_row(&row, session, window);
                pane_rows(&window_row, window, base, fields, Some(window.active))
            })
            .collect()
    }

    /// Whether `session` exists.
    ///
    /// # Errors
    ///
    /// [`CommandError::UnknownSession`] if it does not.
    pub(super) fn has_session(&self, session: SessionId) -> Result<Outcome, CommandError> {
        self.session(session)?;
        Ok(Outcome::SessionFound { session })
    }

    /// Every session, ordered by name.
    pub(in crate::state) fn sessions_by_name(&self) -> Vec<&Session> {
        let mut sessions: Vec<&Session> = self.sessions.values().collect();
        sessions.sort_by(|a, b| a.name.cmp(&b.name));
        sessions
    }

    /// The session each attached client views, once per client, so a
    /// session two clients view comes twice.
    pub(in crate::state) fn viewed_sessions(&self) -> impl Iterator<Item = SessionId> + '_ {
        self.clients.values().filter_map(|client| client.attached)
    }

    /// How many clients are attached to each session that has any, in one
    /// pass over the clients.
    pub(in crate::state) fn attached_counts(&self) -> HashMap<SessionId, usize> {
        let mut counts = HashMap::new();
        for session in self.viewed_sessions() {
            *counts.entry(session).or_insert(0) += 1;
        }
        counts
    }
}

/// `session`, whose attached clients `attached` counts, as a listing
/// describes it.
pub(in crate::state) fn session_row(
    session: &Session,
    attached: &HashMap<SessionId, usize>,
) -> SessionRow {
    SessionRow {
        id: session.id,
        name: session.name.clone(),
        windows: session.windows.len(),
        attached: attached.get(&session.id).copied().unwrap_or(0),
        activity: session.activity,
    }
}

/// The windows of `session`, ordered by index.
pub(in crate::state) fn by_index(session: &Session) -> impl Iterator<Item = &Window> {
    let mut windows: Vec<&Window> = session.windows.values().collect();
    windows.sort_by_key(|window| window.index);
    windows.into_iter()
}

/// `window`, of `session` whose row is `session_row`, as a listing describes
/// it.
pub(in crate::state) fn window_row(
    session_row: &SessionRow,
    session: &Session,
    window: &Window,
) -> WindowRow {
    let agents = window.panes.values().filter_map(|pane| pane.agent.as_ref());
    WindowRow {
        session: session_row.clone(),
        id: window.id,
        index: window.index,
        name: window.name.clone(),
        active: session.active == window.id,
        last: session.last_windows.previous() == Some(window.id),
        zoomed: window.zoomed,
        highlighted: window.highlighted && session.active != window.id,
        panes: window.panes.len(),
        size: window.layout.size(),
        agent_state: agents.map(PaneAgent::shown).min(),
    }
}

/// The panes of `window`, whose row is `window_row`, in layout order and
/// numbered from `base`, or only the pane `only` when there is one, with the
/// costly `fields` filled in.
pub(in crate::state) fn pane_rows(
    window_row: &WindowRow,
    window: &Window,
    base: u32,
    fields: PaneFields,
    only: Option<PaneId>,
) -> Vec<PaneRow> {
    window
        .numbered_panes(base)
        .into_iter()
        .filter_map(|(index, id)| Some((index, window.panes.get(&id)?)))
        .filter(|(_, pane)| only.is_none_or(|id| pane.id == id))
        .map(|(index, pane)| {
            let probe = pane.handle.probe.as_deref();
            let mut row = PaneRow {
                window: window_row.clone(),
                id: pane.id,
                index,
                active: window.active == pane.id,
                size: pane.size,
                command: None,
                path: None,
                pid: probe.and_then(ProcessProbe::pid),
                history: pane.screen.scroll_position().1,
                title: pane.screen.title().to_owned(),
                owner: pane.owner,
                agent: pane.agent.as_ref().map(|agent| AgentRow {
                    label: agent.label.clone(),
                    state: agent.shown(),
                    since: agent.since(),
                }),
                exit: pane.exit(),
            };
            fill_costly(&mut row, probe, fields);
            row
        })
        .collect()
}

/// Asks `probe`, a pane's, for the costly `fields` and puts them in `row`,
/// leaving those `fields` does not name as they are.
pub(in crate::state) fn fill_costly(
    row: &mut PaneRow,
    probe: Option<&dyn ProcessProbe>,
    fields: PaneFields,
) {
    if fields.current_command {
        row.command = probe.and_then(ProcessProbe::command);
    }
    if fields.current_path {
        row.path = probe.and_then(ProcessProbe::directory);
    }
}

#[cfg(test)]
mod tests {
    use flummux_config::{Agents, RemainOnExit};
    use flummux_protocol::Size;

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, P2, Policy, WindowId, agent, denied_kind, human,
    };
    use crate::clock::MANUAL_START;
    use crate::command::{
        Axis, CommandKind, Outcome, PaneFields, PaneRow, PaneScope, SessionRow, WindowRow,
        WindowScope,
    };
    use crate::model::{PaneExit, PaneId, SessionId};
    use crate::testing::fixed_pid;

    /// The rows a person's `$cmd` lists, out of its `Outcome::$variant`.
    /// A macro because what varies is the variant.
    macro_rules! listed {
        ($h:expr, $cmd:expr, $variant:ident) => {{
            let cmd = $cmd;
            match $h.run(human(1), cmd.clone()) {
                Ok(Outcome::$variant { rows, .. }) => rows,
                other => panic!("{cmd:?}: {other:?}"),
            }
        }};
    }

    fn sessions(h: &mut Harness) -> Vec<SessionRow> {
        listed!(h, Command::ListSessions, SessionsListed)
    }

    fn windows(h: &mut Harness, scope: WindowScope) -> Vec<WindowRow> {
        listed!(h, Command::ListWindows { scope }, WindowsListed)
    }

    fn panes(h: &mut Harness, scope: PaneScope) -> Vec<PaneRow> {
        listed!(
            h,
            Command::ListPanes {
                scope,
                fields: PaneFields::ALL
            },
            PanesListed
        )
    }

    /// The four reads, aimed at `$0` where they take a target.
    fn the_reads() -> [Command; 4] {
        [
            Command::ListSessions,
            Command::ListWindows {
                scope: WindowScope::All,
            },
            Command::ListPanes {
                scope: PaneScope::All,
                fields: PaneFields::ALL,
            },
            Command::HasSession {
                session: SessionId(0),
            },
        ]
    }

    #[test]
    fn sessions_are_listed_by_name_with_their_windows_and_clients() {
        let mut h = Harness::safe();
        let _rx = h.client(1, 80, 24);
        h.create(Some("b"));
        h.create(Some("a"));
        h.new_window(0, false);
        h.attach(1, Some("b")).unwrap();
        let row = |id, name: &str, windows, attached| SessionRow {
            id: SessionId(id),
            name: name.into(),
            windows,
            attached,
            activity: MANUAL_START,
        };
        assert_eq!(sessions(&mut h), [row(1, "a", 1, 0), row(0, "b", 2, 1)]);
    }

    #[test]
    fn every_row_of_a_session_counts_its_attached_clients() {
        let mut h = Harness::safe();
        let _one = h.client(1, 80, 24);
        let _two = h.client(2, 80, 24);
        h.create(Some("a"));
        h.create(Some("b"));
        h.new_window(1, false);
        h.new_window(1, false);
        h.attach(1, Some("b")).unwrap();
        h.attach(2, Some("b")).unwrap();
        let counts = |rows: Vec<SessionRow>| {
            rows.into_iter()
                .map(|row| (row.name, row.attached))
                .collect::<Vec<_>>()
        };
        let (a, b) = (("a".to_owned(), 0), ("b".to_owned(), 2));
        assert_eq!(counts(sessions(&mut h)), [a.clone(), b.clone()]);
        let windows = windows(&mut h, WindowScope::All);
        let by_window = counts(windows.into_iter().map(|row| row.session).collect());
        assert_eq!(by_window, [a.clone(), b.clone(), b.clone(), b.clone()]);
        let panes = panes(&mut h, PaneScope::All);
        let by_pane = counts(panes.into_iter().map(|row| row.window.session).collect());
        assert_eq!(by_pane, [a, b.clone(), b.clone(), b]);
    }

    #[test]
    fn windows_are_listed_by_index_with_their_flags() {
        let mut h = Harness::safe();
        h.create(Some("a"));
        let (second, _) = h.new_window(0, true);
        h.split(1, Axis::LeftRight, false);
        h.run(
            human(1),
            Command::ZoomPane {
                window: second,
                pane: None,
            },
        )
        .unwrap();
        let rows = windows(&mut h, WindowScope::Session(SessionId(0)));
        let shown: Vec<_> = rows
            .iter()
            .map(|r| (r.id, r.index, r.active, r.last, r.zoomed, r.panes))
            .collect();
        assert_eq!(
            shown,
            [
                (WindowId(0), 0, false, true, false, 1),
                (second, 1, true, false, true, 2),
            ]
        );
        assert!(rows.iter().all(|r| r.session.name == "a"));
        assert_eq!(rows[0].size, Size::new(80, 24));
        let scope = WindowScope::Session(SessionId(0));
        let outcome = h.run(human(1), Command::ListWindows { scope });
        assert_eq!(outcome.ok(), Some(Outcome::WindowsListed { scope, rows }));

        h.create(Some("0"));
        let everywhere = windows(&mut h, WindowScope::All);
        let shown: Vec<_> = everywhere
            .iter()
            .map(|r| (r.session.name.as_str(), r.index))
            .collect();
        assert_eq!(shown, [("0", 0), ("a", 0), ("a", 1)]);
    }

    #[test]
    fn the_last_flag_moves_to_an_older_window_when_the_last_one_closes() {
        let mut h = Harness::safe();
        h.create(Some("a"));
        h.new_window(0, true);
        let (third, _) = h.new_window(0, true);
        h.state.pane_exited(PaneId(1));
        let rows = windows(&mut h, WindowScope::Session(SessionId(0)));
        let last: Vec<_> = rows.iter().map(|r| (r.id, r.last)).collect();
        assert_eq!(last, [(WindowId(0), true), (third, false)]);
    }

    /// `h` with session `a` of one window whose panes lie across it in the
    /// layout order `%0`, `%2`, `%1`.
    fn three_across(mut h: Harness) -> Harness {
        h.create(Some("a"));
        h.split(0, Axis::LeftRight, true);
        h.split(0, Axis::LeftRight, false);
        h
    }

    /// A session `a` whose window holds `%0`, `%2` and the active `%1`, in
    /// layout order, each with `vim` in the foreground.
    fn three_panes_running_vim() -> Harness {
        let mut h = three_across(Harness::safe());
        h.settle();
        *h.foreground.lock().unwrap() = Some("vim".into());
        h
    }

    #[test]
    fn panes_are_listed_in_layout_order_with_their_process() {
        let mut h = three_panes_running_vim();
        h.print_lines(0, 40);
        h.state.pane_output(P0, b"\x1b]2;build\x07");
        let rows = panes(&mut h, PaneScope::Window(WindowId(0)));
        let shown: Vec<_> = rows.iter().map(|r| (r.id, r.index, r.active)).collect();
        assert_eq!(shown, [(P0, 0, false), (P2, 1, false), (P1, 2, true)]);
        for row in &rows {
            assert_eq!(row.size, h.pane(row.id.0).size);
            assert_eq!(row.command.as_deref(), Some("vim"));
            assert_eq!(row.pid, Some(fixed_pid(row.id)));
            assert_eq!(row.window.id, WindowId(0));
        }
        assert!(rows[0].history > 0, "{:?}", rows[0]);
        assert_eq!(rows[1].history, 0);
        assert_eq!(rows[0].title, "build");
        assert_eq!(rows[1].title, "");
        assert_eq!(rows[2].title, "");
        assert_eq!(panes(&mut h, PaneScope::Session(SessionId(0))), rows);
        let scope = PaneScope::All;
        let outcome = h.run(
            human(1),
            Command::ListPanes {
                scope,
                fields: PaneFields::ALL,
            },
        );
        assert_eq!(outcome.ok(), Some(Outcome::PanesListed { scope, rows }));
    }

    #[test]
    fn pane_base_index_numbers_the_listed_panes_in_layout_order() {
        let mut h = three_across(Harness::with_options(|o| o.pane_base_index = 1));
        let rows = panes(&mut h, PaneScope::Window(WindowId(0)));
        let shown: Vec<_> = rows.iter().map(|r| (r.id, r.index)).collect();
        assert_eq!(shown, [(P0, 1), (P2, 2), (P1, 3)]);
    }

    #[test]
    fn numbered_panes_count_from_the_pane_base_in_layout_order() {
        let h = three_across(Harness::safe());
        let window = h.window_of(0);
        assert_eq!(window.numbered_panes(5), [(5, P0), (6, P2), (7, P1)]);
        assert_eq!(
            window.numbered_panes(u32::MAX - 1).last(),
            Some(&(u32::MAX, P1))
        );
    }

    #[test]
    fn panes_of_a_session_go_window_by_window() {
        let mut h = Harness::safe();
        h.create(Some("b"));
        h.create(Some("a"));
        h.new_window(0, false);
        let ids = |rows: Vec<PaneRow>| rows.iter().map(|r| r.id).collect::<Vec<_>>();
        let in_b = panes(&mut h, PaneScope::Session(SessionId(0)));
        assert_eq!(ids(in_b), [P0, P2]);
        assert_eq!(ids(panes(&mut h, PaneScope::All)), [P1, P0, P2]);
    }

    #[test]
    fn a_pane_listing_reads_the_foreground_only_when_asked() {
        let mut h = Harness::with_session();
        *h.foreground.lock().unwrap() = Some("vim".into());
        let cmd = Command::ListPanes {
            scope: PaneScope::All,
            fields: PaneFields::NONE,
        };
        let rows = listed!(h, cmd, PanesListed);
        assert_eq!(
            (rows[0].command.as_deref(), rows[0].pid),
            (None, Some(fixed_pid(P0)))
        );
        assert_eq!(h.foreground.lookups(), 0);
        let rows = panes(&mut h, PaneScope::All);
        assert_eq!(rows[0].command.as_deref(), Some("vim"));
        assert_eq!(h.foreground.lookups(), 1);
    }

    #[test]
    fn a_dead_pane_lists_how_its_process_ended() {
        let mut h = Harness::with_options(|o| o.remain_on_exit = RemainOnExit::On);
        h.create(None);
        h.split(0, Axis::LeftRight, false);
        h.state.process_exited(P0, PaneExit::Status(1));
        let rows = panes(&mut h, PaneScope::All);
        let exits: Vec<_> = rows.iter().map(|row| (row.id, row.exit)).collect();
        assert_eq!(exits, [(P0, Some(PaneExit::Status(1))), (P1, None)]);
    }

    #[test]
    fn a_pane_not_started_has_no_process() {
        let mut h = Harness::safe();
        h.holding_starts();
        *h.foreground.lock().unwrap() = Some("vim".into());
        h.foreground.set_directory("/srv");
        h.create(None);
        let rows = panes(&mut h, PaneScope::All);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].command.as_deref(), rows[0].pid), (None, None));
        assert_eq!(rows[0].path, None);
    }

    #[test]
    fn has_session_finds_a_session_and_names_one_that_is_missing() {
        let mut h = Harness::with_session();
        let found = h.run(
            human(1),
            Command::HasSession {
                session: SessionId(0),
            },
        );
        assert_eq!(
            found.ok(),
            Some(Outcome::SessionFound {
                session: SessionId(0)
            })
        );
        let missing = h.run(
            human(1),
            Command::HasSession {
                session: SessionId(9),
            },
        );
        assert_eq!(missing.unwrap_err().to_string(), "can't find session: $9");
    }

    #[test]
    fn a_listing_of_something_missing_names_it() {
        let mut h = Harness::with_session();
        let cases = [
            (
                Command::ListWindows {
                    scope: WindowScope::Session(SessionId(9)),
                },
                "can't find session: $9",
            ),
            (
                Command::ListPanes {
                    scope: PaneScope::Session(SessionId(9)),
                    fields: PaneFields::ALL,
                },
                "can't find session: $9",
            ),
            (
                Command::ListPanes {
                    scope: PaneScope::Window(WindowId(9)),
                    fields: PaneFields::ALL,
                },
                "can't find window: @9",
            ),
        ];
        for (cmd, expected) in cases {
            let error = h.run(human(1), cmd.clone()).unwrap_err();
            assert_eq!(error.to_string(), expected, "{cmd:?}");
        }
    }

    #[test]
    fn a_one_pane_listing_lists_that_pane() {
        let mut h = three_panes_running_vim();
        let rows = panes(&mut h, PaneScope::Pane(P2));
        let shown: Vec<_> = rows.iter().map(|r| (r.id, r.index, r.active)).collect();
        assert_eq!(shown, [(P2, 1, false)]);
        assert_eq!(rows[0].command.as_deref(), Some("vim"));
        let all = panes(&mut h, PaneScope::All);
        assert_eq!(rows[0], all[1]);
        let missing = Command::ListPanes {
            scope: PaneScope::Pane(PaneId(9)),
            fields: PaneFields::ALL,
        };
        let error = h.run(human(1), missing).unwrap_err();
        assert_eq!(error.to_string(), "can't find pane: %9");
    }

    #[test]
    fn agents_may_list_one_pane() {
        let mut h = Harness::with_session();
        let one = Command::ListPanes {
            scope: PaneScope::Pane(P0),
            fields: PaneFields::ALL,
        };
        let result = h.run(agent(1), one);
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn an_empty_server_lists_nothing() {
        let mut h = Harness::safe();
        assert_eq!(sessions(&mut h), []);
        assert_eq!(windows(&mut h, WindowScope::All), []);
        assert_eq!(panes(&mut h, PaneScope::All), []);
    }

    #[test]
    fn agents_may_list_and_test_for_sessions_by_default() {
        let mut h = Harness::with_session();
        for cmd in the_reads() {
            let result = h.run(agent(1), cmd.clone());
            assert!(result.is_ok(), "{cmd:?}: {result:?}");
        }
    }

    #[test]
    fn deny_tightens_listing() {
        let agents = Agents {
            deny: vec!["server.list".into()],
            ..Agents::default()
        };
        let mut h = Harness::new(Policy::from_config(&agents).unwrap(), INPUT_BACKLOG);
        h.create(None);
        for cmd in the_reads() {
            let denied = h.run(agent(1), cmd.clone());
            assert_eq!(
                denied_kind(&denied),
                Some(CommandKind::ServerList),
                "{cmd:?}"
            );
            let result = h.run(human(1), cmd.clone());
            assert!(result.is_ok(), "{cmd:?}: {result:?}");
        }
    }

    #[test]
    fn listing_changes_nothing() {
        let mut h = Harness::with_session();
        h.take_dirty(0);
        for cmd in the_reads() {
            h.run(human(1), cmd).unwrap();
        }
        assert!(!h.take_dirty(0));
    }
}
