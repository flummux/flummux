//! Delivering frames: each session's view, composed and sent to the clients
//! whose screens changed.

use std::collections::HashMap;
use std::ops::Range;

use crate::floating::Layer;
use crate::model::{
    Cause, ClientEntry, ClientId, HostModesSent, Message, Pane, Placement, Session, SessionId,
    StatusEntry, WindowId,
};
use crate::outbox::FrameDelivery;
use crate::render::{
    Bar, Cue, Grid, Look, Numbered, PaneView, Panel, Pulse, PulseOptions, View, bar_row,
    compose_window, diff, draw_panel, fit_window, frame_with_status, overlay_float,
    overlay_message_at, overlay_pane_numbers, status_row, window_area,
};
use crate::screen::Snapshot;
use crate::settings::PickerOptions;
use crate::state::State;
use crate::state::status::bar_of;
use crate::state::tree::Listings;

impl State {
    /// Removes the clients marked gone during this event. Removal can mark
    /// a client gone again (detaching it while its outbox is closed), so
    /// marks for clients already removed are discarded afterwards rather
    /// than acted on twice. Returns whether any client was removed.
    fn reap_gone(&mut self) -> bool {
        let gone = std::mem::take(&mut self.gone);
        let mut removed = false;
        for id in gone {
            if self.clients.contains_key(&id) {
                self.remove_client(id);
                removed = true;
            }
        }
        let clients = &self.clients;
        self.gone.retain(|id| clients.contains_key(id));
        removed
    }

    /// Fits the panes on show to the sizes commands gave their layouts since
    /// the last render, sends a frame to every client owed one
    /// ([`State::clients_to_draw`]), then removes the clients found gone
    /// during this event (closed outboxes, undeliverable `Detached`). Returns
    /// whether any were removed.
    pub(crate) fn render_dirty(&mut self) -> bool {
        let mut removed = false;
        // Removing a client can resize its session, which marks every other
        // viewer as needing a redraw; render again so that the panes are
        // fitted and that redraw is sent without waiting for the next event.
        loop {
            self.render_pass();
            if !self.reap_gone() {
                return removed;
            }
            removed = true;
        }
    }

    /// What `session`'s clients see: its active window's panes, laid out,
    /// or only its active pane when the window is zoomed.
    pub(crate) fn view(&self, session: SessionId) -> Option<View> {
        let window = self.sessions.get(&session)?.active_window()?;
        let mut panes = Vec::new();
        let mut active = 0;
        for (id, rect) in window.visible_rects() {
            let Some(pane) = window.panes.get(&id) else {
                continue;
            };
            if id == window.active {
                active = panes.len();
            }
            let (snapshot, scroll) = self.pane_shown(pane);
            panes.push(PaneView {
                rect,
                snapshot,
                scroll,
                border: pane.border_mark(self.tick).map(|(cause, mark)| Pulse {
                    options: pulse_options(&self.config.look, cause),
                    age: mark.age(self.tick),
                    length: mark.ticks,
                    cue: cue(cause, pane.owner.is_some()),
                }),
            });
        }
        Some(View {
            panes,
            separators: window.visible_separators(),
            active,
            size: window.layout.size(),
        })
    }

    /// What `pane` shows and its scroll marker: in copy mode, the copy with
    /// its selection and cursor and a marker even at the bottom; otherwise
    /// the live screen, with a marker only when scrolled back.
    fn pane_shown(&self, pane: &Pane) -> (Snapshot, Option<(usize, usize)>) {
        if let Some(copy) = &pane.copy {
            let modes = pane.screen.pane_modes().term;
            let (look, keys) = (&self.config.look, self.config.copy.keys);
            let snapshot = copy.snapshot(pane.size, modes, look, keys);
            return (snapshot, Some(copy.position(pane.size.rows)));
        }
        let (offset, history) = pane.screen.scroll_position();
        let scroll = (offset > 0).then_some((offset, history));
        (pane.screen.snapshot(), scroll)
    }

