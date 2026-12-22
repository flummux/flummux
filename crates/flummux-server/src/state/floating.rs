//! A client's floating boxes: opening them, ending them, and telling each
//! box's opener how it ended.

use flummux_config::{BoxPosition, MessageType, StatusPosition};
use flummux_protocol::Size;

use crate::command::{CommandError, Outcome};
use crate::floating::{Ended, Ending, Float, Floats, Opener, Screen};
use crate::layout::Rect;
use crate::model::ClientId;
use crate::notices::Notice;
use crate::render::{bar_row, window_area};
use crate::state::State;
use crate::state::copy_mode::SEARCH_PROMPT;
use crate::state::prompt::RENAME_PROMPT;

/// What a prompt opened by `opener` is called in a message; `None` for a
/// box that is not a prompt.
fn prompt_name(opener: &Opener) -> Option<&'static str> {
    match opener {
        Opener::Rename(_) => Some(RENAME_PROMPT),
        Opener::Search(_) => Some(SEARCH_PROMPT),
        _ => None,
    }
}

impl State {
    /// Queues `float` on `client`, showing it at once if no box is up. A
    /// client that is unknown or attached to no session cannot see it, so
    /// the box ends [`Ending::Gone`].
    pub(crate) fn open_float(&mut self, client: ClientId, float: Float) {
        let now = self.clock.now();
        let attached = self
            .clients
            .get(&client)
            .is_some_and(|entry| entry.attached.is_some());
        let Some((floats, screen, position)) = self.floats_and_place(client).filter(|_| attached)
        else {
            self.float_ended(client, vec![(float, Ending::Gone)]);
            return;
        };
        let was_showing = floats.shown().is_some();
        let ended = floats.open(float, screen, position, now);
        let shows = floats.shown().is_some();
        self.floats_changed(client, ended, shows && !was_showing);
    }

    /// Ends the box on `client`'s screen as `ending`, and shows the next.
    pub(crate) fn end_shown_float(&mut self, client: ClientId, ending: Ending) {
        let now = self.clock.now();
        self.with_floats(client, |floats, screen, position| {
            floats.end_shown(ending, screen, position, now)
        });
    }

    /// Ends every box on screen whose time is up, client by client in id
    /// order, and shows the box behind each.
    pub(crate) fn expire_floats(&mut self) {
        let now = self.clock.now();
        for client in self.clients_due(now, |entry| entry.floats.due()) {
            self.with_floats(client, |floats, screen, position| {
                floats.expire(screen, position, now)
            });
        }
    }

    /// Ends every box `client` has, as [`Ending::Gone`]: it is detaching,
    /// leaving, or has lost its session.
    pub(in crate::state) fn close_floats(&mut self, client: ClientId) {
        self.with_floats(client, |floats, _, _| floats.close_all());
    }

    /// Lays `client`'s box out again for its new size, status bar or
    /// `[options.prompt]` position, ending it when it no longer fits.
    pub(in crate::state) fn resize_floats(&mut self, client: ClientId) {
        let now = self.clock.now();
        let Some((floats, screen, position)) = self.floats_and_place(client) else {
            return;
        };
        let ended = floats.resize(screen, position, now);
        let shows = floats.shown().is_some();
        self.floats_changed(client, ended, shows);
    }

    /// Takes back the first of `client`'s boxes `wanted` picks, shown or
    /// waiting, telling its opener it ended [`Ending::Withdrawn`]. Nothing
    /// for an unknown client.
    pub(crate) fn withdraw_float(&mut self, client: ClientId, wanted: impl Fn(&Float) -> bool) {
        let now = self.clock.now();
        self.with_floats(client, |floats, screen, position| {
            floats.withdraw(wanted, screen, position, now)
        });
    }

