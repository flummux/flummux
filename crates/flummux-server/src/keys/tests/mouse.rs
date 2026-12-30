//! Mouse reports: decoded while `mouse` is on or once they are expected,
//! forwarded as typed otherwise, and encoded for programs that asked for them.

use super::paste::pasted;
use super::*;
use crate::keys::{Button, MouseEvent, MouseKind};
use crate::screen::{MouseEncoding, MouseReport, PaneModes};
use crate::testing::key_table;

fn mouse_on() -> KeyTable {
    KeyTable::defaults().with_mouse(true)
}

fn event(kind: MouseKind, col: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        col,
        row,
        mods: Mods::default(),
    }
}

fn mouse(kind: MouseKind, col: u16, row: u16) -> InputAction {
    InputAction::Mouse(event(kind, col, row))
}

fn decode(bytes: &[u8]) -> Vec<InputAction> {
    decode_with(&mouse_on(), bytes)
}

#[test]
fn sgr_mouse_decoded() {
    assert_eq!(
        decode(b"\x1b[<0;10;5M"),
        [mouse(MouseKind::Press(Button::Left), 9, 4)]
    );
    assert_eq!(
        decode(b"\x1b[<0;10;5m"),
        [mouse(MouseKind::Release(Button::Left), 9, 4)]
    );
    assert_eq!(
        decode(b"\x1b[<34;1;1M"),
        [mouse(MouseKind::Drag(Button::Right), 0, 0)]
    );
    assert_eq!(decode(b"\x1b[<64;3;3M"), [mouse(MouseKind::WheelUp, 2, 2)]);
    assert_eq!(
        decode(b"\x1b[<65;3;3M"),
        [mouse(MouseKind::WheelDown, 2, 2)]
    );
    assert_eq!(
        decode(b"\x1b[<66;3;3M\x1b[<67;3;3M"),
        [
            mouse(MouseKind::WheelLeft, 2, 2),
            mouse(MouseKind::WheelRight, 2, 2)
        ]
    );
    assert_eq!(decode(b"\x1b[<35;5;6M"), [mouse(MouseKind::Move, 4, 5)]);
    assert_eq!(
        decode(b"\x1b[<39;1;1M"),
        [InputAction::Mouse(MouseEvent {
            mods: Mods::SHIFT,
            ..event(MouseKind::Move, 0, 0)
        })]
    );
    let InputAction::Mouse(modified) = decode(b"\x1b[<28;1;1M")[0].clone() else {
        panic!("not a mouse event");
    };
    assert_eq!(
        modified.mods,
        Mods {
            ctrl: true,
            meta: true,
            shift: true
        }
    );
}

#[test]
fn mouse_between_text_keeps_the_text_in_order() {
    assert_eq!(
        decode(b"ab\x1b[<0;2;2Mcd"),
        [
            forward(b"ab"),
            mouse(MouseKind::Press(Button::Left), 1, 1),
            forward(b"cd")
        ]
    );
}

#[test]
fn mouse_off_forwards_sgr_bytes_verbatim() {
    let report: &[u8] = b"\x1b[<0;10;5M";
    assert_eq!(feed(report), [forward(report)]);
    let rooted = key_table(
        "C-b",
        "none",
        10,
        &[(Table::Root, "M-x", "select-pane -L", false)],
    );
    let mut decoder = PrefixDecoder::default();
    assert_eq!(decoder.feed(report, t0(), &rooted), [forward(report)]);
}

#[test]
fn unhandled_mouse_reports_are_swallowed() {
    for bytes in [
        &b"\x1b[<0;10M"[..],
        b"\x1b[<0;0;5M",
        b"\x1b[<35;4;4m",
        b"\x1b[<66;4;4m",
        b"\x1b[<67;4;4m",
        b"\x1b[<192;4;4M",
        b"\x1b[<195;4;4m",
        b"\x1b[<224;4;4M",
    ] {
        assert_eq!(decode(bytes), [], "{bytes:?}");
    }
}

