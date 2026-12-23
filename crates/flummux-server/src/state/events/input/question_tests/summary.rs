//! The answer to a question with several options, shown once more before it is
//! sent.

use flummux_config::BoxPosition;
use flummux_protocol::Attrs;

use super::*;
use crate::command::Choice;
use crate::floating::ReadSoFar;
use crate::floating::tests::root_key;
use crate::keys::{Key, KeyCode, Mods};

/// The first line of a summary that flummux wrote.
const HEADING: &str = "Your answer:";
/// Longer than `escape-time`.
const PAST_ESCAPE: Duration = Duration::from_millis(10);

/// Where to deploy, with a title and descriptions, several answers and text.
fn deploy() -> QuestionText {
    let option = |label: &str| Choice {
        label: label.to_owned(),
        description: Some("described".to_owned()),
    };
    QuestionText {
        title: Some("Deploy".to_owned()),
        text: "Where should it go?".to_owned(),
        options: ["staging", "a second place", "production"]
            .map(option)
            .to_vec(),
        multiple: true,
        allow_text: true,
    }
}

/// 30 lines over the options of [`colours`], several of which may be chosen.
fn tall() -> QuestionText {
    QuestionText {
        text: ["x"; 30].join("\n"),
        ..colours(true, true)
    }
}

/// Types each of `keys` alone into client 1's box, drawing it before each and
/// after the last.
fn type_each(h: &mut Harness, keys: &[&[u8]]) {
    for key in keys {
        h.state.render_dirty();
        h.input(1, key);
    }
    h.state.render_dirty();
}

/// [`answerable`], on a client of `size`, with each of `keys` typed.
fn typed_on(size: Size, text: &QuestionText, keys: &[&[u8]]) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = Harness::viewing_configured(config_from(""), INPUT_BACKLOG, size);
    h.state.open_float(ClientId(1), question_box(text));
    pause(&mut h);
    type_each(&mut h, keys);
    (h, rx)
}

/// [`typed_on`], and then Enter, so that the summary shows, its pause just
/// begun.
fn summed_up_on(size: Size, text: &QuestionText, keys: &[&[u8]]) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = typed_on(size, text, keys);
    type_each(&mut h, &[b"\r"]);
    assert!(shows_summary(&mut h), "{:#?}", screen(&mut h));
    (h, rx)
}

/// [`summed_up_on`] 80 columns and 24 rows.
fn summed_up(text: &QuestionText, keys: &[&[u8]]) -> (Harness, OutboxReceiver) {
    summed_up_on(Size::new(80, 24), text, keys)
}

/// Types Escape alone, which counts once `escape-time` is over.
fn escape(h: &mut Harness) {
    h.input(1, b"\x1b");
    h.clock.advance(PAST_ESCAPE);
    h.state.on_deadline();
    h.state.render_dirty();
}

/// Asserts that after a pause Enter ends client 1's question.
#[track_caller]
fn assert_enter_sends(h: &mut Harness) {
    pause(h);
    h.input(1, b"\r");
    assert!(question(h).is_none());
}

/// The rows of client 1's screen.
fn screen(h: &mut Harness) -> Vec<String> {
    let rows = h.state.clients[&ClientId(1)].size.rows;
    (0..rows)
        .map(|row| h.frame_row(1, row).trim().to_owned())
        .collect()
}

/// The rows of the box on client 1's screen.
fn drawn_box(h: &mut Harness) -> Vec<String> {
    let rows = screen(h).into_iter();
    rows.filter(|row| row.starts_with(['╭', '│', '╰']))
        .collect()
}

/// Whether the box on client 1's screen is a summary.
fn shows_summary(h: &mut Harness) -> bool {
    screen(h).iter().any(|row| row.contains("Esc goes back"))
}

#[test]
fn enter_shows_several_answers_once_more() {
    let keys: [&[u8]; 4] = [b"3", b"1", b"\x1b[A", b"or both"];
    let (mut h, _rx) = summed_up(&deploy(), &keys);
    assert_eq!(
        drawn_box(&mut h),
        [
            "╭─ agent 0 claude asks ────────╮",
            "│ Deploy                       │",
            "│ Where should it go?          │",
            "│                              │",
            "│ Your answer:                 │",
            "│ 1. [x] staging               │",
            "│ 3. [x] production            │",
            "│ > or both                    │",
            "╰─ Esc goes back, Enter sends ─╯",
        ]
    );
}