    /// Runs `change` on `client`'s boxes with its screen and the position
    /// boxes take, then hands back what ended. Nothing for an unknown client.
    fn with_floats(
        &mut self,
        client: ClientId,
        change: impl FnOnce(&mut Floats, Screen, BoxPosition) -> Ended,
    ) {
        let Some((floats, screen, position)) = self.floats_and_place(client) else {
            return;
        };
        let ended = change(floats, screen, position);
        self.floats_changed(client, ended, false);
    }

    /// `client`'s boxes, with the screen they are laid out on and the
    /// `[options.prompt]` position they take there. `None` for an unknown
    /// client.
    pub(in crate::state) fn floats_and_place(
        &mut self,
        client: ClientId,
    ) -> Option<(&mut Floats, Screen, BoxPosition)> {
        let entry = self.clients.get_mut(&client)?;
        let screen = screen_of(entry.size, self.config.status.position);
        Some((&mut entry.floats, screen, self.config.prompt.position))
    }

    /// Hands `ended` back and has `client`'s session redrawn when a box
    /// ended or `shown` says one was drawn or moved. A tree on the client's
    /// screen takes its mouse, so it ends the client's gesture.
    fn floats_changed(&mut self, client: ClientId, ended: Ended, shown: bool) {
        let shows_tree = self
            .clients
            .get(&client)
            .is_some_and(|entry| entry.floats.shows_tree());
        if shows_tree {
            self.end_gesture(client);
        }
        let redraw = shown || !ended.is_empty();
        self.float_ended(client, ended);
        if redraw {
            self.redraw_client(client);
        }
    }

    /// Tells each box's opener how it ended: the one place every ending of
    /// every box goes. A box that only shows and cannot be drawn puts its
    /// body on the message line instead, so its text is not lost.
    fn float_ended(&mut self, client: ClientId, ended: Ended) {
        for (float, ending) in ended {
            if ending == Ending::CannotShow
                && !float.asks()
                && let Err(err) = self.show_float_on_line(client, &float)
            {
                tracing::debug!(%client, %err, "no row for a box that cannot show");
            }
            let entered = if let (Ending::Entered, Some(entry)) = (ending, &float.entry) {
                Some(entry.text())
            } else {
                if let Some(what) = prompt_name(&float.opener) {
                    self.tell_why_it_closed(client, ending, what);
                }
                None
            };
            match float.opener {
                Opener::Message => tracing::debug!(%client, %ending, "message box closed"),
                Opener::Confirm(prompt) => self.prompt_ended(prompt, client, ending),
                Opener::Rename(renaming) => {
                    if let Some(text) = entered {
                        self.rename_entered(client, renaming, text);
                    }
                }
                Opener::Tree => self.tree_ended(client, ending),
                Opener::Search(searching) => {
                    if let Some(text) = entered {
                        self.search_entered(client, searching, text);
                    }
                }
            }
        }
    }

    /// Shows `float`'s text on `client`'s message line, for the time it had
    /// as a box.
    fn show_float_on_line(
        &mut self,
        client: ClientId,
        float: &Float,
    ) -> Result<Outcome, CommandError> {
        let line = Notice {
            kind: MessageType::Line,
            lasts: float.lasts,
            ..self.text_notice(float.content.body.clone())
        };
        self.show_notice(client, line)
    }

    /// Tells `client` in a message why the box it opened as `what`
    /// closed when that was for want of room: `ending` is
    /// [`Ending::CannotShow`] (the screen is too small for it) or
    /// [`Ending::Displaced`] (eight boxes that ask already wait). Returns
    /// whether it was; any other ending shows nothing.
    pub(in crate::state) fn tell_why_it_closed(
        &mut self,
        client: ClientId,
        ending: Ending,
        what: &str,
    ) -> bool {
        let text = match ending {
            Ending::CannotShow => format!("the screen is too small for {what}"),
            Ending::Displaced => format!("too many boxes are waiting for {what}"),
            _ => return false,
        };
        if let Err(err) = self.display_message(client, text) {
            tracing::debug!(%client, %err, %ending, "no room to say why {what} closed");
        }
        true
    }