#[test]
fn a_click_during_repeat_mode_is_a_mouse_event() {
    let keys = mouse_on();
    let mut decoder = PrefixDecoder::default();
    decoder.feed(b"\x02\x1b[1;5A", t0(), &keys);
    assert_eq!(
        decoder.feed(b"\x1b[<0;2;2M", ms(100), &keys),
        [mouse(MouseKind::Press(Button::Left), 1, 1)]
    );
    assert_eq!(decoder.feed(b"x", ms(100), &keys), [forward(b"x")]);
}

/// A decoder that has been fed one Escape and holds it.
fn decoder_holding_escape(keys: &KeyTable) -> PrefixDecoder {
    let mut decoder = PrefixDecoder::default();
    assert_eq!(decoder.feed(b"\x1b", t0(), keys), []);
    decoder
}

#[test]
fn a_lone_escape_waits_while_the_mouse_is_on() {
    let keys = mouse_on();
    let mut decoder = decoder_holding_escape(&keys);
    assert_eq!(decoder.deadline(), Some(ms(10)));
    assert_eq!(decoder.expire(ms(10), &keys), [forward(b"\x1b")]);
}

#[test]
fn escape_then_text_in_one_read_is_forwarded_with_the_mouse_on() {
    assert_eq!(decode(b"\x1b:w\r"), [forward(b"\x1b:w\r")]);
}

fn modes(mouse: MouseReport, mouse_encoding: MouseEncoding) -> PaneModes {
    PaneModes {
        mouse,
        mouse_encoding,
        ..PaneModes::default()
    }
}

#[test]
fn encode_mouse_sgr_and_x10() {
    let press = event(MouseKind::Press(Button::Left), 0, 0);
    let sgr = modes(MouseReport::Click, MouseEncoding::Sgr);
    assert_eq!(
        encode_mouse(&press, (9, 4), sgr),
        Some(b"\x1b[<0;10;5M".to_vec())
    );
    let release = event(MouseKind::Release(Button::Right), 0, 0);
    assert_eq!(
        encode_mouse(&release, (0, 0), sgr),
        Some(b"\x1b[<2;1;1m".to_vec())
    );
    let x10 = modes(MouseReport::Click, MouseEncoding::X10);
    assert_eq!(
        encode_mouse(&press, (9, 4), x10),
        Some(vec![0x1b, b'[', b'M', 32, 32 + 10, 32 + 5])
    );
    assert_eq!(
        encode_mouse(&release, (0, 0), x10),
        Some(vec![0x1b, b'[', b'M', 32 + 3, 33, 33])
    );
    assert!(encode_mouse(&press, (222, 222), x10).is_some());
    assert_eq!(encode_mouse(&press, (223, 0), x10), None);
    assert_eq!(encode_mouse(&press, (0, 223), x10), None);
    assert!(encode_mouse(&press, (223, 0), sgr).is_some());
}

#[test]
fn encode_mouse_sends_only_what_the_program_asked_for() {
    let drag = event(MouseKind::Drag(Button::Left), 0, 0);
    let wheel = event(MouseKind::WheelUp, 0, 0);
    let press = event(MouseKind::Press(Button::Left), 0, 0);
    for (level, drags) in [
        (MouseReport::Off, false),
        (MouseReport::Click, false),
        (MouseReport::Drag, true),
        (MouseReport::Motion, true),
    ] {
        let wants = modes(level, MouseEncoding::Sgr);
        assert_eq!(encode_mouse(&drag, (1, 1), wants).is_some(), drags);
        let any = level != MouseReport::Off;
        assert_eq!(encode_mouse(&wheel, (1, 1), wants).is_some(), any);
        assert_eq!(encode_mouse(&press, (1, 1), wants).is_some(), any);
    }
    assert_eq!(
        encode_mouse(&drag, (1, 1), modes(MouseReport::Drag, MouseEncoding::Sgr)),
        Some(b"\x1b[<32;2;2M".to_vec())
    );
    let ctrl_wheel = MouseEvent {
        mods: Mods::CTRL,
        ..wheel
    };
    assert_eq!(
        encode_mouse(
            &ctrl_wheel,
            (0, 0),
            modes(MouseReport::Click, MouseEncoding::Sgr)
        ),
        Some(b"\x1b[<80;1;1M".to_vec())
    );
}

