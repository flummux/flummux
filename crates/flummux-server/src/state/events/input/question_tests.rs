//! What a person's keys and pastes do to a question on their screen.

mod summary;

use std::time::{Duration, Instant};

use flummux_protocol::Size;

use crate::command::QuestionText;
use crate::floating::question::tests::{asks, colours, question_box};
use crate::floating::tests::{Y, float};
use crate::floating::{ANSWER_GUARD, Body, Question};
use crate::model::ClientId;
use crate::outbox::OutboxReceiver;
use crate::state::harness::{Harness, INPUT_BACKLOG};
use crate::testing::config_from;

/// Client 1 being asked `text`, the box just shown.
fn asked(text: &QuestionText) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
    h.state.open_float(ClientId(1), question_box(text));
    (h, rx)
}

/// [`asked`] of [`colours`] under the config `toml`, and when the box was
/// shown.
fn asked_under(toml: &str) -> (Harness, OutboxReceiver, Instant) {
    let size = Size::new(80, 24);
    let (mut h, rx) = Harness::viewing_configured(config_from(toml), INPUT_BACKLOG, size);
    let asking = question_box(&colours(false, false));
    h.state.open_float(ClientId(1), asking);
    let shown = h.state.now();
    (h, rx, shown)
}

/// [`asked`], with the pause over.
fn answerable(text: &QuestionText) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = asked(text);
    pause(&mut h);
    (h, rx)
}

/// Types nothing for long enough that the next key acts.
fn pause(h: &mut Harness) {
    h.clock.advance(ANSWER_GUARD);
}

/// The question client 1 is asked, whatever is over it, if there is one.
fn question(h: &Harness) -> Option<&Question> {
    let floats = h.state.floats_on(ClientId(1));
    floats.into_iter().find_map(|float| match &float.body {
        Body::Question { question, .. } => Some(&**question),
        _ => None,
    })
}

/// The row highlighted in client 1's question, which must be up.
fn highlighted(h: &Harness) -> Option<usize> {
    question(h).expect("the question is up").highlighted()
}

/// The text typed into client 1's question, which must be up.
fn text(h: &Harness) -> String {
    let question = question(h).expect("the question is up");
    question
        .entry
        .as_ref()
        .expect("a text row")
        .text()
        .to_owned()
}

/// Asserts that nothing client 1 typed reached its pane.
fn assert_pane_untouched(h: &Harness) {
    assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
}

#[test]
fn keys_are_ignored_until_a_pause() {
    let (mut h, _rx) = asked(&colours(false, false));
    for (wait, acts) in [(300, None), (400, None), (400, None), (500, Some(1))] {
        h.clock.advance(Duration::from_millis(wait));
        h.input(1, b"2");
        assert_eq!(highlighted(&h), acts, "{wait} ms later");
    }
    h.state.render_dirty();
    h.input(1, b"\r");
    assert!(question(&h).is_none(), "keys act at once from then on");
    assert_pane_untouched(&h);
}

#[test]
fn enter_answers_only_with_an_option_that_was_drawn() {
    let (mut h, _rx) = answerable(&colours(false, false));
    h.input(1, b"1");
    h.input(1, b"\r");
    assert_eq!(highlighted(&h), Some(0), "no frame has it");
    h.state.render_dirty();
    h.input(1, b"\r");
    assert!(question(&h).is_none());
}

#[test]
fn a_burst_never_answers() {
    let (mut h, _rx) = answerable(&colours(false, false));
    h.input(1, b"2\r");
    assert_eq!(highlighted(&h), Some(1), "after a pause it highlights");
    h.input(1, b"\r3");
    assert_eq!(highlighted(&h), Some(2), "nor with a key after Enter");

    let (mut h, _rx) = asked(&colours(false, false));
    h.clock.advance(Duration::from_millis(450));
    h.input(1, b"x");
    h.clock.advance(Duration::from_millis(100));
    h.input(1, b"2\r");
    assert_eq!(highlighted(&h), None);
    assert_pane_untouched(&h);
}

#[test]
fn text_and_enter_in_one_read_type_the_text_and_do_not_submit() {
    let (mut h, _rx) = answerable(&asks(&[]));
    h.input(1, b"yes\r");
    assert_eq!(text(&h), "yes");
    h.input(1, "\rn\u{e9}\r\r".as_bytes());
    assert_eq!(text(&h), "yesn\u{e9}");
    h.input(1, b"\r");
    assert!(question(&h).is_none());
    assert_pane_untouched(&h);
}

#[test]
fn a_covered_question_keeps_its_text_and_waits_for_a_pause_again() {
    let (mut h, _rx) = answerable(&colours(false, true));
    h.input(1, b"\x1b[A");
    h.input(1, b"pink");
    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    pause(&mut h);
    h.input(1, b"yz");
    assert_eq!(
        h.state.floats_on(ClientId(1)).len(),
        2,
        "a burst answers nothing"
    );
    h.input(1, b"y");
    assert_eq!(h.state.floats_on(ClientId(1)).len(), 1);
    assert_eq!(text(&h), "pink");
    h.input(1, b"\r");
    h.input(1, b"x");
    assert_eq!(text(&h), "pink", "the pause starts again");
    pause(&mut h);
    h.input(1, b"s");
    assert_eq!(text(&h), "pinks");
    h.input(1, b"\r");
    assert!(question(&h).is_none());
    assert_pane_untouched(&h);
}