#[test]
fn a_narrow_summary_says_how_to_go_back_first() {
    for (cols, footer) in [
        (24, "─ Esc goes back ─"),
        (40, "─ Esc goes back, Enter sends ─"),
        (80, "─ Esc goes back, Enter sends, PgDn scrolls ─"),
    ] {
        let (mut h, _rx) = summed_up_on(Size::new(cols, 15), &tall(), &[b"1"]);
        let rows = screen(&mut h);
        assert!(rows.iter().any(|row| row.contains(footer)), "{rows:#?}");
    }
}

#[test]
fn without_text_the_summary_has_no_row_for_it() {
    for keys in [
        &[b"2" as &[u8]] as &[&[u8]],
        &[b"2", b"\x1b[B\x1b[B", b"  "],
    ] {
        let (mut h, _rx) = summed_up(&deploy(), keys);
        let rows = drawn_box(&mut h);
        assert!(rows[5].contains("2. [x] a second place"), "{rows:#?}");
        assert_eq!(rows.len(), 7, "{rows:#?}");
    }
}

#[test]
fn a_question_that_takes_one_answer_has_no_summary() {
    for (text, key) in [(colours(false, true), b"2"), (asks(&[]), b"x")] {
        let (mut h, _rx) = answerable(&text);
        type_each(&mut h, &[key, b"\r"]);
        assert!(question(&h).is_none(), "{text:?}");
    }
}

#[test]
fn a_label_cannot_pass_for_a_row_of_flummux_in_the_summary() {
    let mut text = asks(&["Your answer:", "red                  3. [x] blue"]);
    text.multiple = true;
    text.text = "Your answer:\n1. [x] no".to_owned();
    let size = Size::new(30, 24);
    let (mut h, _rx) = summed_up_on(size, &text, &[b"1", b"2"]);
    let frame = h.state.clients[&ClientId(1)].last_frame.as_ref().unwrap();
    let cols = usize::from(size.cols);
    let bold: Vec<String> = frame
        .cells
        .chunks(cols)
        .map(|row| {
            let inside = row.iter().skip_while(|cell| cell.ch != '│').skip(1);
            let bold = inside.filter(|cell| cell.attrs.contains(Attrs::BOLD));
            bold.map(|cell| cell.ch).collect::<String>()
        })
        .filter(|bold| !bold.trim().is_empty())
        .collect();
    assert_eq!(bold, [HEADING, "1. [x] ", "2. [x] "]);
    let rows = drawn_box(&mut h);
    let wrapped = rows.iter().find(|row| row.contains("3. [x] blue"));
    assert!(wrapped.unwrap().starts_with("│        "), "{rows:#?}");
}

#[test]
fn enter_sends_only_after_a_pause_that_each_key_starts_again() {
    for key in [b"\r" as &[u8], b"\x02", b"x", b"\x1b[200~a\x1b[201~"] {
        let (mut h, _rx) = summed_up(&deploy(), &[b"1"]);
        for ms in [0, 300, 400, 499] {
            h.clock.advance(Duration::from_millis(ms));
            h.input(1, key);
            assert!(question(&h).is_some(), "{key:?} {ms} ms later");
        }
        h.clock.advance(Duration::from_millis(499));
        h.input(1, b"\r");
        assert!(question(&h).is_some(), "{key:?} started it again");
        pause(&mut h);
        h.input(1, b"\r");
        assert!(question(&h).is_none(), "{key:?}");
        assert_pane_untouched(&h);
    }
}

#[test]
fn no_burst_sends_an_answer() {
    let (mut h, _rx) = answerable(&deploy());
    type_each(&mut h, &[b"1", b"\r\r\r"]);
    assert!(question(&h).is_some());
    let (mut h, _rx) = summed_up(&deploy(), &[b"1"]);
    pause(&mut h);
    for burst in [b"\r\r" as &[u8], b"x\r", b"\rx", b"\x1b[200~a\x1b[201~\r"] {
        h.input(1, burst);
        h.state.render_dirty();
        assert!(shows_summary(&mut h), "{burst:?}");
    }
}