/// The report of `kind` with Ctrl held, at a pane's first cell, in each
/// encoding: X10, UTF-8 and SGR.
fn ctrl_in_each_encoding(kind: MouseKind) -> [Vec<u8>; 3] {
    let event = MouseEvent {
        mods: Mods::CTRL,
        ..event(kind, 0, 0)
    };
    [MouseEncoding::X10, MouseEncoding::Utf8, MouseEncoding::Sgr].map(|encoding| {
        encode_mouse(&event, (0, 0), modes(MouseReport::Drag, encoding)).expect("reported")
    })
}

#[test]
fn encode_mouse_carries_the_sideways_wheel_in_every_encoding() {
    for (kind, old, sgr) in [
        (MouseKind::WheelLeft, b"\x1b[Mr!!", b"\x1b[<82;1;1M"),
        (MouseKind::WheelRight, b"\x1b[Ms!!", b"\x1b[<83;1;1M"),
    ] {
        let expected = [old.to_vec(), old.to_vec(), sgr.to_vec()];
        assert_eq!(ctrl_in_each_encoding(kind), expected);
    }
}

#[test]
fn encode_mouse_motion_only_for_all_motion() {
    let motion = event(MouseKind::Move, 0, 0);
    for level in [MouseReport::Off, MouseReport::Click, MouseReport::Drag] {
        assert_eq!(
            encode_mouse(&motion, (1, 1), modes(level, MouseEncoding::Sgr)),
            None
        );
    }
    assert_eq!(
        encode_mouse(
            &motion,
            (1, 1),
            modes(MouseReport::Motion, MouseEncoding::Sgr)
        ),
        Some(b"\x1b[<35;2;2M".to_vec())
    );
    assert_eq!(
        encode_mouse(
            &motion,
            (1, 1),
            modes(MouseReport::Motion, MouseEncoding::X10)
        ),
        Some(vec![0x1b, b'[', b'M', 32 + 35, 34, 34])
    );
}

#[test]
fn motion_keeps_the_prefix_and_repeat_mode() {
    let motion: &[u8] = b"\x1b[<35;2;2M";
    assert_eq!(
        decode(b"\x02\x1b[<35;2;2Mc"),
        [mouse(MouseKind::Move, 1, 1), key("c")]
    );
    let (mut decoder, keys) = after_repeatable(500);
    let keys = keys.with_mouse(true);
    assert_eq!(
        at(&mut decoder, &keys, 100, motion),
        [mouse(MouseKind::Move, 1, 1)]
    );
    assert_eq!(at(&mut decoder, &keys, 200, C_UP), [key("C-Up")]);
    let click = decode(b"\x02\x1b[<0;2;2Mc");
    assert_eq!(click.last(), Some(&forward(b"c")), "{click:?}");
}

#[test]
fn motion_after_a_key_that_ended_is_only_motion() {
    assert_eq!(
        decode(b"\x02\x1b[99Z\x1b[<35;2;2Mc"),
        [mouse(MouseKind::Move, 1, 1), forward(b"c")]
    );
}

#[test]
fn an_escape_before_a_motion_report_is_kept() {
    let keys = mouse_on();
    let mut decoder = decoder_holding_escape(&keys);
    assert_eq!(
        decoder.feed(b"\x1b[<35;2;2M", ms(1), &keys),
        [forward(b"\x1b"), mouse(MouseKind::Move, 1, 1)]
    );
}

#[test]
fn every_escape_typed_before_a_motion_report_is_kept() {
    assert_eq!(
        decode(b"\x1b\x1b\x1b[<35;2;2M"),
        [forward(b"\x1b\x1b"), mouse(MouseKind::Move, 1, 1)]
    );
}

#[test]
fn a_click_right_after_the_prefix_is_a_mouse_event() {
    assert_eq!(
        decode(b"\x02\x1b[<0;2;2M"),
        [mouse(MouseKind::Press(Button::Left), 1, 1)]
    );
}

#[test]
fn long_reports_are_still_one_report() {
    assert_eq!(
        decode(b"\x1b[<0;0000010;0000005M"),
        [mouse(MouseKind::Press(Button::Left), 9, 4)]
    );
}

