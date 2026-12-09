//! A client's floating boxes: opening them, ending them, and telling each
//! box's opener how it ended.

use flummux_protocol::Size;

use crate::floating::{Ended, Ending, Float, Floats, Opener};
use crate::model::ClientId;
use crate::state::State;

impl State {
    /// Queues `float` on `client`, showing it at once if no box is up. A
    /// client that is unknown or attached to no session cannot see it, so
    /// the box ends [`Ending::Gone`].
    pub(crate) fn open_float(&mut self, client: ClientId, float: Float) {
        let now = self.clock.now();
        let Some(entry) = self
            .clients
            .get_mut(&client)
            .filter(|entry| entry.attached.is_some())
        else {
            self.float_ended(client, vec![(float, Ending::Gone)]);
            return;
        };
        let was_showing = entry.floats.shown().is_some();
        let ended = entry.floats.open(float, entry.size, now);
        let shows = entry.floats.shown().is_some();
        self.floats_changed(client, ended, shows && !was_showing);
    }

    /// Ends the box on `client`'s screen as `ending`, and shows the next.
    pub(crate) fn end_shown_float(&mut self, client: ClientId, ending: Ending) {
        let now = self.clock.now();
        self.with_floats(client, |floats, size| floats.end_shown(ending, size, now));
    }

    /// Ends every box on screen whose time is up, client by client in id
    /// order, and shows the box behind each.
    pub(crate) fn expire_floats(&mut self) {
        let now = self.clock.now();
        for client in self.clients_due(now, |entry| entry.floats.due()) {
            self.with_floats(client, |floats, size| floats.expire(size, now));
        }
    }

    /// Ends every box `client` has, as [`Ending::Gone`]: it is detaching,
    /// leaving, or has lost its session.
    pub(in crate::state) fn close_floats(&mut self, client: ClientId) {
        self.with_floats(client, |floats, _| floats.close_all());
    }

    /// Lays `client`'s box out again for its new size, ending it when it no
    /// longer fits.
    pub(in crate::state) fn resize_floats(&mut self, client: ClientId) {
        let now = self.clock.now();
        let Some(entry) = self.clients.get_mut(&client) else {
            return;
        };
        let ended = entry.floats.resize(entry.size, now);
        let shows = entry.floats.shown().is_some();
        self.floats_changed(client, ended, shows);
    }

    /// Takes back the first of `client`'s boxes `wanted` picks, shown or
    /// waiting, telling its opener it ended [`Ending::Withdrawn`]. Nothing
    /// for an unknown client.
    pub(crate) fn withdraw_float(&mut self, client: ClientId, wanted: impl Fn(&Float) -> bool) {
        let now = self.clock.now();
        self.with_floats(client, |floats, size| floats.withdraw(wanted, size, now));
    }

    /// Runs `change` on `client`'s boxes and its size, then hands back what
    /// ended. Nothing for an unknown client.
    fn with_floats(&mut self, client: ClientId, change: impl FnOnce(&mut Floats, Size) -> Ended) {
        let Some(entry) = self.clients.get_mut(&client) else {
            return;
        };
        let ended = change(&mut entry.floats, entry.size);
        self.floats_changed(client, ended, false);
    }

    /// Hands `ended` back and has `client`'s session redrawn when a box
    /// ended or `shown` says one was drawn or moved.
    fn floats_changed(&mut self, client: ClientId, ended: Ended, shown: bool) {
        let redraw = shown || !ended.is_empty();
        self.float_ended(client, ended);
        if redraw {
            self.redraw_client(client);
        }
    }

    /// Tells each box's opener how it ended: the one place every ending of
    /// every box goes. A box that only shows and cannot be drawn puts its
    /// body on the message row instead, so its text is not lost.
    fn float_ended(&mut self, client: ClientId, ended: Ended) {
        for (float, ending) in ended {
            if ending == Ending::CannotShow
                && !float.asks()
                && let Err(err) = self.show_on_row(client, float.content.body.clone())
            {
                tracing::debug!(%client, %err, "no row for a box that cannot show");
            }
            match float.opener {
                Opener::Message => tracing::debug!(%client, %ending, "message box closed"),
                Opener::Confirm(prompt) => self.prompt_ended(prompt, client, ending),
                Opener::Rename(renaming) => {
                    if let (Ending::Entered, Some(entry)) = (ending, &float.entry) {
                        self.rename_entered(client, renaming, entry.text());
                    }
                }
                Opener::Tree => self.tree_ended(client, ending),
            }
        }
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_protocol::{Cell, ServerMessage, Size};

    use crate::floating::tests::{N, Y, float};
    use crate::floating::{ANSWER_GUARD, Content, Ending, Float, Opener, Shown};
    use crate::model::{ClientId, SessionId};
    use crate::outbox::OutboxReceiver;
    use crate::render::compose;
    use crate::state::harness::{Command, Harness, INPUT_BACKLOG, P0, drain, human, row_message};

    const ONE_SECOND: Duration = Duration::from_secs(1);

    /// What a client's terminal shows, built only from the frames it was sent.
    #[derive(Debug, Clone, PartialEq)]
    struct Painted {
        size: Size,
        cells: Vec<Cell>,
    }

    impl Painted {
        fn new(size: Size) -> Painted {
            let count = usize::from(size.cols) * usize::from(size.rows);
            Painted {
                size,
                cells: vec![Cell::blank(); count],
            }
        }

        /// Renders what is dirty and paints every frame `rx` was sent.
        fn take(&mut self, rx: &mut OutboxReceiver, h: &mut Harness) {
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

        fn row(&self, row: u16) -> &[Cell] {
            let cols = usize::from(self.size.cols);
            let start = usize::from(row) * cols;
            &self.cells[start..start + cols]
        }

        fn row_text(&self, row: u16) -> String {
            self.row(row).iter().map(|cell| cell.ch).collect()
        }
    }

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
}
