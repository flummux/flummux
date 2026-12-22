//! A second button pressed or released while a gesture lasts: a grab
//! belongs to the buttons whose presses made it, and only their releases
//! end it.

use super::{
    DRAG, PRESS, RELEASE, act, back_to_last_window, buffers, copying, enter, mouse, nothing,
    release_at_column_5_copies_hello, side_by_side, wants_mouse, with_history,
};
use crate::keys::{Button, MouseKind};
use crate::outbox::OutboxReceiver;
use crate::state::harness::{Harness, INPUT_BACKLOG, P0, P1, human};
use crate::testing::config_from;
use flummux_protocol::Size;

const RIGHT_PRESS: MouseKind = MouseKind::Press(Button::Right);
const RIGHT_RELEASE: MouseKind = MouseKind::Release(Button::Right);
const RIGHT_DRAG: MouseKind = MouseKind::Drag(Button::Right);
const BACK_PRESS: MouseKind = MouseKind::Press(Button::Back);
const BACK_RELEASE: MouseKind = MouseKind::Release(Button::Back);

/// Client 1's mouse events of each kind at each column and row, in turn.
fn steps(h: &mut Harness, events: &[(MouseKind, u16, u16)]) {
    for &(kind, col, row) in events {
        mouse(h, kind, col, row);
    }
}

/// `side_by_side` with `%0` showing `hello world` and `%1`'s program
/// asking for the mouse.
fn hello_beside_a_program() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = side_by_side();
    h.state.pane_output(P0, b"hello world");
    wants_mouse(&mut h, P1);
    (h, rx)
}

#[test]
fn releasing_a_button_held_before_a_selecting_drag_does_not_copy_it() {
    let (mut h, _rx) = hello_beside_a_program();
    steps(
        &mut h,
        &[
            (RIGHT_PRESS, 0, 0),
            (PRESS, 0, 0),
            (DRAG, 2, 0),
            (RIGHT_RELEASE, 2, 0),
        ],
    );
    assert_eq!(buffers(&h), 0, "the left button is still down");
    assert!(copying(&h, 0));
    release_at_column_5_copies_hello(&mut h);
}

#[test]
fn a_button_pressed_and_released_during_a_selecting_drag_changes_nothing() {
    for button in [Button::Right, Button::Back] {
        let (mut h, _rx) = hello_beside_a_program();
        steps(
            &mut h,
            &[
                (PRESS, 0, 0),
                (DRAG, 2, 0),
                (MouseKind::Press(button), 50, 5),
                (MouseKind::Drag(button), 8, 0),
                (MouseKind::Release(button), 50, 5),
            ],
        );
        assert_eq!(buffers(&h), 0);
        let cursor = h.pane(0).copy.as_ref().unwrap().cursor();
        assert_eq!(cursor.col, 2, "the other drag moved nothing");
        assert_eq!(h.typed(1), nothing(), "the press was part of the drag");
        assert_eq!(h.focus_of(0).0, P0);
        release_at_column_5_copies_hello(&mut h);
    }
}

/// How many columns `%0` has.
fn width_of_first(h: &Harness) -> u16 {
    h.window_of(0).layout.rect_of(P0).unwrap().cols
}

#[test]
fn another_button_does_not_end_a_border_drag() {
    let (mut h, _rx) = hello_beside_a_program();
    let border_drag = [
        (RIGHT_PRESS, 50, 5),
        (RIGHT_RELEASE, 50, 5),
        (PRESS, 40, 5),
        (RIGHT_PRESS, 50, 5),
        (DRAG, 45, 5),
        (RIGHT_DRAG, 30, 5),
    ];
    steps(&mut h, &border_drag);
    assert_eq!(width_of_first(&h), 45, "the right drag moved nothing");
    steps(&mut h, &[(RIGHT_RELEASE, 45, 5), (DRAG, 50, 5)]);
    assert_eq!(width_of_first(&h), 50, "the left button still drags");
    let before: [&[u8]; 2] = [b"\x1b[<2;10;6M", b"\x1b[<2;10;6m"];
    let heard = h.typed(1);
    assert_eq!(heard, before.map(<[u8]>::to_vec), "only the click before");
    mouse(&mut h, RELEASE, 50, 5);
    mouse(&mut h, DRAG, 60, 5);
    assert_eq!(width_of_first(&h), 50, "the left release ended it");
}

/// What `%1`'s program, once it has written `asks`, hears of client 1's
/// mouse `events`, each on row 5; and the harness after them.
fn heard_by_a_program(
    asks: &[u8],
    events: &[(MouseKind, u16)],
) -> (Harness, OutboxReceiver, Vec<Vec<u8>>) {
    let (mut h, rx) = side_by_side();
    h.state.pane_output(P1, asks);
    for &(kind, col) in events {
        mouse(&mut h, kind, col, 5);
    }
    let heard = h.typed(1);
    (h, rx, heard)
}

