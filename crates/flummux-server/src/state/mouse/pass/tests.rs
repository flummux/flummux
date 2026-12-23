use flummux_config::{StatusPosition, WindowSize};
use flummux_protocol::Size;

use crate::model::{ClientId, WindowId};
use crate::outbox::OutboxReceiver;
use crate::state::harness::{Harness, P0, P1, split_and_shown};
use crate::testing::config_from;

/// What a program says to ask for clicks in SGR form.
const CLICKS: &[u8] = b"\x1b[?1000h\x1b[?1006h";
/// What a program says to ask for clicks and drags in SGR form.
const DRAGS: &[u8] = b"\x1b[?1002h\x1b[?1006h";
/// What a program says to ask for all motion in SGR form.
const MOTION: &[u8] = b"\x1b[?1003h\x1b[?1006h";

/// Has the decoder of client `n` expect mouse reports, as it does once its
/// host terminal was asked for them.
fn expect_mouse(h: &mut Harness, n: u64) {
    let client = h.state.clients.get_mut(&ClientId(n)).unwrap();
    client.keys.expect_mouse();
}

/// `%0 | %1` with the option off, `%0` active, each program having written
/// what `asks` holds for it, and client 1's decoder expecting the mouse.
fn pair(asks: [&[u8]; 2]) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = Harness::viewing_pair();
    for (pane, ask) in [P0, P1].into_iter().zip(asks) {
        h.state.pane_output(pane, ask);
    }
    expect_mouse(&mut h, 1);
    (h, rx)
}

/// Asserts that `%n` was told `reports`, in order and nothing else, since
/// the last look.
fn assert_told(h: &Harness, n: u32, reports: &[&[u8]]) {
    assert_eq!(h.typed(n), reports, "%{n}");
}

#[test]
fn a_report_reaches_the_program_under_the_pointer_and_selects_no_pane() {
    let (mut h, _rx) = pair([CLICKS, CLICKS]);
    h.input(1, b"\x1b[<0;51;6M\x1b[<0;51;6m");
    assert_told(&h, 1, &[b"\x1b[<0;10;6M", b"\x1b[<0;10;6m"]);
    assert_eq!(h.focus_of(0), (P0, None));
    let others: [&[u8]; 3] = [b"\x1b[<65;10;6M", b"\x1b[<66;10;6M", b"\x1b[<128;10;6M"];
    h.input(1, &others.concat());
    assert_told(&h, 0, &others);
    assert_told(&h, 1, &[]);
}

#[test]
fn a_drag_stays_with_the_program_that_heard_the_press() {
    let (mut h, _rx) = pair([DRAGS, DRAGS]);
    h.input(1, b"\x1b[<0;10;5M\x1b[<32;60;5M\x1b[<0;60;5m");
    let heard: [&[u8]; 3] = [b"\x1b[<0;10;5M", b"\x1b[<32;40;5M", b"\x1b[<0;40;5m"];
    assert_told(&h, 0, &heard);
    assert_told(&h, 1, &[]);
}

#[test]
fn a_program_that_asked_for_clicks_hears_no_drag() {
    let (mut h, _rx) = pair([CLICKS, b""]);
    h.input(1, b"\x1b[<0;10;5M\x1b[<32;12;5M\x1b[<0;12;5m");
    assert_told(&h, 0, &[b"\x1b[<0;10;5M", b"\x1b[<0;12;5m"]);
}

#[test]
fn the_mouse_does_nothing_of_flummuxs_own() {
    let (mut h, _rx) = pair([b"", b""]);
    h.print_lines(0, 60);
    h.print_lines(1, 60);
    let click_in_1 = b"\x1b[<0;60;5M\x1b[<0;60;5m";
    let drag_in_0 = b"\x1b[<0;1;5M\x1b[<32;4;5M\x1b[<0;4;5m";
    let double_click = b"\x1b[<0;2;6M\x1b[<0;2;6m".repeat(2);
    let border_drag = b"\x1b[<0;41;5M\x1b[<32;51;5M\x1b[<0;51;5m";
    let wheel_in_0 = b"\x1b[<64;10;5M\x1b[<64;10;5M\x1b[<65;10;5M";
    let wheel_in_1 = b"\x1b[<64;60;5M\x1b[<64;60;5M\x1b[<65;60;5M";
    h.input(1, click_in_1);
    h.input(1, drag_in_0);
    h.input(1, &double_click);
    h.input(1, border_drag);
    h.input(1, wheel_in_0);
    h.input(1, wheel_in_1);
    assert_eq!(h.focus_of(0), (P0, None));
    assert_eq!(h.window_of(0).layout.rect_of(P0).unwrap().cols, 40);
    for n in [0, 1] {
        assert_eq!(h.pane(n).screen.scroll_position().0, 0, "%{n}");
        assert!(h.pane(n).copy.is_none(), "%{n}");
        assert_told(&h, n, &[]);
    }
    assert_eq!(h.state.buffers.iter().count(), 0);

    h.state.pane_output(P0, b"\x1b[?1049h");
    h.input(1, b"\x1b[<64;10;5M");
    assert_told(&h, 0, &[]);
}