    /// The panes on show in `session`'s active window, only the zoomed pane
    /// when it is zoomed, each with its number.
    pub(crate) fn numbered_view(&self, session: SessionId) -> Vec<Numbered> {
        let Some(window) = self.sessions.get(&session).and_then(Session::active_window) else {
            return Vec::new();
        };
        let numbers = window.numbered_panes(self.config.windows.pane_base_index);
        window
            .visible_rects()
            .into_iter()
            .filter_map(|(id, rect)| {
                let &(number, _) = numbers.iter().find(|(_, pane)| *pane == id)?;
                Some(Numbered {
                    rect,
                    number,
                    active: id == window.active,
                })
            })
            .collect()
    }

    /// The pane numbers `client` shows over `session`: none unless its
    /// numbers are up for the window on show.
    fn numbers_shown(&self, client: ClientId, session: SessionId) -> Vec<Numbered> {
        match self.picker_on_show(client) {
            Some(_) => self.numbered_view(session),
            None => Vec::new(),
        }
    }

    /// The clients owed a frame, each with its session, where the trees on
    /// show now have the rows `listings`: those whose session changed or who
    /// need a full redraw, those a pane on show printed for, unless a tree
    /// covers it, and those whose tree lists or previews something that
    /// changed, or shows what agents did when they have done more.
    fn clients_to_draw(&self, listings: &Listings) -> Vec<(ClientId, SessionId)> {
        let drawn_from = &self.trees_drawn_from;
        self.clients
            .iter()
            .filter_map(|(&id, client)| {
                let session = self.sessions.get(&client.attached?)?;
                let tree = self.activity_is_stale(id).or_else(|| {
                    let shown = self.tree_reads(id)?;
                    let moved = listings.get(&shown) != drawn_from.get(&shown);
                    Some(self.trees_stale || moved || self.preview_is_stale(id))
                });
                let changed = session.dirty || tree.unwrap_or(session.printed);
                (changed || client.needs_full).then_some((id, session.id))
            })
            .collect()
    }

    /// Alerts the clients of each session a bell rang in since the last
    /// pass, clears the highlight flag of every window a client shows, but
    /// for panes behind its zoomed one, fits every pane on show to its
    /// layout, then sends one round of frames to every client that needs one,
    /// after the host modes of every client that is owed them or that is
    /// attached and whose terminal is now to report another level of the
    /// mouse, or to start or stop reporting its focus.
    fn render_pass(&mut self) {
        self.deliver_bells();
        self.clear_shown_flags();
        self.settle_sizes();
        self.schedule_names();
        self.refresh_status();
        let reports_focus = self.host_reports_focus();
        let owed: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|&(&id, client)| match client.host_modes {
                HostModesSent::Owed => true,
                HostModesSent::Current {
                    mouse,
                    focus_events,
                } => {
                    client.attached.is_some()
                        && (focus_events != reports_focus || self.host_mouse(id) != mouse)
                }
            })
            .map(|(&id, _)| id)
            .collect();
        for id in owed {
            self.send_host_modes(id);
        }
        self.send_titles();
        let listings = self.rows_on_show();
        let wanted = self.clients_to_draw(&listings);
        // One view per session per pass, shared by all its viewers.
        let mut views: HashMap<SessionId, Option<View>> = HashMap::new();
        let (look, picker) = (self.config.look, self.config.picker);
        for (id, session) in wanted {
            let numbers = self.numbers_shown(id, session);
            let tree = self.refresh_activity(id).or_else(|| {
                let shown = self.tree_reads(id)?;
                self.refresh_tree(id, listings.get(&shown)?)
            });
            let view = views.entry(session).or_insert_with(|| self.view(session));
            let bar = bar_of(&self.status, &self.config.status, session);
            let active = self.sessions.get(&session).map(|s| s.active);
            let (Some(window), Some(view), Some(client)) =
                (active, view.as_ref(), self.clients.get_mut(&id))
            else {
                continue;
            };
            let numbered = (numbers.as_slice(), picker);
            let delivery = send_frame(
                id,
                client,
                (window, view),
                tree.as_ref(),
                &look,
                numbered,
                bar,
            );
            if delivery == FrameDelivery::Closed {
                self.gone.push(id);
            }
        }
        for session in self.sessions.values_mut() {
            session.dirty = false;
            session.printed = false;
        }
        self.trees_stale = false;
        self.trees_drawn_from = listings;
    }
}