/// What a program says to ask for button-event tracking in SGR form.
const SGR: &[u8] = b"\x1b[?1002h\x1b[?1006h";

#[test]
fn a_program_hears_every_button_pressed_on_it_and_each_release() {
    let events = [
        (PRESS, 50),
        (RIGHT_PRESS, 51),
        (RELEASE, 51),
        (RIGHT_DRAG, 52),
        (RIGHT_RELEASE, 52),
        (RIGHT_DRAG, 53),
    ];
    let (_h, _rx, heard) = heard_by_a_program(SGR, &events);
    let expected: [&[u8]; 5] = [
        b"\x1b[<0;10;6M",
        b"\x1b[<2;11;6M",
        b"\x1b[<0;11;6m",
        b"\x1b[<34;12;6M",
        b"\x1b[<2;12;6m",
    ];
    assert_eq!(heard, expected.map(<[u8]>::to_vec));
}

#[test]
fn a_sideways_turn_during_a_programs_drag_does_not_end_it() {
    let events = [
        (PRESS, 50),
        (MouseKind::WheelLeft, 50),
        (DRAG, 52),
        (RELEASE, 52),
    ];
    let (_h, _rx, heard) = heard_by_a_program(SGR, &events);
    let expected: [&[u8]; 4] = [
        b"\x1b[<0;10;6M",
        b"\x1b[<66;10;6M",
        b"\x1b[<32;12;6M",
        b"\x1b[<0;12;6m",
    ];
    assert_eq!(heard, expected.map(<[u8]>::to_vec));
}

#[test]
fn a_press_off_a_programs_pane_ends_its_gesture() {
    let events = [
        (RIGHT_PRESS, 50),
        (PRESS, 10),
        (RIGHT_DRAG, 11),
        (RIGHT_RELEASE, 11),
        (RELEASE, 11),
    ];
    let (h, _rx, heard) = heard_by_a_program(SGR, &events);
    assert_eq!(heard, [b"\x1b[<2;10;6M".to_vec()]);
    assert_eq!(h.focus_of(0).0, P0);
}

#[test]
fn a_program_hears_drags_only_of_buttons_whose_press_it_heard() {
    let events = [(PRESS, 50), (RIGHT_DRAG, 51), (DRAG, 52), (RELEASE, 52)];
    let (_h, _rx, heard) = heard_by_a_program(SGR, &events);
    let expected: [&[u8]; 3] = [b"\x1b[<0;10;6M", b"\x1b[<32;12;6M", b"\x1b[<0;12;6m"];
    assert_eq!(heard, expected.map(<[u8]>::to_vec));
}

#[test]
fn a_press_copy_mode_takes_does_not_join_a_programs_gesture() {
    for col in [50, 10] {
        let (mut h, _rx, _) = heard_by_a_program(SGR, &[(PRESS, 50)]);
        h.run(human(1), enter(P1)).unwrap();
        mouse(&mut h, RIGHT_PRESS, col, 5);
        h.run(human(1), act(P1, "cancel")).unwrap();
        steps(&mut h, &[(RIGHT_DRAG, 52, 5), (RIGHT_RELEASE, 52, 5)]);
        assert_eq!(h.typed(1), nothing(), "the right press at column {col}");
    }
}

#[test]
fn a_press_after_the_grabbed_pane_left_the_screen_reaches_the_pane_under_it() {
    let (mut h, _rx, _) = heard_by_a_program(SGR, &[(PRESS, 50)]);
    let (_, shown) = h.new_window(0, true);
    wants_mouse(&mut h, shown);
    steps(&mut h, &[(RIGHT_PRESS, 10, 5), (RIGHT_RELEASE, 10, 5)]);
    let expected: [&[u8]; 2] = [b"\x1b[<2;11;6M", b"\x1b[<2;11;6m"];
    assert_eq!(h.typed(shown.0), expected.map(<[u8]>::to_vec));
    assert_eq!(h.typed(1), nothing());
}

#[test]
fn a_program_does_not_hear_the_release_of_a_press_it_did_not_hear() {
    for button in [Button::Right, Button::Back] {
        let events = [
            (MouseKind::Press(button), 10),
            (PRESS, 50),
            (MouseKind::Release(button), 50),
            (RELEASE, 50),
        ];
        let (_h, _rx, heard) = heard_by_a_program(b"\x1b[?1000h", &events);
        assert_eq!(
            heard,
            [b"\x1b[M *&".to_vec(), b"\x1b[M#*&".to_vec()],
            "in its encoding the other release would read as the left one's"
        );
    }
}

#[test]
fn a_drag_of_another_button_after_a_left_press_does_not_select() {
    let mut h = with_history();
    let events = [(PRESS, 0, 10), (RIGHT_PRESS, 0, 10), (RIGHT_DRAG, 0, 0)];
    steps(&mut h, &events);
    assert!(!copying(&h, 0), "no selection began");
    assert_eq!(h.state.next_deadline(), None, "no edge scroll");
    steps(&mut h, &[(RIGHT_RELEASE, 0, 0), (RELEASE, 0, 0)]);
    assert_eq!(buffers(&h), 0);
}

