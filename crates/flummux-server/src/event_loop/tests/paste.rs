//! Pastes while a floating box is up, through the wire: pasted bytes never
//! answer or close a box, and a paste is judged by where it began.

use super::wire::Wire;
use super::*;
use crate::floating::tests::{N, Y, float};
use crate::floating::{ANSWER_GUARD, Ending};
use crate::keys::PASTE_IDLE;

/// Client 1 attached to session `w`, whose pane `%0` is [`PANE`].
struct Desk {
    wire: Wire,
    /// The writer end of `%0`.
    pane: FakePane,
}

impl Desk {
    fn new() -> Desk {
        Desk::configured(test_config())
    }

    /// Like [`Desk::new`], with F6 bound in the root table to switch to a
    /// table `t`.
    fn switching() -> Desk {
        let keys = key_table(
            "C-b",
            "none",
            10,
            &[
                (Table::Root, "F6", "switch-client -T t", false),
                (Table::Named("t".into()), "h", "split-window -h", false),
            ],
        );
        Desk::configured(ServerConfig {
            keys,
            ..test_config()
        })
    }

    fn configured(config: ServerConfig) -> Desk {
        let mut wire = Wire::connect(config, INPUT_BACKLOG, 1);
        wire.request(1, new_session(true));
        wire.state.start_queued_panes();
        let pane = wire
            .receivers
            .lock()
            .unwrap()
            .remove(&PANE)
            .expect("the pane started");
        Desk { wire, pane }
    }

    /// Opens a box on client 1 answered by `y` and `n`, and lets
    /// [`ANSWER_GUARD`] pass so that a key could answer it.
    fn ask(&mut self) {
        let asking = float("q", &[Y, N], None);
        self.wire.state.open_float(ClientId(1), asking);
        self.wire.clock.advance(ANSWER_GUARD);
    }

    /// Ends the box on client 1's screen as if its time had run out.
    fn end_box(&mut self) {
        self.wire
            .state
            .end_shown_float(ClientId(1), Ending::TimedOut);
    }

    /// Sends `bytes` as one read of client 1's input.
    fn read(&mut self, bytes: &[u8]) {
        self.wire.request(1, ClientMessage::Input(bytes.to_vec()));
    }

    /// Every byte typed into `%0` since the last look.
    fn typed(&mut self) -> Vec<u8> {
        self.pane.take_written()
    }

    /// Asserts that a box still asks on client 1's screen: `n` answers it
    /// without reaching `%0`, and `z` after it does reach `%0`.
    fn assert_still_asked(&mut self) {
        self.read(b"n");
        assert_eq!(self.typed(), b"", "the box took n");
        self.read(b"z");
        assert_eq!(self.typed(), b"z", "the box was gone after n");
    }
}

#[test]
fn a_paste_split_across_reads_never_answers_or_closes_a_box() {
    let mut d = Desk::new();
    d.ask();
    for read in [&b"\x1b[200~"[..], b"y", b"\x1b[201~"] {
        d.read(read);
    }
    assert_eq!(d.typed(), b"");
    d.assert_still_asked();
}

#[test]
fn a_key_after_a_switching_key_in_a_read_whose_paste_began_in_the_last_read_never_answers_a_box() {
    let mut d = Desk::switching();
    d.ask();
    d.read(b"\x1b[20");
    d.read(b"0~x\x1b[201~\x1b[17~y");
    assert_eq!(d.typed(), b"");
    d.assert_still_asked();
}

#[test]
fn a_paste_begun_under_a_box_is_swallowed_after_the_box_closes() {
    let mut d = Desk::new();
    d.ask();
    d.read(b"\x1b[200~ab");
    d.end_box();
    d.read(b"cd\x1b[201~");
    d.read(b"z");
    assert_eq!(d.typed(), b"z");
}

#[test]
fn a_swallowed_paste_without_an_end_stops_after_paste_idle() {
    let mut d = Desk::new();
    d.ask();
    d.read(b"\x1b[200~a");
    d.end_box();
    d.wire.clock.advance(PASTE_IDLE);
    d.wire.state.handle(StateMsg::Deadline);
    d.read(b"z");
    assert_eq!(d.typed(), b"z");
}

#[test]
fn a_paste_begun_before_a_box_reaches_the_pane_whole() {
    let mut d = Desk::new();
    d.read(b"\x1b[200~ab");
    d.ask();
    d.read(b"cd\x1b[201~");
    assert_eq!(d.typed(), b"\x1b[200~abcd\x1b[201~");
    d.assert_still_asked();
}

#[test]
fn a_typed_y_then_a_prefix_chord_still_answers_then_runs() {
    let mut d = Desk::new();
    d.ask();
    d.read(b"y\x02c");
    d.wire.state.start_queued_panes();
    assert_eq!(d.typed(), b"", "y answered the box");
    assert_eq!(d.wire.started(), 2, "the chord after the answer ran");
}

#[test]
fn a_key_typed_in_the_same_read_as_a_paste_never_answers_a_box() {
    let mut d = Desk::new();
    d.ask();
    d.read(b"\x1b[200~a\x1b[201~y\x1b[200~b\x1b[201~");
    assert_eq!(d.typed(), b"");
    d.assert_still_asked();
}
