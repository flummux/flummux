//! What a person's keys and pastes do just after a question they had the
//! keys of goes without them ending it.

use std::time::Duration;

use flummux_protocol::Size;

use crate::bindings::Template;
use crate::command::{Command, TreeOptions, tree_options};
use crate::floating::question::tests::{asks, question_box};
use crate::floating::tests::{Y, float};
use crate::floating::{ANSWER_GUARD, Float, Opener};
use crate::model::ClientId;
use crate::outbox::OutboxReceiver;
use crate::screen::MouseReport;
use crate::state::harness::{Harness, INPUT_BACKLOG, human};

/// How long the question of [`asked`] stays.
const LASTS: Duration = Duration::from_secs(10);
/// The longest time after which a key is still swallowed.
const ALMOST: Duration = Duration::from_millis(499);
/// A millisecond.
const MS_1: Duration = Duration::from_millis(1);

/// Client 1 asked a question that takes text and goes after [`LASTS`], its
/// pause over.
fn asked() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
    ask(&mut h);
    (h, rx)
}

/// Asks client 1 the question of [`asked`].
fn ask(h: &mut Harness) {
    let question = Float {
        lasts: Some(LASTS),
        ..question_box(&asks(&[]))
    };
    show(h, question);
}

/// Shows client 1 `float` until its pause is over.
fn show(h: &mut Harness, float: Float) {
    h.state.open_float(ClientId(1), float);
    h.clock.advance(ANSWER_GUARD);
}

/// A way for the question to go.
type End = fn(&mut Harness);

/// Has the question's time run out.
fn times_out(h: &mut Harness) {
    h.clock.advance(LASTS);
    h.state.on_deadline();
}

/// Takes the question back, as a withdrawal, a cancel, a reload and the
/// agent's going do.
fn withdrawn(h: &mut Harness) {
    let is_question = |float: &Float| matches!(float.opener, Opener::Question(_));
    h.state.withdraw_float(ClientId(1), is_question);
}

/// Shrinks the screen until the question does not fit.
fn no_longer_fits(h: &mut Harness) {
    h.resize(1, Size::new(20, 10)).unwrap();
}

/// Everything typed into `%0` since the last look.
fn typed(h: &Harness) -> Vec<u8> {
    h.typed(0).concat()
}

/// Asserts that no box is up and nothing reached `%0`.
fn assert_swallowed(h: &Harness, when: &str) {
    assert!(h.state.floats_on(ClientId(1)).is_empty(), "{when}");
    assert_eq!(typed(h), b"", "{when}");
}

#[test]
fn keys_are_swallowed_until_a_pause_once_a_question_goes_by_itself() {
    let ways: [(&str, End); 3] = [
        ("time out", times_out),
        ("withdrawal", withdrawn),
        ("resize", no_longer_fits),
    ];
    for (way, goes) in ways {
        let (mut h, _rx) = asked();
        h.input(1, b"rm -rf");
        goes(&mut h);
        for keys in [&b" x"[..], b"y", b"\r", b"\x1b[A", b"z\r"] {
            h.input(1, keys);
            h.clock.advance(ALMOST);
            assert_swallowed(&h, way);
        }
        h.clock.advance(MS_1);
        h.input(1, b"ls\r");
        assert_eq!(typed(&h), b"ls\r", "after a pause, {way}");
        h.input(1, b"x");
        assert_eq!(typed(&h), b"x", "at once from then on, {way}");
    }
}

#[test]
fn a_read_that_takes_long_is_swallowed_to_its_end() {
    let reads = [
        &b"rm -rf x\r"[..],
        b"\x1b[A\x1b[A\r",
        b"\x02c\x02c\x02c",
        b"\x1b[200~rm\r\x1b[201~\r",
    ];
    for tree in [false, true] {
        for keys in reads {
            let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
            if tree {
                let template = Template::parse("new-window", None).unwrap();
                open_tree(&mut h, tree_options(Some(template)));
            }
            ask(&mut h);
            withdrawn(&mut h);
            h.clock.step_each_read(Duration::from_millis(200));
            h.input(1, keys);
            assert_eq!(typed(&h), b"", "{keys:?}, tree: {tree}");
            assert_eq!(h.session(0).windows.len(), 1, "{keys:?}, tree: {tree}");
            let boxes = h.state.floats_on(ClientId(1)).len();
            assert_eq!(boxes, usize::from(tree), "{keys:?}, tree: {tree}");
        }
    }
}