/// What the program of a 300-column pane, asking for X10 reports, hears of
/// client 1's mouse `events`, each on row 5.
fn heard_in_x10_past_column_222(events: &[(MouseKind, u16)]) -> Vec<Vec<u8>> {
    let config = config_from("[options]\nmouse = true\n");
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(300, 24));
    h.state.pane_output(P0, b"\x1b[?1000h");
    for &(kind, col) in events {
        mouse(&mut h, kind, col, 5);
    }
    h.typed(0)
}

#[test]
fn a_press_the_program_cannot_be_told_of_makes_no_grab_and_ends_its_grab() {
    let held = [
        (PRESS, 10),
        (RIGHT_PRESS, 250),
        (RIGHT_RELEASE, 10),
        (RELEASE, 10),
    ];
    assert_eq!(
        heard_in_x10_past_column_222(&held),
        [b"\x1b[M +&".to_vec()],
        "only the left press: the right one never reached it"
    );
    let alone = [(RIGHT_PRESS, 250), (RIGHT_RELEASE, 10)];
    assert_eq!(heard_in_x10_past_column_222(&alone), Vec::<Vec<u8>>::new());
}

#[test]
fn a_program_whose_pane_was_hidden_and_shown_again_hears_no_release() {
    let (mut h, _rx, _) = heard_by_a_program(SGR, &[(PRESS, 50)]);
    h.new_window(0, true);
    back_to_last_window(&mut h);
    mouse(&mut h, RELEASE, 50, 5);
    assert_eq!(h.typed(1), nothing());
}

#[test]
fn a_program_hears_a_thumb_button_beside_the_left_one_until_each_comes_up() {
    let events = [
        (PRESS, 50),
        (BACK_PRESS, 50),
        (RELEASE, 50),
        (MouseKind::Drag(Button::Back), 52),
        (BACK_RELEASE, 10),
        (BACK_RELEASE, 50),
    ];
    let (_h, _rx, heard) = heard_by_a_program(SGR, &events);
    let expected: [&[u8]; 5] = [
        b"\x1b[<0;10;6M",
        b"\x1b[<128;10;6M",
        b"\x1b[<0;10;6m",
        b"\x1b[<160;12;6M",
        b"\x1b[<128;1;6m",
    ];
    assert_eq!(heard, expected.map(<[u8]>::to_vec));
}

#[test]
fn a_program_that_asked_for_clicks_hears_no_thumb_button_drag() {
    let events = [
        (BACK_PRESS, 50),
        (MouseKind::Drag(Button::Back), 52),
        (BACK_RELEASE, 52),
    ];
    let (_h, _rx, heard) = heard_by_a_program(b"\x1b[?1000h\x1b[?1006h", &events);
    let expected: [&[u8]; 2] = [b"\x1b[<128;10;6M", b"\x1b[<128;12;6m"];
    assert_eq!(heard, expected.map(<[u8]>::to_vec));
}

#[test]
fn a_thumb_button_neither_focuses_a_pane_nor_selects_in_it() {
    let (mut h, _rx) = hello_beside_a_program();
    steps(&mut h, &[(BACK_PRESS, 50, 5), (BACK_RELEASE, 50, 5)]);
    assert_eq!(h.typed(1).len(), 2);
    assert_eq!(h.focus_of(0).0, P0);
    let drag = MouseKind::Drag(Button::Back);
    steps(
        &mut h,
        &[(BACK_PRESS, 0, 0), (drag, 5, 0), (BACK_RELEASE, 5, 0)],
    );
    assert!(!copying(&h, 0));
    assert_eq!(h.typed(0), nothing());
}

#[test]
fn no_thumb_button_reaches_a_pane_in_copy_mode() {
    let (mut h, _rx, _) = heard_by_a_program(SGR, &[]);
    h.run(human(1), enter(P1)).unwrap();
    steps(&mut h, &[(BACK_PRESS, 50, 5), (BACK_RELEASE, 50, 5)]);
    assert_eq!(h.typed(1), nothing());
    assert!(copying(&h, 1));
}

#[test]
fn every_button_held_together_is_released_on_its_own() {
    let buttons = [
        Button::Left,
        Button::Middle,
        Button::Right,
        Button::Back,
        Button::Forward,
        Button::Tenth,
        Button::Eleventh,
    ];
    let presses = buttons.map(|button| (MouseKind::Press(button), 50));
    let releases = buttons.map(|button| (MouseKind::Release(button), 50));
    let (_h, _rx, heard) = heard_by_a_program(SGR, &[presses, releases].concat());
    let codes = [0, 1, 2, 128, 129, 130, 131];
    let expected = ['M', 'm'].map(|last| codes.map(|code| format!("\x1b[<{code};10;6{last}")));
    let expected = expected.concat().into_iter().map(String::into_bytes);
    assert_eq!(heard, expected.collect::<Vec<_>>());
}