#[test]
fn a_question_uncovered_any_way_waits_for_a_pause_again() {
    let second = Duration::from_secs(1);
    let times_out = |h: &mut Harness| {
        let timed = float("ok?", &[Y], Some(second));
        h.state.open_float(ClientId(1), timed);
        h.clock.advance(second);
        h.state.on_deadline();
    };
    let withdrawn = |h: &mut Harness| {
        h.state.open_float(ClientId(1), float("ok?", &[Y], None));
        pause(h);
        let is_prompt = |float: &crate::floating::Float| matches!(float.body, Body::Text(_));
        h.state.withdraw_float(ClientId(1), is_prompt);
    };
    let warned = |h: &mut Harness| {
        let shown = h.state.display_lasting(ClientId(1), "warning: x".into());
        shown.unwrap();
        pause(h);
        h.input(1, b"x");
    };
    let ways: [&dyn Fn(&mut Harness); 3] = [&times_out, &withdrawn, &warned];
    for (n, uncover) in ways.into_iter().enumerate() {
        let (mut h, _rx) = answerable(&colours(false, false));
        uncover(&mut h);
        h.input(1, b"2");
        assert_eq!(highlighted(&h), None, "way {n}");
        pause(&mut h);
        h.input(1, b"2");
        assert_eq!(highlighted(&h), Some(1), "way {n}");
    }
}

#[test]
fn a_question_opened_under_a_prompt_waits_for_a_pause_once_it_shows() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    h.state
        .open_float(ClientId(1), question_box(&colours(false, false)));
    pause(&mut h);
    h.input(1, b"y2");
    h.input(1, b"2");
    assert_eq!(highlighted(&h), None);
}

#[test]
fn a_message_and_a_resize_do_not_start_the_pause_again() {
    let (mut h, _rx) = answerable(&colours(false, false));
    h.show_message(1, "hi");
    h.resize(1, Size::new(70, 20)).unwrap();
    h.input(1, b"2");
    assert_eq!(highlighted(&h), Some(1), "a message covers no question");
}

/// Advances the clock to `ms` after `start`, acting on what falls due then.
fn advance_to(h: &mut Harness, start: Instant, ms: u64) {
    let at = start + Duration::from_millis(ms);
    h.clock.advance(at.saturating_duration_since(h.state.now()));
    h.state.on_deadline();
}

#[test]
fn a_prefix_in_the_pause_starts_it_again() {
    let (mut h, _rx) = answerable(&colours(false, false));
    h.input(1, b"1");
    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    pause(&mut h);
    h.input(1, b"y");
    let uncovered = h.state.now();
    for (ms, typed) in [(490, b"\x02"), (505, b"x"), (510, b"\r"), (1009, b"\r")] {
        advance_to(&mut h, uncovered, ms);
        h.state.render_dirty();
        h.input(1, typed);
        assert_eq!(highlighted(&h), Some(0), "{ms} ms");
    }
    advance_to(&mut h, uncovered, 1509);
    h.input(1, b"\r");
    assert!(question(&h).is_none());
}

#[test]
fn part_of_a_key_in_the_pause_starts_it_again_however_it_ends() {
    let escape_time = "[options]\nescape-time = 2000\n";
    let held: [&[&[u8]]; 7] = [
        &[b"\x1b"],
        &[b"\x1b[1"],
        &[b"\x1b", b"[1"],
        &[b"\x1bO"],
        &[b"\xe4\xb8"],
        &[b"\x1b\x1b\xe4"],
        &[b"\x02\x1b[1"],
    ];
    for (parts, rest) in held
        .into_iter()
        .flat_map(|parts| [&b"A2"[..], b"\r2", b"\x96A2"].map(|rest| (parts, rest)))
    {
        let (mut h, _rx, shown) = asked_under(escape_time);
        advance_to(&mut h, shown, 490);
        for part in parts {
            h.input(1, part);
        }
        advance_to(&mut h, shown, 510);
        h.input(1, rest);
        assert_eq!(highlighted(&h), None, "{parts:?} then {rest:?}");
        advance_to(&mut h, shown, 1010);
        h.input(1, b"2");
        assert_eq!(highlighted(&h), Some(1), "{parts:?} then {rest:?}");
    }
}

#[test]
fn a_key_held_to_its_deadline_in_the_pause_starts_it_again_from_when_it_was_typed() {
    let (mut h, _rx) = asked(&colours(false, false));
    let shown = h.state.now();
    advance_to(&mut h, shown, 495);
    h.input(1, b"\x1b");
    advance_to(&mut h, shown, 520);
    assert!(question(&h).is_some(), "it dismisses nothing");
    advance_to(&mut h, shown, 994);
    h.input(1, b"\x02");
    advance_to(&mut h, shown, 1493);
    h.input(1, b"2");
    assert_eq!(highlighted(&h), None);
}