#[test]
fn escape_in_the_pause_does_nothing() {
    let (mut h, _rx) = summed_up(&deploy(), &[b"1"]);
    escape(&mut h);
    assert!(shows_summary(&mut h));
}

#[test]
fn escape_goes_back_to_the_question_as_it_was_and_then_dismisses() {
    let keys: [&[u8]; 4] = [b"1", b"\x1b[A", b"pink", b"\x1b[B"];
    let (mut before, _rx) = typed_on(Size::new(80, 24), &tall(), &keys);
    let (mut h, _rx) = summed_up(&tall(), &keys);
    let kept = question(&h).cloned();
    pause(&mut h);
    escape(&mut h);
    assert_eq!(screen(&mut h), screen(&mut before));
    assert_eq!(question(&h).cloned(), kept);
    h.input(1, b"3");
    assert_eq!(highlighted(&h), Some(2), "no pause begins");
    escape(&mut h);
    assert!(question(&h).is_none());
    assert_pane_untouched(&h);
}

#[test]
fn a_question_gone_back_to_can_be_changed_and_answered() {
    let (mut h, _rx) = summed_up(&deploy(), &[b"1"]);
    pause(&mut h);
    escape(&mut h);
    type_each(&mut h, &[b"1", b"2", b"\r"]);
    let rows = drawn_box(&mut h);
    assert!(rows[5].contains("2. [x] a second place"), "{rows:#?}");
    assert_eq!(rows.len(), 7);
    h.input(1, b"\r");
    assert!(
        question(&h).is_some(),
        "a new summary has a pause of its own"
    );
    assert_enter_sends(&mut h);
}

#[test]
fn other_keys_and_pastes_do_nothing_in_the_summary() {
    let keys: [&[u8]; 4] = [b"1", b"\x1b[A", b"pink", b"\x1b[A"];
    let (mut h, _rx) = summed_up(&deploy(), &keys);
    let (rows, kept) = (screen(&mut h), question(&h).cloned());
    pause(&mut h);
    for key in [
        b"1" as &[u8],
        b"2",
        b"j",
        b"k",
        b"x",
        b" ",
        b"\x7f",
        b"\x1b[A",
        b"\x1b[B",
        b"\x02d",
        b"\x1b[200~blue\x1b[201~",
    ] {
        type_each(&mut h, &[key]);
        assert_eq!(
            (screen(&mut h), question(&h).cloned()),
            (rows.clone(), kept.clone())
        );
    }
    assert_pane_untouched(&h);
}

#[test]
fn a_paste_cut_off_by_the_summary_never_goes_on() {
    let (mut h, _rx) = answerable(&deploy());
    type_each(&mut h, &[b"1", b"\x1b[A", b"\x1b[200~a"]);
    let now = h.state.now();
    let later = now + ANSWER_GUARD;
    let (size, centre) = (Size::new(80, 24), BoxPosition::Center);
    let boxes = &mut h.state.clients.get_mut(&ClientId(1)).unwrap().boxes;
    let up = boxes.top_taking_keys_mut().unwrap();
    for (code, at) in [(KeyCode::Char('\r'), now), (KeyCode::Escape, later)] {
        let key = root_key(Key {
            code,
            mods: Mods::default(),
        });
        let read = ReadSoFar {
            alone: true,
            ..ReadSoFar::new(false, at)
        };
        up.press_question(&key, read, at, size, centre);
        up.paste_into_question((b"b", false), later, size, centre);
    }
    assert_eq!(text(&h), "a");
}

/// The summary of [`tall`], 13 of whose 34 lines are in view, scrolled to its
/// end with Enter: after each pause it is typed `times` times, 30 ms apart, of
/// which only the first scrolls and none sends.
#[track_caller]
fn entered_to_the_end(times: usize) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = summed_up_on(Size::new(80, 15), &tall(), &[b"1", b"3"]);
    for top in [13, 21] {
        pause(&mut h);
        for _ in 0..times {
            type_each(&mut h, &[b"\r"]);
            assert!(question(&h).is_some(), "nothing is sent");
            let boxes = &h.state.clients[&ClientId(1)].boxes;
            assert_eq!(boxes.shown().unwrap().scroll.top, top);
            h.clock.advance(Duration::from_millis(30));
        }
    }
    (h, rx)
}