#[test]
fn typing_begun_after_the_pause_loses_nothing() {
    let (mut h, _rx) = asked();
    withdrawn(&mut h);
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"ls\r");
    assert_eq!(typed(&h), b"ls\r");
}

#[test]
fn a_chord_is_swallowed_and_a_prefix_forgotten() {
    let (mut h, _rx) = asked();
    withdrawn(&mut h);
    h.input(1, b"\x02c");
    assert_eq!(h.session(0).windows.len(), 1, "no window");
    h.clock.advance(ALMOST);
    h.input(1, b"\x02");
    h.clock.advance(ALMOST);
    h.input(1, b"c");
    assert_swallowed(&h, "the prefix starts the pause again");
    h.input(1, b"\x02");
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"c");
    assert_eq!(h.session(0).windows.len(), 1, "no window");
    assert_eq!(typed(&h), b"c", "the prefix was not typed for the pane");
    h.input(1, b"\x02c");
    assert_eq!(h.session(0).windows.len(), 2, "a chord runs again");
}

#[test]
fn a_paste_is_swallowed_to_its_end() {
    let (mut h, _rx) = asked();
    withdrawn(&mut h);
    h.clock.advance(ALMOST);
    h.input(1, b"\x1b[200~rm\r");
    h.clock.advance(ALMOST);
    h.input(1, b"x\r");
    assert_swallowed(&h, "a paste starts the pause again");
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"y\r\x1b[201~");
    assert_swallowed(&h, "it goes on past the pause");
    h.input(1, b"\x1b[200~ls\x1b[201~");
    let whole = b"\x1b[200~ls\x1b[201~";
    assert_eq!(typed(&h), whole, "a new one is the pane's");
}

#[test]
fn a_key_held_in_two_reads_is_swallowed_whole() {
    let (mut h, _rx) = asked();
    withdrawn(&mut h);
    h.clock.advance(ALMOST);
    h.input(1, b"\x1b[");
    h.clock.advance(MS_1);
    h.input(1, b"A");
    assert_swallowed(&h, "its start came in the pause");
}

/// Opens a tree on client 1.
fn open_tree(h: &mut Harness, options: TreeOptions) {
    let client = ClientId(1);
    h.run(human(1), Command::ChooseTree { client, options })
        .unwrap();
}

#[test]
fn a_tree_beneath_gets_no_key_until_the_pause() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    let template = Template::parse("new-window", None).unwrap();
    open_tree(&mut h, tree_options(Some(template)));
    ask(&mut h);
    times_out(&mut h);
    let mut type_then_wait = |keys: &[u8]| {
        h.input(1, keys);
        h.clock.advance(ALMOST);
        assert_eq!(h.session(0).windows.len(), 1, "{keys:?}");
        assert_eq!(h.state.floats_on(ClientId(1)).len(), 1, "{keys:?}");
    };
    for keys in [&b"\r"[..], b"\x02c", b"\x1b[200~\r\x1b[201~", b"\r", b"q"] {
        type_then_wait(keys);
    }
    h.clock.advance(MS_1);
    h.input(1, b"\r");
    assert_eq!(h.session(0).windows.len(), 2, "Enter chooses");
}

/// Puts the pane numbers up on client 1.
fn show_pane_numbers(h: &mut Harness) {
    let show = Command::DisplayPanes {
        client: ClientId(1),
    };
    h.run(human(1), show).unwrap();
}