    /// `client`'s boxes, the one on screen first; none for an unknown
    /// client.
    #[cfg(test)]
    pub(crate) fn floats_on(&self, client: ClientId) -> Vec<&Float> {
        self.clients
            .get(&client)
            .map(|entry| entry.floats.iter().collect())
            .unwrap_or_default()
    }
}

/// A client's terminal of `size` with the status bar at `bar`, as its
/// boxes are laid out on it.
pub(in crate::state) fn screen_of(size: Size, bar: Option<StatusPosition>) -> Screen {
    let window = window_area(size, bar);
    Screen {
        size,
        window: Rect {
            col: 0,
            row: u16::from(bar_row(size, bar) == Some(0)),
            cols: window.cols,
            rows: window.rows,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_protocol::{Cell, Size};

    use crate::floating::tests::{N, Y, float};
    use crate::floating::{ANSWER_GUARD, Content, Ending, Float, Opener, Renaming, Shown};
    use crate::model::{ClientId, SessionId};
    use crate::outbox::OutboxReceiver;
    use crate::render::compose;
    use crate::state::harness::{
        Command, Harness, INPUT_BACKLOG, P0, Painted, drain, human, row_message,
    };
    use crate::testing::config_from;

    const ONE_SECOND: Duration = Duration::from_secs(1);

    /// The cells client 1 would see of session `a` with no box up.
    fn composed_without_a_box(h: &Harness) -> Vec<Cell> {
        let view = h.state.view(SessionId(0)).unwrap();
        compose(Size::new(80, 24), &view, &h.state.config.look).cells
    }

    fn floats_of(h: &Harness, client: u64) -> usize {
        h.state
            .clients
            .get(&ClientId(client))
            .map_or(0, |c| c.floats.len())
    }

    /// The box on client 1's screen.
    fn shown(h: &Harness) -> &Shown {
        h.state.clients[&ClientId(1)].floats.shown().unwrap()
    }

    fn shows_a_box(h: &Harness, client: u64) -> bool {
        h.state.clients[&ClientId(client)].floats.shown().is_some()
    }

    /// Opens one asking and two showing boxes on client 1, each with a time.
    fn open_three(h: &mut Harness) {
        h.state
            .open_float(ClientId(1), float("q", &[Y, N], Some(5 * ONE_SECOND)));
        h.state
            .open_float(ClientId(1), float("a", &[], Some(ONE_SECOND)));
        h.state
            .open_float(ClientId(1), float("b", &[], Some(ONE_SECOND)));
        assert_eq!(floats_of(h, 1), 3);
        assert!(h.state.next_deadline().is_some());
    }

    #[test]
    fn every_way_a_client_goes_settles_its_boxes() {
        let ways: [fn(&mut Harness); 4] = [
            |h| h.detach(1),
            |h| {
                let kill = Command::KillSession {
                    session: SessionId(0),
                };
                h.run(human(1), kill).unwrap();
            },
            |h| h.state.remove_client(ClientId(1)),
            |h| h.state.stop_server(),
        ];
        for (n, way) in ways.into_iter().enumerate() {
            let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
            open_three(&mut h);
            way(&mut h);
            assert_eq!(floats_of(&h, 1), 0, "way {n}");
            assert_eq!(h.state.next_deadline(), None, "way {n}");
        }
    }

    #[test]
    fn boxes_on_two_clients_due_together_both_end() {
        let (mut h, _rxs) = Harness::viewed_twice(Size::new(80, 24));
        for client in [1, 2] {
            h.state
                .open_float(ClientId(client), float("hi", &[], Some(ONE_SECOND)));
            assert!(shows_a_box(&h, client));
        }
        h.clock.advance(ONE_SECOND);
        assert!(h.state.deadline_due());
        h.state.expire_floats();
        assert!(!shows_a_box(&h, 1) && !shows_a_box(&h, 2));
        assert_eq!(h.state.next_deadline(), None);
    }

    #[test]
    fn a_box_that_cannot_be_drawn_falls_back_or_cannot_show() {
        let long = "x".repeat(200);
        let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, Size::new(20, 5));
        h.state.open_float(ClientId(1), float(&long, &[], None));
        assert_eq!(floats_of(&h, 1), 0);
        assert_eq!(row_message(&h).as_deref(), Some(long.as_str()));
        let cells = &h.state.clients[&ClientId(1)]
            .message
            .as_ref()
            .unwrap()
            .cells;
        assert_eq!(cells.len(), 20);

        let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, Size::new(20, 5));
        h.state.open_float(ClientId(1), float(&long, &[Y], None));
        assert_eq!(floats_of(&h, 1), 0);
        assert_eq!(row_message(&h), None);
    }

    #[test]
    fn a_box_that_stops_fitting_on_a_resize_falls_back_to_the_row() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.state.open_float(ClientId(1), float("hello", &[], None));
        assert!(shows_a_box(&h, 1));
        h.resize(1, Size::new(5, 5)).unwrap();
        assert_eq!(floats_of(&h, 1), 0);
        assert_eq!(row_message(&h).as_deref(), Some("hello"));
    }

    #[test]
    fn an_unattached_client_gets_no_box() {
        let (mut h, _rxs) = Harness::two_clients_and_a();
        h.state.open_float(ClientId(1), float("hi", &[], None));
        h.state.open_float(ClientId(9), float("hi", &[], None));
        assert_eq!(floats_of(&h, 1), 0);
        assert_eq!(h.state.next_deadline(), None);
    }

    #[test]
    fn an_asking_box_ends_at_its_deadline() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let start = h.state.now();
        h.state
            .open_float(ClientId(1), float("q", &[Y], Some(2 * ONE_SECOND)));
        assert_eq!(h.state.next_deadline(), Some(start + 2 * ONE_SECOND));
        h.clock.advance(Duration::from_millis(1999));
        h.state.expire_floats();
        assert!(shows_a_box(&h, 1));
        h.clock.advance(Duration::from_millis(1));
        h.state.expire_floats();
        assert!(!shows_a_box(&h, 1));
        assert_eq!(row_message(&h), None);
        assert_eq!(h.state.next_deadline(), None);
    }

    /// A harness whose client views a session, with the screen it paints.
    fn viewing_painted() -> (Harness, OutboxReceiver, Painted) {
        let (h, rx) = Harness::viewing(INPUT_BACKLOG);
        (h, rx, Painted::new(Size::new(80, 24)))
    }

    /// Opens the boxes `a` and `b` on the client, `b` waiting behind `a`.
    fn open_a_then_b(h: &mut Harness) {
        h.state.open_float(ClientId(1), float("a", &[], None));
        h.state.open_float(ClientId(1), float("b", &[], None));
    }

    #[test]
    fn ending_the_shown_box_shows_the_next() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        open_a_then_b(&mut h);
        h.state.end_shown_float(ClientId(1), Ending::Dismissed);
        assert_eq!(shown(&h).float.content.body, "b");
        h.state.end_shown_float(ClientId(9), Ending::Dismissed);
    }

    #[test]
    fn an_asking_box_draws_its_footer_at_once() {
        let (mut h, mut rx, mut screen) = viewing_painted();
        let asking = Float {
            content: Content::new("Confirm", "Kill the pane?", Some("y yes, n no")),
            keys: vec![Y, N],
            lasts: None,
            opener: Opener::Message,
            entry: None,
            tree: None,
        };
        h.state.open_float(ClientId(1), asking);
        screen.take(&mut rx, &mut h);
        assert!(
            h.state.now() < shown(&h).since + ANSWER_GUARD,
            "inside the guard"
        );
        let rect = shown(&h).panel.rect;
        let bottom = screen.row_text(rect.row + rect.rows - 1);
        assert!(bottom.contains(" y yes, n no "), "{bottom:?}");
    }

    #[test]
    fn a_resize_that_moves_a_shown_box_redraws_it() {
        let (mut h, [mut rx, _small]) = Harness::viewed_twice(Size::new(40, 10));
        let mut screen = Painted::new(Size::new(80, 24));
        h.state.open_float(ClientId(1), float("hello", &[], None));
        screen.take(&mut rx, &mut h);
        let old = shown(&h).panel.rect;
        h.resize(1, Size::new(100, 30)).unwrap();
        screen.take(&mut rx, &mut h);
        let new = shown(&h).panel.rect;
        assert_ne!((old.col, old.row), (new.col, new.row));
        assert_eq!(screen.size, Size::new(100, 30));
        let top = screen.row(new.row);
        assert_ne!(
            top[usize::from(new.col)],
            Cell::blank(),
            "border at new top"
        );
        let outside = |row: u16, col: u16| {
            row < new.row || row >= new.row + new.rows || col < new.col || col >= new.col + new.cols
        };
        assert!(outside(old.row, old.col));
        let fill = Cell {
            ch: '·',
            ..Cell::blank()
        };
        assert_eq!(
            screen.row(old.row)[usize::from(old.col)],
            fill,
            "nothing left at the old place, outside the 40x10 window"
        );
    }

    #[test]
    fn laying_a_shown_box_out_again_marks_its_session_for_a_redraw() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        h.state.open_float(ClientId(1), float("hello", &[], None));
        h.state.render_dirty();
        drain(&mut rx);
        let entry = h.state.clients.get_mut(&ClientId(1)).unwrap();
        entry.size = Size::new(100, 30);
        assert!(!entry.needs_full);
        assert!(!h.state.sessions[&SessionId(0)].dirty);
        h.state.resize_floats(ClientId(1));
        assert!(h.state.sessions[&SessionId(0)].dirty);
    }

    #[test]
    fn withdrawing_a_box_ends_it_and_redraws_the_client() {
        let (mut h, mut rx, mut screen) = viewing_painted();
        screen.take(&mut rx, &mut h);
        let plain = screen.clone();
        open_a_then_b(&mut h);
        screen.take(&mut rx, &mut h);
        h.state
            .withdraw_float(ClientId(1), |f| f.content.body == "a");
        assert_eq!(shown(&h).float.content.body, "b");
        h.state
            .withdraw_float(ClientId(1), |f| f.content.body == "b");
        h.state.withdraw_float(ClientId(9), |_| true);
        screen.take(&mut rx, &mut h);
        assert_eq!(screen, plain);
        assert_eq!(floats_of(&h, 1), 0);
    }

    #[test]
    fn the_box_is_drawn_over_output_and_leaves_no_stale_cells() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        h.state.pane_output(P0, b"under");
        let mut screen = Painted::new(Size::new(80, 24));
        screen.take(&mut rx, &mut h);
        let plain = screen.clone();
        h.state.open_float(ClientId(1), float("hello", &[], None));
        screen.take(&mut rx, &mut h);
        let boxed = screen.clone();
        assert_ne!(boxed, plain);
        let rect = shown(&h).panel.rect;
        let row = rect.row + 1;
        let mut output = format!("\x1b[{};1H", row + 1).into_bytes();
        output.extend([b'x'; 80]);
        h.state.pane_output(P0, &output);
        screen.take(&mut rx, &mut h);
        let span = usize::from(rect.col)..usize::from(rect.col + rect.cols);
        assert_eq!(
            screen.row(row)[span.clone()],
            boxed.row(row)[span],
            "output never overwrites the box"
        );
        assert!(
            screen.row_text(row).starts_with('x'),
            "output beside it shows"
        );
        h.state.end_shown_float(ClientId(1), Ending::Dismissed);
        screen.take(&mut rx, &mut h);
        assert_eq!(screen.cells, composed_without_a_box(&h));
    }

    /// Client 1 of `size` on session `a`, under the configuration `toml`,
    /// with the rename prompt open.
    fn renaming_under(toml: &str, size: Size) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_configured(config_from(toml), INPUT_BACKLOG, size);
        h.input(1, b"\x02,");
        assert_eq!(shown(&h).float.content.title, "Rename window");
        (h, rx)
    }

    /// Where the box on client 1's screen is: its column and row.
    fn place(h: &Harness) -> (u16, u16) {
        let rect = shown(h).panel.rect;
        (rect.col, rect.row)
    }

    #[test]
    fn a_rename_prompt_follows_the_prompt_position() {
        let size = Size::new(80, 24);
        let top = "[options]\nstatus-position = \"top\"\nprompt.position = \"top-left\"";
        let (mut h, _rx) = renaming_under(top, size);
        assert_eq!(place(&h), (0, 1));
        h.input(1, b"x");
        assert_eq!(shown(&h).float.content.body, "shx");
        assert_eq!(place(&h), (0, 1), "typing leaves it there");
        h.resize(1, Size::new(60, 20)).unwrap();
        assert_eq!(place(&h), (0, 1), "so does a resize");
        let (h, _rx) = renaming_under("[options.prompt]\nposition = \"bottom-left\"", size);
        assert_eq!(place(&h), (0, 20), "above the bar");
    }

    #[test]
    fn a_prompt_too_tall_for_the_window_area_is_centred_on_the_terminal() {
        let toml = "[options]\nstatus-position = \"top\"\nprompt.position = \"bottom-left\"";
        let (h, _rx) = renaming_under(toml, Size::new(80, 3));
        let rect = shown(&h).panel.rect;
        assert_eq!((rect.col, rect.row), ((80 - rect.cols) / 2, 0));
    }

    #[test]
    fn a_reload_moves_an_open_prompt() {
        let (mut h, mut rx) = renaming_under("", Size::new(80, 24));
        let mut screen = Painted::new(Size::new(80, 24));
        screen.take(&mut rx, &mut h);
        assert_eq!(place(&h).1, 10, "centred");
        let moved = config_from("[options.prompt]\nposition = \"top-left\"");
        h.state.apply_config(moved);
        assert_eq!(place(&h), (0, 0));
        screen.take(&mut rx, &mut h);
        let top = screen.row_text(0);
        assert!(top.contains(" Rename window "), "{top:?}");
    }

    #[test]
    fn a_tree_ignores_the_prompt_position() {
        let toml = "[options.prompt]\nposition = \"bottom-right\"";
        let size = Size::new(80, 24);
        let (mut h, _rx) = Harness::viewing_configured(config_from(toml), INPUT_BACKLOG, size);
        h.input(1, b"\x02w");
        assert!(shown(&h).float.tree.is_some());
        let rect = shown(&h).panel.rect;
        assert_eq!((rect.col, rect.row, rect.cols, rect.rows), (0, 0, 80, 23));
    }

    #[test]
    fn why_a_prompt_closed_is_shown_as_the_configured_type_of_message() {
        const WHY: &str = "too many boxes are waiting for the rename prompt";
        for (kind, boxes, line) in [("box", vec![WHY], None), ("line", vec![], Some(WHY))] {
            let config = config_from(&format!("[options.message]\ntype = \"{kind}\""));
            let size = Size::new(80, 24);
            let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, size);
            h.fill_with_asking_boxes(1);
            h.state
                .open_rename_prompt(ClientId(1), Renaming::Session(SessionId(0)))
                .unwrap();
            assert_eq!(h.state.notices_on(ClientId(1)), boxes, "{kind}");
            assert_eq!(row_message(&h).as_deref(), line, "{kind}");
        }
    }

    #[test]
    fn a_search_prompt_the_screen_cannot_show_says_so() {
        let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, Size::new(80, 2));
        h.input(1, b"\x02[");
        h.input(1, b"\x13");
        assert_eq!(h.state.floats_on(ClientId(1)).len(), 0);
        assert_eq!(
            row_message(&h).as_deref(),
            Some("the screen is too small for the search prompt")
        );
    }
}