#[test]
fn enter_sends_only_once_the_end_of_the_summary_was_in_view() {
    let (mut h, _rx) = entered_to_the_end(1);
    let rows = screen(&mut h);
    assert!(
        rows.iter().any(|row| row.contains("3. [x] blue")),
        "{rows:#?}"
    );
    pause(&mut h);
    type_each(&mut h, &[b"\x1b[5~", b"\r"]);
    assert!(question(&h).is_none(), "it was in view before");
}

#[test]
fn an_enter_that_scrolls_the_summary_begins_its_pause_again() {
    let (mut h, _rx) = entered_to_the_end(50);
    assert_enter_sends(&mut h);
}

#[test]
fn an_enter_held_from_the_question_on_sends_nothing() {
    let (mut h, _rx) = typed_on(Size::new(80, 24), &deploy(), &[b"1"]);
    type_each(&mut h, &[b"\r"]);
    h.clock.advance(Duration::from_millis(499));
    for _ in 0..100 {
        type_each(&mut h, &[b"\r"]);
        assert!(shows_summary(&mut h));
        h.clock.advance(Duration::from_millis(30));
    }
}

#[test]
fn the_page_keys_show_the_end_of_the_summary_and_begin_no_pause() {
    let (mut h, _rx) = summed_up_on(Size::new(80, 15), &tall(), &[b"1"]);
    pause(&mut h);
    type_each(&mut h, &[b"\x1b[6~", b"\x1b[6~", b"\x1b[5~", b"\r"]);
    assert!(question(&h).is_none());
}

#[test]
fn c_c_and_c_g_go_back_as_escape_does() {
    for key in [b"\x03", b"\x07"] {
        let (mut before, _rx) = typed_on(Size::new(80, 24), &tall(), &[b"1"]);
        let (mut h, _rx) = summed_up(&tall(), &[b"1"]);
        type_each(&mut h, &[key]);
        assert!(shows_summary(&mut h), "not in the pause");
        pause(&mut h);
        type_each(&mut h, &[key]);
        assert_eq!(screen(&mut h), screen(&mut before));
        h.input(1, key);
        assert!(question(&h).is_none(), "it dismisses the question");
    }
}

#[test]
fn a_covered_summary_stays_and_waits_for_a_pause_again() {
    let (mut h, _rx) = summed_up(&deploy(), &[b"1"]);
    pause(&mut h);
    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    pause(&mut h);
    type_each(&mut h, &[b"y", b"\r"]);
    assert!(shows_summary(&mut h));
    assert_enter_sends(&mut h);
}

#[test]
fn a_resize_keeps_the_summary_and_lays_the_question_out_again() {
    let (mut h, _rx) = summed_up(&tall(), &[b"1", b"3"]);
    pause(&mut h);
    let small = Size::new(40, 12);
    h.resize(1, small).unwrap();
    h.state.render_dirty();
    assert!(shows_summary(&mut h), "{:#?}", screen(&mut h));
    let (mut fresh, _rx) = typed_on(small, &tall(), &[b"1", b"3"]);
    escape(&mut h);
    assert_eq!(screen(&mut h), screen(&mut fresh));
}

#[test]
fn a_summary_wrapped_again_must_be_shown_to_its_end_again() {
    let mut asked = tall();
    asked.text = "word ".repeat(300).trim().to_owned();
    let (mut h, _rx) = summed_up_on(Size::new(80, 40), &asked, &[b"1"]);
    pause(&mut h);
    h.resize(1, Size::new(40, 12)).unwrap();
    type_each(&mut h, &[b"\r"]);
    assert!(shows_summary(&mut h));
}

#[test]
fn a_summary_that_no_longer_fits_ends_the_question() {
    let (mut h, _rx) = summed_up(&deploy(), &[b"1"]);
    h.resize(1, Size::new(20, 10)).unwrap();
    assert!(question(&h).is_none());
}