#[test]
fn pane_numbers_beneath_get_no_key_until_the_pause() {
    let (mut h, _rx) = Harness::viewing_pair();
    ask(&mut h);
    show_pane_numbers(&mut h);
    withdrawn(&mut h);
    h.input(1, b"1");
    assert_eq!(h.focus_of(0).0, crate::model::PaneId(0), "none picked");
    assert!(h.state.clients[&ClientId(1)].picker.is_some(), "still up");
}

#[test]
fn nothing_is_swallowed_once_the_person_ends_it() {
    for end in [&b"\r"[..], b"\x07"] {
        let (mut h, _rx) = asked();
        h.input(1, b"yes");
        h.state.render_dirty();
        h.input(1, end);
        assert_swallowed(&h, "the question is over");
        h.input(1, b"x");
        assert_eq!(typed(&h), b"x", "{end:?}");
    }
}

#[test]
fn nothing_is_swallowed_after_a_covered_question_goes() {
    let (mut h, _rx) = asked();
    show(&mut h, float("ok?", &[Y], None));
    withdrawn(&mut h);
    h.input(1, b"y");
    assert_swallowed(&h, "the prompt is answered");
    h.input(1, b"x");
    assert_eq!(typed(&h), b"x");
}

#[test]
fn a_question_that_shows_at_once_has_its_own_rules_alone() {
    let (mut h, _rx) = asked();
    h.state.open_float(ClientId(1), question_box(&asks(&[])));
    withdrawn(&mut h);
    h.input(1, b"a");
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"\x07");
    assert_swallowed(&h, "the next question is dismissed");
    h.input(1, b"x");
    assert_eq!(typed(&h), b"x");
}

#[test]
fn a_warning_in_the_pause_takes_its_key_and_the_pause_goes_on() {
    let (mut h, _rx) = asked();
    withdrawn(&mut h);
    let warned = h.state.display_lasting(ClientId(1), "careful".into());
    warned.unwrap();
    h.clock.advance(ALMOST);
    h.input(1, b"x");
    assert_eq!(h.shown(1), None, "the warning closed");
    h.clock.advance(ALMOST);
    h.input(1, b"\r");
    assert_swallowed(&h, "the warning's key starts the pause again");
}

#[test]
fn the_mouse_is_the_panes_at_once() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.state
        .pane_output(crate::state::harness::P0, b"\x1b[?1002h\x1b[?1006h");
    ask(&mut h);
    assert_eq!(h.state.host_mouse(ClientId(1)), MouseReport::Off);
    withdrawn(&mut h);
    assert_eq!(h.state.host_mouse(ClientId(1)), MouseReport::Drag);
    h.state.render_dirty();
    h.input(1, b"\x1b[<0;3;3M");
    assert_eq!(typed(&h), b"\x1b[<0;3;3M");
}

/// Asserts that with the `mouse` option off client 1's host is asked for no
/// mouse report by `%0`'s program, while a question is over what `cover` puts
/// up and in the pause once that question went by itself.
fn assert_covered_from_the_mouse(cover: impl FnOnce(&mut Harness)) {
    let (mut h, _rx) = Harness::viewing_pair();
    h.state
        .pane_output(crate::state::harness::P0, b"\x1b[?1002h\x1b[?1006h");
    let host_mouse = |h: &Harness| h.state.host_mouse(ClientId(1));
    assert_eq!(host_mouse(&h), MouseReport::Drag);
    cover(&mut h);
    assert_eq!(host_mouse(&h), MouseReport::Off, "covered");
    ask(&mut h);
    assert_eq!(host_mouse(&h), MouseReport::Off, "under the question");
    withdrawn(&mut h);
    assert_eq!(host_mouse(&h), MouseReport::Off, "in the pause");
    h.clock.advance(ANSWER_GUARD);
    assert_eq!(host_mouse(&h), MouseReport::Off, "after the pause");
}

#[test]
fn the_mouse_stays_from_the_pane_in_the_pause_over_a_tree() {
    assert_covered_from_the_mouse(|h| open_tree(h, tree_options(None)));
}

#[test]
fn the_mouse_stays_from_the_pane_in_the_pause_over_pane_numbers() {
    assert_covered_from_the_mouse(show_pane_numbers);
}