#[test]
fn modifiers_survive_x10() {
    let keys = |mods| MouseEvent {
        mods,
        ..event(MouseKind::Press(Button::Middle), 0, 0)
    };
    let x10 = modes(MouseReport::Click, MouseEncoding::X10);
    let shift = encode_mouse(&keys(Mods::SHIFT), (0, 0), x10);
    assert_eq!(shift, Some(vec![0x1b, b'[', b'M', 32 + 1 + 4, 33, 33]));
    let ctrl_meta = Mods {
        ctrl: true,
        meta: true,
        shift: false,
    };
    let both = encode_mouse(&keys(ctrl_meta), (0, 0), x10);
    assert_eq!(both, Some(vec![0x1b, b'[', b'M', 32 + 1 + 8 + 16, 33, 33]));
    let release = MouseEvent {
        kind: MouseKind::Release(Button::Left),
        ..keys(Mods::CTRL)
    };
    let up = encode_mouse(&release, (0, 0), x10);
    assert_eq!(up, Some(vec![0x1b, b'[', b'M', 32 + 3 + 16, 33, 33]));
}

/// Two reads of one report, `gap_ms` apart, under `escape-time = 0` and the
/// mouse on.
fn split_report(gap_ms: u64) -> Vec<InputAction> {
    let keys = key_table("C-b", "none", 0, &[]).with_mouse(true);
    let mut decoder = PrefixDecoder::default();
    let mut actions = decoder.feed(b"\x1b[<0;10", t0(), &keys);
    actions.extend(decoder.feed(b";5M", ms(gap_ms), &keys));
    actions
}

#[test]
fn a_report_split_across_reads_is_one_event_even_at_escape_time_zero() {
    assert_eq!(
        split_report(0),
        [mouse(MouseKind::Press(Button::Left), 9, 4)]
    );
    let late = split_report(2);
    assert_eq!(late[0], forward(b"\x1b[<0;10"), "{late:?}");
}

#[test]
fn an_escape_split_from_its_report_is_one_event_at_escape_time_zero() {
    let keys = key_table("C-b", "none", 0, &[]).with_mouse(true);
    let mut decoder = PrefixDecoder::default();
    assert_eq!(decoder.feed(b"\x1b", t0(), &keys), []);
    assert_eq!(
        decoder.feed(b"[<0;10;5M", t0(), &keys),
        [mouse(MouseKind::Press(Button::Left), 9, 4)]
    );
}

/// The code and the button of each of buttons 8 to 11.
const EXTRA_BUTTONS: [(u16, Button); 4] = [
    (128, Button::Back),
    (129, Button::Forward),
    (130, Button::Tenth),
    (131, Button::Eleventh),
];

#[test]
fn thumb_buttons_are_buttons_of_their_own() {
    for (code, button) in EXTRA_BUTTONS {
        for (first, last, kind) in [
            (code, 'M', MouseKind::Press(button)),
            (code + 32, 'M', MouseKind::Drag(button)),
            (code, 'm', MouseKind::Release(button)),
        ] {
            let report = format!("\x1b[<{first};4;4{last}");
            assert_eq!(decode(report.as_bytes()), [mouse(kind, 3, 3)], "{report:?}");
        }
    }
}

#[test]
fn modifiers_are_read_from_sideways_and_thumb_reports() {
    for (report, kind) in [
        (&b"\x1b[<82;1;1M"[..], MouseKind::WheelLeft),
        (b"\x1b[<83;1;1M", MouseKind::WheelRight),
        (b"\x1b[<144;1;1M", MouseKind::Press(Button::Back)),
        (b"\x1b[<179;1;1M", MouseKind::Drag(Button::Eleventh)),
        (b"\x1b[<145;1;1m", MouseKind::Release(Button::Forward)),
    ] {
        let expected = InputAction::Mouse(MouseEvent {
            mods: Mods::CTRL,
            ..event(kind, 0, 0)
        });
        assert_eq!(decode(report), [expected], "{report:?}");
    }
}

#[test]
fn a_thumb_report_split_inside_its_code_is_one_event() {
    let keys = mouse_on();
    let mut decoder = PrefixDecoder::default();
    assert_eq!(decoder.feed(b"\x1b[<12", t0(), &keys), []);
    assert_eq!(
        decoder.feed(b"8;4;4M", t0(), &keys),
        [mouse(MouseKind::Press(Button::Back), 3, 3)]
    );
}