#[test]
fn a_press_the_program_does_not_hear_ends_its_grab() {
    let (mut h, _rx) = pair([DRAGS, b""]);
    h.input(1, b"\x1b[<0;10;5M\x1b[<0;60;5M\x1b[<0;60;5m");
    assert_told(&h, 0, &[b"\x1b[<0;10;5M"]);
}

#[test]
fn a_reload_that_leaves_the_mouse_off_keeps_the_programs_gesture() {
    let (mut h, _rx) = pair([CLICKS, b""]);
    h.input(1, b"\x1b[<0;10;5M");
    let still_off = config_from("[options]\nmouse = false\nstatus = \"off\"\n");
    h.state.apply_config(still_off);
    h.input(1, b"\x1b[<0;10;5m");
    assert_told(&h, 0, &[b"\x1b[<0;10;5M", b"\x1b[<0;10;5m"]);
}

#[test]
fn a_reload_between_the_halves_of_a_report_types_neither() {
    let report = b"\x1b[<0;10;5M";
    for at in 1..report.len() {
        let (mut h, _rx) = pair([CLICKS, b""]);
        let (start, rest) = report.split_at(at);
        h.input(1, start);
        let still_off = config_from("[options]\nmouse = false\nstatus = \"off\"\n");
        h.state.apply_config(still_off);
        h.input(1, rest);
        assert_told(&h, 0, &[report]);
        h.input(1, b"x");
        assert_told(&h, 0, &[b"x"]);
    }
}

#[test]
fn a_report_is_placed_past_a_bar_at_the_top() {
    let (mut h, _rx) = Harness::viewing_options(|o| o.status_position = StatusPosition::Top);
    assert_eq!(h.new_window(0, true), (WindowId(1), P1));
    h.state.pane_output(P1, MOTION);
    let bar = h.frame_row(1, 0);
    assert!(bar.starts_with("[a] 0:"), "{bar:?}");
    expect_mouse(&mut h, 1);
    h.input(1, b"\x1b[<0;6;1M\x1b[<0;6;1m");
    assert_eq!(h.window_focus(0).0, WindowId(1), "a press on the bar");
    h.input(1, b"\x1b[<65;6;1M\x1b[<35;6;1M");
    assert_told(&h, 0, &[]);
    assert_told(&h, 1, &[]);
    h.input(1, b"\x1b[<0;10;2M");
    assert_told(&h, 1, &[b"\x1b[<0;10;1M"]);
}

#[test]
fn a_report_of_a_panned_client_is_placed_in_the_pane_it_shows() {
    let sizes = [Size::new(80, 24), Size::new(40, 24)];
    let (mut h, _outboxes) = Harness::viewed_by(|o| o.window_size = WindowSize::Largest, sizes);
    split_and_shown(&mut h);
    h.state.pane_output(P1, CLICKS);
    expect_mouse(&mut h, 2);
    h.input(2, b"\x1b[<0;6;6M");
    assert_told(&h, 1, &[b"\x1b[<0;5;6M"]);
}

#[test]
fn a_press_after_the_prefix_reaches_the_program_and_the_key_still_acts() {
    let (mut h, _rx) = pair([CLICKS, b""]);
    h.input(1, b"\x02\x1b[<0;10;5Mc");
    assert_told(&h, 0, &[b"\x1b[<0;10;5M"]);
    assert_eq!(h.session(0).windows.len(), 2);
}