/// The pulse effects and colour for a highlight that marks `cause`.
fn pulse_options(look: &Look, cause: Cause) -> PulseOptions {
    match cause {
        Cause::Activity => look.pulse,
        Cause::Asked => PulseOptions {
            highlight: look.highlight_pane,
            ..look.pulse
        },
    }
}

/// What a highlight that marks `cause` shows, on a pane an agent created
/// when `owned`.
fn cue(cause: Cause, owned: bool) -> Cue {
    match (cause, owned) {
        (Cause::Activity, _) => Cue::Mark,
        (Cause::Asked, false) => Cue::Request,
        (Cause::Asked, true) => Cue::RequestOverMark,
    }
}

/// Composes `view`, the window `shown` as its session shows it, for
/// `client`, with the pane `numbers` over the window in
/// the colours `picker` gives, then fits the window to the client's window
/// area, puts `bar` on its row when the client's terminal has room for it,
/// draws over it `tree`, the tree on its screen laid out for this frame in
/// the rows the bar leaves, if it shows one, then the client's messages and
/// question, as [`overlay_messages`] does, and its prompt, and offers it the difference
/// from its last frame. Messages are drawn over a tree, so they show while it
/// is up, and under a prompt.
///
/// A frame the client has not taken yet is replaced rather than queued
/// behind, so a client that falls behind gets the current screen next
/// instead of replaying everything it missed. The replacement is a full
/// frame: the client never saw the frame it would be diffed against.
fn send_frame(
    id: ClientId,
    client: &mut ClientEntry,
    (shown, view): (WindowId, &View),
    tree: Option<&Panel>,
    look: &Look,
    (numbers, picker): (&[Numbered], PickerOptions),
    bar: Option<(Bar<'_>, &[WindowId])>,
) -> FrameDelivery {
    let position = bar.map(|(bar, _)| bar.position);
    let mut window = compose_window(view, look);
    overlay_pane_numbers(&mut window, numbers, picker.colour, picker.active);
    let (mut grid, offset) = fit_window(window, window_area(client.size, position), look);
    let bar_at = bar_row(client.size, position);
    let mut entries = Vec::new();
    if let (Some((bar, windows)), Some(row)) = (bar, bar_at) {
        let status = status_row(&bar, client.size.cols);
        grid = frame_with_status(grid, client.size, row, &status.cells);
        if client.message.is_none() {
            entries = bar_entries(status.entries, windows);
        }
    }
    if let Some(tree) = tree {
        draw_box(&mut grid, (Layer::Tree, tree), look);
    }
    let boxes = client
        .boxes
        .panels()
        .filter(|(layer, _)| *layer > Layer::Tree);
    let (upto_warnings, over): (Vec<_>, Vec<_>) =
        boxes.partition(|(layer, _)| *layer <= Layer::Warning);
    let mut in_sight = |grid: &Grid, panel: &Panel| {
        if let Some(covered) = bar_at.and_then(|row| panel.columns_on(grid, row)) {
            entries = uncovered(std::mem::take(&mut entries), &covered);
        }
    };
    for (_, panel) in &upto_warnings {
        in_sight(&grid, panel);
    }
    overlay_messages(
        &mut grid,
        client.message.as_ref(),
        &upto_warnings,
        bar_at,
        look,
    );
    for boxed in over {
        in_sight(&grid, boxed.1);
        draw_box(&mut grid, boxed, look);
    }
    let waiting = client.tx.frame_waiting();
    if waiting {
        tracing::trace!(client = %id, "frame not taken yet; replacing it with a full one");
    }
    let prev = if client.needs_full || waiting {
        None
    } else {
        client.last_frame.as_ref()
    };
    let delivery = client.tx.send_frame(diff(prev, &grid));
    if delivery == FrameDelivery::Closed {
        tracing::debug!(client = %id, "client already disconnected");
    } else {
        client.last_frame = Some(grid);
        let replaced = delivery == FrameDelivery::Replaced;
        let placement = Placement {
            offset,
            bar: bar_at,
            window: Some(shown),
            entries,
        };
        client.offsets.queue(placement, replaced);
        client.needs_full = false;
        client.boxes.note_drawn();
    }
    delivery
}

/// Draws `panel`, a box in `layer`, over `grid`. Every box that takes keys
/// takes the cursor too.
fn draw_box(grid: &mut Grid, (layer, panel): (Layer, &Panel), look: &Look) {
    match layer {
        Layer::Message => draw_panel(grid, panel, look),
        Layer::Tree | Layer::Question | Layer::Warning | Layer::Prompt => {
            overlay_float(grid, panel, look);
        }
    }
}

/// Draws a client's messages over `grid`: `boxes`, those up to a warning's, a
/// question's between a message's and a warning's among them, and `message`,
/// its line, under them or, when it is a warning, over them, so
/// that no message hides a warning on the line. The line takes the bar's row,
/// `bar_at`, while there is one, else the last.
fn overlay_messages(
    grid: &mut Grid,
    message: Option<&Message>,
    boxes: &[(Layer, &Panel)],
    bar_at: Option<u16>,
    look: &Look,
) {
    let draw_line = |grid: &mut Grid, warning: bool| {
        let row = bar_at.or(grid.size.rows.checked_sub(1));
        if let (Some(row), Some(line)) = (row, message.filter(|m| m.warning == warning)) {
            overlay_message_at(&mut grid.cells, grid.size, row, &line.cells);
        }
    };
    draw_line(grid, false);
    for &boxed in boxes {
        draw_box(grid, boxed, look);
    }
    draw_line(grid, true);
}

/// The entries the bar shows: `columns` of each of `windows`, by index,
/// leaving out those not shown.
fn bar_entries(columns: Vec<Range<u16>>, windows: &[WindowId]) -> Vec<StatusEntry> {
    columns
        .into_iter()
        .zip(windows)
        .filter(|(cols, _)| !cols.is_empty())
        .map(|(cols, &window)| StatusEntry { cols, window })
        .collect()
}

/// The columns of `entries` left in sight once a box changes the columns
/// `covered` of the bar: an entry covered in part keeps the columns either
/// side.
fn uncovered(entries: Vec<StatusEntry>, covered: &Range<u16>) -> Vec<StatusEntry> {
    entries
        .into_iter()
        .flat_map(|StatusEntry { cols, window }| {
            [
                cols.start..cols.end.min(covered.start),
                cols.start.max(covered.end)..cols.end,
            ]
            .into_iter()
            .filter(|cols| !cols.is_empty())
            .map(move |cols| StatusEntry { cols, window })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use flummux_config::MessageType;
    use flummux_protocol::{Color, Size};

    use crate::command::Axis;
    use crate::floating::tests::{Y, float};
    use crate::model::{ClientId, PaneId, SessionId, StatusEntry};
    use crate::outbox::OutboxReceiver;
    use crate::state::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, WindowId, human, panned, select_window,
    };

    /// Renders what changed and returns how many cells of client 1's last
    /// frame have `colour` as their background.
    fn painted(h: &mut Harness, colour: Color) -> usize {
        columns_painted(h, 1, colour).len()
    }

    /// Renders what changed and returns the column of each cell of client
    /// `n`'s last frame that has `colour` as its background.
    fn columns_painted(h: &mut Harness, n: u64, colour: Color) -> Vec<u16> {
        h.state.render_dirty();
        let Some(grid) = h.state.clients[&ClientId(n)].last_frame.as_ref() else {
            return Vec::new();
        };
        let columns = (0..grid.size.rows).flat_map(|_| 0..grid.size.cols);
        let cells = grid.cells.iter().zip(columns);
        cells
            .filter_map(|(cell, col)| (cell.bg == colour).then_some(col))
            .collect()
    }

    /// Renders what changed and returns the DECSCUSR number of the cursor in
    /// client `n`'s last frame.
    fn cursor_style(h: &mut Harness, n: u64) -> u16 {
        h.state.render_dirty();
        let frame = h.state.clients[&ClientId(n)].last_frame.as_ref();
        frame.unwrap().cursor.style.decscusr()
    }

    #[test]
    fn frames_carry_the_active_panes_cursor_style() {
        let (mut h, _rx) = Harness::viewing_pair();
        h.state.pane_output(P0, b"\x1b[6 q");
        h.state.pane_output(P1, b"\x1b[3 q");
        assert_eq!(cursor_style(&mut h, 1), 6);
        h.human_selects(1);
        assert_eq!(cursor_style(&mut h, 1), 3);
        h.state.pane_output(P0, b"\x1b[4 q");
        assert_eq!(cursor_style(&mut h, 1), 3, "%0 is not active");
        h.run(human(1), Command::KillPane { pane: P1 }).unwrap();
        assert_eq!(cursor_style(&mut h, 1), 4);

        h.new_window(0, true);
        assert_eq!(cursor_style(&mut h, 1), 0);
        h.run(human(1), select_window(WindowId(0))).unwrap();
        assert_eq!(cursor_style(&mut h, 1), 4);

        h.create(Some("b"));
        h.attach(1, Some("b")).unwrap();
        assert_eq!(cursor_style(&mut h, 1), 0);
        h.attach(1, Some("a")).unwrap();
        assert_eq!(cursor_style(&mut h, 1), 4);
    }

    #[test]
    fn a_client_that_attaches_later_gets_the_cursor_style() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.state.pane_output(P0, b"\x1b[6 q");
        h.state.render_dirty();
        let _late = h.client(2, 80, 24);
        h.attach(2, Some("a")).unwrap();
        assert_eq!(cursor_style(&mut h, 2), 6);
    }

    #[test]
    fn the_numbers_are_drawn_before_the_window_is_fitted() {
        let (red, blue) = (Color::Indexed(1), Color::Indexed(4));
        let (mut h, _outboxes) = panned();
        let numbers = Command::DisplayPanes {
            client: ClientId(2),
        };
        h.run(human(2), numbers).unwrap();
        let active = columns_painted(&mut h, 2, red);
        assert_eq!(active.len(), 8, "a big 1 over the active %1");
        assert!(
            active.iter().all(|col| (19..=21).contains(col)),
            "window columns 59 to 61 are client 2's 19 to 21: {active:?}"
        );
        assert_eq!(columns_painted(&mut h, 2, blue), [], "%0 is out of view");
    }

    #[test]
    fn frames_show_numbers_only_while_the_picker_is_up() {
        let (red, blue) = (Color::Indexed(1), Color::Indexed(4));
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        assert_eq!(painted(&mut h, red), 0);
        let numbers = Command::DisplayPanes {
            client: ClientId(1),
        };
        h.run(human(1), numbers).unwrap();
        assert_eq!(painted(&mut h, red), 12, "a big 0 over the active %0");
        assert_eq!(painted(&mut h, blue), 8, "a big 1 over %1");
        h.input(1, b"x");
        assert_eq!(painted(&mut h, red), 0);
    }

    #[test]
    fn a_zoomed_window_numbers_only_the_zoomed_pane_with_its_own_number() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, true)]);
        h.run(
            human(1),
            Command::ZoomPane {
                window: WindowId(0),
                pane: None,
            },
        )
        .unwrap();
        let [shown] = &h.state.numbered_view(SessionId(0))[..] else {
            panic!("a zoomed window numbers one pane");
        };
        assert_eq!((shown.number, shown.active), (1, true));
        assert_eq!(shown.rect.size(), Size::new(80, 24));
    }

    #[test]
    fn zoomed_view_is_the_active_pane_over_the_whole_window() {
        let (mut h, _rx) =
            Harness::viewing_split(&[(0, Axis::LeftRight, false), (0, Axis::TopBottom, true)]);
        h.state.pane_output(PaneId(2), b"zoomed");
        let zoom = Command::ZoomPane {
            window: WindowId(0),
            pane: None,
        };
        h.run(human(1), zoom).unwrap();
        let view = h.state.view(SessionId(0)).unwrap();
        let [shown] = &view.panes[..] else {
            panic!("a zoomed view shows one pane: {:?}", view.panes.len());
        };
        assert_eq!((shown.rect.col, shown.rect.row), (0, 0));
        assert_eq!(shown.rect.size(), Size::new(80, 24));
        assert_eq!(shown.snapshot.cells[0].ch, 'z');
        assert_eq!((view.separators.len(), view.active), (0, 0));
    }

    /// Puts a box over client 1's bar, on its columns 10 to 69, and renders.
    fn cover_the_bar(h: &mut Harness) {
        let tall = format!("{}{}", "x".repeat(56), "\nx".repeat(21));
        h.state.open_float(ClientId(1), float(&tall, &[Y], None));
        h.state.render_dirty();
    }

    /// Client 1 viewing a session of three windows listed on its bar as
    /// `0:w*`, `1:w` and `2:w`, with the ids of the last two.
    fn three_listed() -> (Harness, OutboxReceiver, [WindowId; 2]) {
        let (mut h, rx) = Harness::viewing_options(|o| {
            o.window_status_format = "#I:w".into();
            o.window_status_current_format = "#I:w*".into();
        });
        let (one, _) = h.new_window(0, false);
        let (two, _) = h.new_window(0, false);
        (h, rx, [one, two])
    }

    /// The window-list entries recorded with client 1's last frame.
    fn entries(h: &Harness) -> &[StatusEntry] {
        &h.state.clients[&ClientId(1)].offsets.shown(false).entries
    }

    #[test]
    fn a_frame_records_where_each_window_entry_is_drawn_unless_a_message_covers_it() {
        let (mut h, _rx, [one, two]) = three_listed();
        h.state.render_dirty();
        assert_eq!(
            entries(&h),
            [
                StatusEntry {
                    cols: 4..8,
                    window: WindowId(0)
                },
                StatusEntry {
                    cols: 9..12,
                    window: one
                },
                StatusEntry {
                    cols: 13..16,
                    window: two
                },
            ]
        );
        h.state.config.message.kind = MessageType::Line;
        h.show_message(1, "hi");
        h.state.render_dirty();
        assert_eq!(entries(&h), []);
    }

    #[test]
    fn a_frame_records_only_the_entry_columns_a_box_leaves_in_sight() {
        let (mut h, _rx, [one, _]) = three_listed();
        cover_the_bar(&mut h);
        assert_eq!(
            entries(&h),
            [
                StatusEntry {
                    cols: 4..8,
                    window: WindowId(0)
                },
                StatusEntry {
                    cols: 9..10,
                    window: one
                },
            ]
        );
    }

    #[test]
    fn half_a_wide_character_a_box_edge_cuts_is_no_target() {
        let (mut h, _rx) = Harness::viewing_options(|o| {
            o.status_right = String::new();
            o.window_status_current_format = "#I:w*".into();
            o.window_status_format = format!("世{}世y", "x".repeat(58));
        });
        let (one, _) = h.new_window(0, false);
        h.state.render_dirty();
        let listed = entries(&h).last().map(|entry| entry.cols.clone());
        assert_eq!(listed, Some(9..72), "the edges cut the wide characters");
        cover_the_bar(&mut h);
        let y = StatusEntry {
            cols: 71..72,
            window: one,
        };
        let left = entries(&h).iter().filter(|entry| entry.window == one);
        assert!(
            left.eq([&y]),
            "only the y is still in sight: {:?}",
            entries(&h)
        );
    }
}