#[test]
fn encode_mouse_carries_buttons_8_to_11_in_every_encoding() {
    for (code, button) in EXTRA_BUTTONS {
        for (kind, code) in [
            (MouseKind::Press(button), code + 16),
            (MouseKind::Drag(button), code + 16 + 32),
        ] {
            let byte = u8::try_from(code + 32).unwrap();
            let utf8 = char::from(byte).to_string();
            let expected = [
                [&b"\x1b[M"[..], &[byte], b"!!"].concat(),
                [&b"\x1b[M"[..], utf8.as_bytes(), b"!!"].concat(),
                format!("\x1b[<{code};1;1M").into_bytes(),
            ];
            assert_eq!(ctrl_in_each_encoding(kind), expected, "{kind:?}");
        }
        let released = [
            b"\x1b[M3!!".to_vec(),
            b"\x1b[M3!!".to_vec(),
            format!("\x1b[<{};1;1m", code + 16).into_bytes(),
        ];
        assert_eq!(ctrl_in_each_encoding(MouseKind::Release(button)), released);
    }
}

#[test]
fn encode_mouse_utf8_carries_coordinates_past_94_in_two_bytes() {
    let utf8 = |at| {
        let press = event(MouseKind::Press(Button::Left), 0, 0);
        encode_mouse(&press, at, modes(MouseReport::Click, MouseEncoding::Utf8))
    };
    assert_eq!(utf8((94, 0)), Some(vec![0x1b, b'[', b'M', 32, 127, 33]));
    assert_eq!(
        utf8((95, 0)),
        Some(vec![0x1b, b'[', b'M', 32, 0xc2, 0x80, 33])
    );
    assert_eq!(
        utf8((300, 2014)),
        Some(vec![0x1b, b'[', b'M', 32, 0xc5, 0x8d, 0xdf, 0xbf])
    );
    assert_eq!(utf8((2015, 0)), None);
    assert_eq!(utf8((0, 2015)), None);
}

#[test]
fn reports_that_carry_on_a_gesture_keep_the_prefix_and_presses_end_it() {
    for (report, keeps) in [
        (&b"\x1b[<35;2;2M"[..], true), // motion
        (b"\x1b[<32;2;2M", true),      // drag
        (b"\x1b[<0;2;2m", true),       // release
        (b"\x1b[<160;2;2M", true),     // thumb button drag
        (b"\x1b[<128;2;2m", true),     // thumb button release
        (b"\x1b[<35;2;2m", true),      // release of no button: dropped
        (b"\x1b[<0;2;2M", false),      // press
        (b"\x1b[<64;2;2M", false),     // wheel up
        (b"\x1b[<65;2;2M", false),     // wheel down
        (b"\x1b[<66;2;2M", false),     // wheel left
        (b"\x1b[<67;2;2M", false),     // wheel right
        (b"\x1b[<128;2;2M", false),    // thumb button press
    ] {
        let actions = decode(&[b"\x02", report, b"c"].concat());
        let expected = if keeps { key("c") } else { forward(b"c") };
        assert_eq!(actions.last(), Some(&expected), "{report:?}: {actions:?}");
    }
}

#[test]
fn a_report_split_across_reads_keeps_the_prefix() {
    let keys = mouse_on().with_focus_events(true);
    let release = mouse(MouseKind::Release(Button::Left), 1, 1);
    for (reads, expected) in [
        (
            &[&b"\x02"[..], b"\x1b", b"[I", b"c"][..],
            vec![InputAction::Focus(true), key("c")],
        ),
        (
            &[&b"\x02\x1b[<35;2"[..], b";2M", b"c"],
            vec![mouse(MouseKind::Move, 1, 1), key("c")],
        ),
        (
            &[&b"\x02\x1b["[..], b"I\x1b[<0;2;2m", b"c"],
            vec![InputAction::Focus(true), release, key("c")],
        ),
    ] {
        let mut decoder = PrefixDecoder::default();
        let actions: Vec<_> = reads
            .iter()
            .flat_map(|read| decoder.feed(read, t0(), &keys))
            .collect();
        assert_eq!(actions, expected);
    }
}