#[test]
fn a_mouse_or_focus_report_in_two_reads_does_not_start_the_pause_again() {
    for (one, two) in [
        (&b"\x1b"[..], &b"[<0;1;1M"[..]),
        (b"\x1b[<0;1", b";1m"),
        (b"\x1b[", b"I"),
    ] {
        let (mut h, _rx, shown) = asked_under("[options]\nmouse = true\nfocus-events = true\n");
        advance_to(&mut h, shown, 490);
        h.input(1, one);
        h.input(1, two);
        advance_to(&mut h, shown, 500);
        h.input(1, b"2");
        assert_eq!(highlighted(&h), Some(1), "{one:?} {two:?}");
    }
}

#[test]
fn chords_are_swallowed() {
    let (mut h, _rx) = answerable(&colours(false, false));
    h.input(1, b"\x02c");
    h.input(1, b"\x022");
    assert_eq!(highlighted(&h), None);
    assert_eq!(h.session(0).windows.len(), 1);
}

#[test]
fn a_lone_escape_dismisses_after_escape_time() {
    let (mut h, _rx) = answerable(&asks(&[]));
    h.input(1, b"\x1b");
    assert!(question(&h).is_some());
    h.clock.advance(Duration::from_millis(10));
    h.state.on_deadline();
    assert!(question(&h).is_none());
    assert_pane_untouched(&h);
}

#[test]
fn a_paste_goes_into_the_text_row_and_never_submits() {
    let (mut h, _rx) = answerable(&asks(&[]));
    h.input(1, b"\x1b[200~a\nb\x1b[201~");
    assert_eq!(text(&h), "a b");
    h.input(1, b"\x1b[200~c\r\n\x1b[201~\r");
    assert_eq!(text(&h), "a bc ", "nor does a key in its read");
    h.input(1, b"\x1b[200~d\x1b[20");
    h.input(1, b"1~");
    assert_eq!(text(&h), "a bc d", "in two reads");
    assert_pane_untouched(&h);
}

#[test]
fn a_paste_begun_during_the_pause_is_dropped_whole_and_starts_it_again() {
    let (mut h, _rx) = asked(&asks(&[]));
    let shown = h.state.now();
    for (ms, typed) in [
        (400, &b"\x1b[200~a"[..]),
        (600, b"b\x1b[201~"),
        (1099, b"c"),
    ] {
        advance_to(&mut h, shown, ms);
        h.input(1, typed);
        assert_eq!(text(&h), "", "{ms} ms");
    }
    advance_to(&mut h, shown, 1599);
    h.input(1, b"\x1b[200~d\x1b[201~");
    assert_eq!(text(&h), "d");
    assert_pane_untouched(&h);
}

#[test]
fn a_paste_is_drawn_and_its_end_is_in_view() {
    let tall = QuestionText {
        text: ["x"; 30].join("\n"),
        ..asks(&[])
    };
    let (mut h, _rx) = answerable(&tall);
    h.state.render_dirty();
    let paste = format!("\x1b[200~{}the end\x1b[201~", "w".repeat(300));
    h.input(1, paste.as_bytes());
    let rows: Vec<String> = (0..24).map(|row| h.frame_row(1, row)).collect();
    assert!(rows.iter().any(|row| row.contains("the end")), "{rows:#?}");
}

#[test]
fn a_paste_begun_with_an_option_highlighted_is_dropped() {
    let (mut h, _rx) = answerable(&colours(false, true));
    h.input(1, b"1");
    h.input(1, b"\x1b[200~a\x1b[201~");
    assert_eq!((text(&h), highlighted(&h)), (String::new(), Some(0)));
    assert_pane_untouched(&h);
}

#[test]
fn a_paste_goes_on_into_the_question_it_began_in_when_a_prompt_covers_it() {
    let (mut h, _rx) = answerable(&asks(&[]));
    h.input(1, b"\x1b[200~a");
    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    h.input(1, b"b\x1b[201~");
    assert_eq!(text(&h), "ab");
    h.input(1, b"\x1b[200~c\x1b[201~");
    assert_eq!(text(&h), "ab", "one begun at the prompt is the prompt's");
}

#[test]
fn typing_draws_the_question_again() {
    let (mut h, _rx) = answerable(&asks(&[]));
    h.state.render_dirty();
    h.input(1, b"hello");
    let rows: Vec<String> = (0..24).map(|row| h.frame_row(1, row)).collect();
    assert!(rows.iter().any(|row| row.contains("> hello")), "{rows:#?}");
    let cursor = h.state.clients[&ClientId(1)]
        .last_frame
        .as_ref()
        .unwrap()
        .cursor;
    assert!(cursor.visible);
}