#[test]
fn a_press_tmux_does_not_bind_is_swallowed_right_after_the_prefix() {
    for report in [
        &b"\x1b[<66;2;2M"[..],
        b"\x1b[<67;2;2M",
        b"\x1b[<128;2;2M",
        b"\x1b[<131;2;2M",
    ] {
        let mut decoder = PrefixDecoder::default();
        let keys = mouse_on();
        let prefix = decoder.decode_next(b"\x02", t0(), &keys, decoder.under());
        assert!(prefix.activity.used);
        let swallowed = decoder.decode_next(report, t0(), &keys, decoder.under());
        assert_eq!(swallowed.actions, [], "{report:?}");
        assert!(
            swallowed.activity.used,
            "a key that does nothing is still a use"
        );
        assert_eq!(decoder.feed(report, t0(), &keys).len(), 1);
    }
}

#[test]
fn a_press_tmux_does_not_bind_ends_a_repeat_window_and_is_an_event() {
    for report in [&b"\x1b[<66;2;2M"[..], b"\x1b[<128;2;2M"] {
        let (mut decoder, keys) = after_repeatable(500);
        let keys = keys.with_mouse(true);
        assert_eq!(at(&mut decoder, &keys, 100, report).len(), 1);
        assert_eq!(at(&mut decoder, &keys, 200, C_UP), [forward(C_UP)]);
    }
}

/// A decoder that expects mouse reports, under a table with the mouse off.
fn expecting() -> (PrefixDecoder, KeyTable) {
    let mut decoder = PrefixDecoder::default();
    decoder.expect_mouse();
    (decoder, KeyTable::defaults())
}

#[test]
fn a_decoder_that_expects_the_mouse_reads_reports_with_the_option_off() {
    let (mut decoder, keys) = expecting();
    let press = mouse(MouseKind::Press(Button::Left), 9, 4);
    assert_eq!(
        decoder.feed(b"a\x1b[<0;10;5Mb", t0(), &keys),
        [forward(b"a"), press.clone(), forward(b"b")]
    );
    assert_eq!(decoder.feed(b"\x1b[<0;10", t0(), &keys), []);
    assert_eq!(decoder.feed(b";5M", t0(), &keys), vec![press.clone()]);
    decoder.reset();
    assert_eq!(decoder.feed(b"\x1b[<0;10;5M", t0(), &keys), [press]);
}

/// Every way to cut `bytes` in two, neither half empty.
fn cuts(bytes: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    (1..bytes.len()).map(|at| bytes.split_at(at))
}

#[test]
fn a_reset_keeps_a_report_that_stopped_part_way() {
    let press = mouse(MouseKind::Press(Button::Left), 9, 4);
    for keys in [KeyTable::defaults(), KeyTable::defaults().with_mouse(true)] {
        for before in [&b""[..], b"\x02"] {
            for (start, rest) in cuts(b"\x1b[<0;10;5M") {
                let (mut decoder, _) = expecting();
                assert_eq!(decoder.feed(before, t0(), &keys), []);
                assert_eq!(decoder.feed(start, t0(), &keys), []);
                assert_eq!(decoder.reset(), [], "{start:?}");
                assert_eq!(
                    decoder.feed(&[rest, b"c"].concat(), ms(5), &keys),
                    [press.clone(), forward(b"c")],
                    "{start:?}: the prefix before it is forgotten"
                );
            }
        }
    }
}

#[test]
fn a_reset_keeps_an_escape_typed_before_a_report_unless_the_prefix_was() {
    let press = mouse(MouseKind::Press(Button::Left), 9, 4);
    for (before, typed) in [(&b""[..], &[forward(b"\x1b")][..]), (b"\x02", &[])] {
        let (mut decoder, keys) = expecting();
        assert_eq!(decoder.feed(before, t0(), &keys), []);
        assert_eq!(decoder.feed(b"\x1b\x1b[<0;10", t0(), &keys), []);
        assert_eq!(decoder.reset(), []);
        let expected = [typed, std::slice::from_ref(&press)].concat();
        assert_eq!(decoder.feed(b";5M", ms(5), &keys), expected);
    }
}

#[test]
fn what_a_reset_kept_is_still_given_up_on() {
    for start in [&b"\x1b"[..], b"\x1b[", b"\x1b[<0;10", b"\x1b\x1b[<0"] {
        let (mut decoder, keys) = expecting();
        assert_eq!(decoder.feed(start, t0(), &keys), []);
        assert_eq!(decoder.reset(), []);
        assert_eq!(decoder.expire(ms(10), &keys), [forward(start)]);

        let (mut decoder, keys) = expecting();
        decoder.feed(&[b"\x02", start].concat(), t0(), &keys);
        assert_eq!(decoder.reset(), []);
        assert_eq!(decoder.expire(ms(10), &keys), [], "typed after the prefix");
        assert_eq!(decoder.feed(b"c", ms(11), &keys), [forward(b"c")]);
    }
}

#[test]
fn a_paste_whose_start_a_reset_cuts_is_whole_while_reports_are_expected() {
    let paste = b"\x1b[200~\x02c\x1b[201~";
    for before in [&b""[..], b"\x02"] {
        for (start, rest) in cuts(paste) {
            let (mut decoder, keys) = expecting();
            decoder.feed(before, t0(), &keys);
            let mut actions = decoder.feed(start, t0(), &keys);
            actions.extend(decoder.reset());
            actions.extend(decoder.feed(rest, ms(5), &keys));
            let given: Vec<u8> = actions
                .into_iter()
                .flat_map(|action| match action {
                    InputAction::Forward(bytes) | InputAction::Paste { bytes, .. } => bytes,
                    other => panic!("{start:?}: {other:?}"),
                })
                .collect();
            assert_eq!(given, paste, "{start:?}");
        }
    }
}

#[test]
fn a_switch_of_table_keeps_a_report_that_stopped_part_way() {
    let press = mouse(MouseKind::Press(Button::Left), 9, 4);
    for (start, rest) in cuts(b"\x1b[<0;10;5M") {
        let (mut decoder, keys) = expecting();
        assert_eq!(decoder.feed(start, t0(), &keys), []);
        decoder.switch_table(TableId::PREFIX);
        assert_eq!(
            decoder.feed(&[rest, b"cc"].concat(), ms(5), &keys),
            [press.clone(), key("c"), forward(b"c")],
            "{start:?}"
        );
    }
}

#[test]
fn a_decoder_that_expects_the_mouse_types_everything_else() {
    let (mut decoder, keys) = expecting();
    for typed in [
        &b"\x1b[A"[..],
        b"\x1b[1;5C",
        b"\x1bx",
        b"\xc3\xa9",
        b"\x1b[I",
    ] {
        assert_eq!(decoder.feed(typed, t0(), &keys), [forward(typed)]);
    }
    assert_eq!(decoder.feed(b"\x1b", t0(), &keys), []);
    assert_eq!(decoder.expire(ms(10), &keys), [forward(b"\x1b")]);
    let paste = b"\x1b[200~\x1b[<0;10;5M\x1b[201~";
    assert_eq!(decoder.feed(paste, ms(20), &keys), [pasted(paste)]);
}

#[test]
fn no_report_ends_the_prefix_or_a_repeat_window_with_the_option_off() {
    for report in [
        &b"\x1b[<0;2;2M"[..], // press
        b"\x1b[<0;2;2m",      // release
        b"\x1b[<65;2;2M",     // wheel down
        b"\x1b[<66;2;2M",     // wheel left
        b"\x1b[<128;2;2M",    // thumb button press
        b"\x1b[<35;2;2M",     // motion
    ] {
        let (mut decoder, keys) = expecting();
        let actions = decoder.feed(&[b"\x02", report, b"c"].concat(), t0(), &keys);
        assert!(
            matches!(actions[0], InputAction::Mouse(_)),
            "{report:?}: {actions:?}"
        );
        assert_eq!(actions[1..], [key("c")], "{report:?}");

        let (mut decoder, keys) = after_repeatable(500);
        decoder.expect_mouse();
        assert_eq!(at(&mut decoder, &keys, 100, report).len(), 1);
        assert_eq!(
            at(&mut decoder, &keys, 200, C_UP),
            [key("C-Up")],
            "{report:?}"
        );
    }
}
