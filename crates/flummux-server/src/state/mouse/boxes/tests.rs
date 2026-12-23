//! The mouse over a question, and around it.

use std::time::Duration;

use crate::command::QuestionText;
use crate::floating::question::tests::{asks, colours, question_box};
use crate::floating::tests::{Y, float};
use crate::floating::{ANSWER_GUARD, Body};
use crate::layout::Rect;
use crate::model::ClientId;
use crate::outbox::OutboxReceiver;
use crate::state::harness::Harness;

const LEFT: u16 = 0;
const WHEEL_UP: u16 = 64;
const WHEEL_DOWN: u16 = 65;
/// What was typed when nothing was.
const NOTHING: [Vec<u8>; 0] = [];

const MOUSE_ON: &str = "[options]\nmouse = true\n";

/// [`Harness::pointing_beside`] with the mouse on.
fn pointing() -> (Harness, OutboxReceiver) {
    Harness::pointing_beside(MOUSE_ON)
}

/// Client 1 of [`pointing`] being asked `text`, with the pause over, and where
/// the box is.
fn asked(text: &QuestionText) -> (Harness, OutboxReceiver, Rect) {
    let (mut h, rx) = pointing();
    let rect = ask(&mut h, text);
    h.clock.advance(ANSWER_GUARD);
    (h, rx, rect)
}

/// Asks client 1 `text`, and returns where the box is.
fn ask(h: &mut Harness, text: &QuestionText) -> Rect {
    h.state.open_float(ClientId(1), question_box(text));
    h.state.render_dirty();
    h.state.clients[&ClientId(1)]
        .boxes
        .shown()
        .unwrap()
        .panel
        .rect
}

/// The report of `button` at `col` and `row`, counted from 0, ending in
/// `last`: `M` for a press, a drag or the wheel, `m` for a release.
fn sgr(button: u16, (col, row): (u16, u16), last: char) -> Vec<u8> {
    format!("\x1b[<{button};{};{}{last}", col + 1, row + 1).into_bytes()
}

/// Has client 1's terminal send [`sgr`] of `button`, `at` and `last`.
fn report(h: &mut Harness, button: u16, at: (u16, u16), last: char) {
    h.input(1, &sgr(button, at, last));
}

/// The row highlighted in client 1's question and the line on its first row.
fn seen(h: &Harness) -> (Option<usize>, usize) {
    let boxes = &h.state.clients[&ClientId(1)].boxes;
    let shown = boxes.shown_question().expect("the question is up");
    let Body::Question { question, .. } = &shown.float.body else {
        panic!("not a question");
    };
    (question.highlighted(), shown.scroll.top)
}

/// The cell of the first option of the 3 [`colours`] in the box at `rect`:
/// the text is one line, with a blank one after it.
fn first_option(rect: Rect) -> (u16, u16) {
    (rect.col + 2, rect.row + 3)
}

/// 40 lines of text over one option.
fn tall() -> QuestionText {
    QuestionText {
        text: ["x"; 40].join("\n"),
        ..asks(&["a"])
    }
}

#[test]
fn a_click_highlights_a_row_and_never_toggles_or_submits() {
    for multiple in [false, true] {
        let (mut h, _rx, rect) = asked(&colours(multiple, true));
        let (col, row) = first_option(rect);
        for line in [1, 1, 3, 0] {
            report(&mut h, LEFT, (col, row + line), 'M');
            report(&mut h, LEFT, (col, row + line), 'm');
            assert_eq!(seen(&h).0, Some(usize::from(line)));
        }
        for off in [
            (col, row - 1),
            (col, row - 2),
            (rect.col, row + 1),
            (col, rect.row),
        ] {
            report(&mut h, LEFT, off, 'M');
            assert_eq!(seen(&h).0, Some(0), "{off:?} is no row");
        }
        assert_eq!(h.typed(0), NOTHING);
        if multiple {
            h.input(1, b"\r");
            assert_eq!(seen(&h).0, Some(0), "nothing was toggled");
        }
    }
}

#[test]
fn a_click_on_any_line_of_a_wrapped_emoji_label_highlights_its_option() {
    for (emoji, times, lines) in [
        ("🇫🇷", 50, 2),
        ("👍🏽", 50, 2),
        ("👨\u{200d}👩\u{200d}👧", 20, 3),
    ] {
        let label = emoji.repeat(times);
        let (mut h, _rx, rect) = asked(&asks(&[&label, "b"]));
        let (col, row) = first_option(rect);
        for (line, highlighted) in [(0, 0), (lines, 1), (lines - 1, 0), (lines, 1)] {
            report(&mut h, LEFT, (col + 9, row + line), 'M');
            assert_eq!(seen(&h).0, Some(highlighted), "{emoji} {line}");
        }
    }
}

#[test]
fn in_a_summary_the_wheel_scrolls_and_a_click_does_nothing() {
    let (mut h, _rx, _) = asked(&QuestionText {
        multiple: true,
        ..tall()
    });
    for key in [b"1", b"\r"] {
        h.input(1, key);
        h.state.render_dirty();
    }
    h.clock.advance(ANSWER_GUARD);
    let boxes = &h.state.clients[&ClientId(1)].boxes;
    let up = boxes.shown_question().expect("up");
    assert!(up.shows_summary());
    let rect = up.panel.rect;
    let inside = (rect.col + 2, rect.row + 1);
    report(&mut h, WHEEL_DOWN, inside, 'M');
    assert_eq!(seen(&h), (Some(0), 3));
    for row in 0..rect.rows {
        report(&mut h, LEFT, (rect.col + 2, rect.row + row), 'M');
        assert_eq!(seen(&h), (Some(0), 3), "{row}");
    }
}

#[test]
fn a_click_in_a_scrolled_question_highlights_the_row_drawn_there() {
    let (mut h, _rx, rect) = asked(&QuestionText {
        text: ["x"; 40].join("\n"),
        ..asks(&["a", "b", "c"])
    });
    for _ in 0..20 {
        report(&mut h, WHEEL_DOWN, (rect.col + 1, rect.row + 1), 'M');
    }
    let (_, top) = seen(&h);
    assert_eq!(top, 22, "44 lines, 22 in view");
    let last = rect.row + rect.rows - 2;
    for (row, highlighted) in [(last - 1, 1), (last, 2), (last - 2, 0)] {
        report(&mut h, LEFT, (rect.col + 2, row), 'M');
        assert_eq!(seen(&h), (Some(highlighted), top));
    }
}

#[test]
fn during_the_pause_the_mouse_does_nothing_and_does_not_restart_it() {
    let (mut h, _rx) = pointing();
    let rect = ask(&mut h, &colours(false, false));
    h.clock.advance(Duration::from_millis(499));
    report(&mut h, LEFT, first_option(rect), 'M');
    assert_eq!(seen(&h).0, None);
    h.clock.advance(Duration::from_millis(1));
    h.input(1, b"2");
    assert_eq!(seen(&h).0, Some(1));
    assert_eq!(h.typed(0), NOTHING);
}

#[test]
fn the_wheel_scrolls_three_lines_when_the_mouse_is_on() {
    let (mut h, _rx, rect) = asked(&tall());
    let inside = (rect.col + 1, rect.row + 1);
    for (button, top) in [
        (WHEEL_DOWN, 3),
        (WHEEL_DOWN, 6),
        (WHEEL_UP, 3),
        (WHEEL_UP, 0),
    ] {
        report(&mut h, button, inside, 'M');
        assert_eq!(seen(&h), (None, top));
    }
    report(&mut h, WHEEL_UP, inside, 'M');
    assert_eq!(seen(&h), (None, 0));

    let (mut h, _rx) = Harness::pointing_beside("[options]\nmouse = false\n");
    ask(&mut h, &tall());
    h.clock.advance(ANSWER_GUARD);
    report(&mut h, WHEEL_DOWN, inside, 'M');
    assert_eq!(seen(&h), (None, 0));
    assert_eq!(h.typed(0), NOTHING, "swallowed");
}

#[test]
fn an_event_outside_the_frame_goes_to_the_pane() {
    let (mut h, _rx, rect) = asked(&colours(false, false));
    assert!(rect.col > 1, "{rect:?}");
    let beside = (rect.col - 1, rect.row);
    report(&mut h, LEFT, beside, 'M');
    assert_eq!(h.typed(0), [sgr(LEFT, beside, 'M')]);
}

#[test]
fn an_event_outside_the_frame_goes_to_the_tree_under_the_question() {
    let (mut h, _rx) = pointing();
    h.input(1, b"\x02w");
    h.state.render_dirty();
    ask(&mut h, &colours(false, false));
    let line = |h: &mut Harness| {
        h.state.render_dirty();
        let boxes = &h.state.clients[&ClientId(1)].boxes;
        boxes
            .shown_tree()
            .unwrap()
            .float
            .tree()
            .unwrap()
            .view
            .selected_at()
    };
    let before = line(&mut h);
    report(&mut h, LEFT, (5, 1), 'M');
    assert_eq!(line(&mut h), 0, "it was {before}");
    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    report(&mut h, LEFT, (5, 2), 'M');
    assert_eq!(line(&mut h), 0, "a prompt is up over both");
    assert_eq!(h.typed(0), NOTHING);
}

#[test]
fn under_a_warning_or_a_prompt_the_mouse_does_nothing_in_a_question() {
    let prompt = |h: &mut Harness| {
        h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    };
    let warning = |h: &mut Harness| {
        let shown = h.state.display_lasting(ClientId(1), "warning: x".into());
        shown.unwrap();
    };
    for cover in [&prompt as &dyn Fn(&mut Harness), &warning] {
        let (mut h, _rx) = pointing();
        let rect = ask(&mut h, &tall());
        cover(&mut h);
        h.clock.advance(ANSWER_GUARD);
        report(&mut h, WHEEL_DOWN, (rect.col + 1, rect.row + 1), 'M');
        report(&mut h, LEFT, (rect.col + 2, rect.row + 1), 'M');
        assert_eq!(seen(&h), (None, 0));
        assert_eq!(h.typed(0), NOTHING, "swallowed");
        report(&mut h, LEFT, (0, 5), 'M');
        assert_eq!(h.typed(0), [sgr(LEFT, (0, 5), 'M')], "outside it");
    }
}

#[test]
fn a_press_in_a_pane_released_over_a_question_is_still_the_panes() {
    let (mut h, _rx) = pointing();
    report(&mut h, LEFT, (4, 5), 'M');
    let rect = ask(&mut h, &colours(false, false));
    h.clock.advance(ANSWER_GUARD);
    assert!(h.state.clients[&ClientId(1)].grab.is_some(), "it goes on");
    let over = (rect.col + 2, rect.row + 3);
    report(&mut h, 32, over, 'M');
    report(&mut h, LEFT, over, 'm');
    assert_eq!(
        h.typed(0),
        [
            sgr(LEFT, (4, 5), 'M'),
            sgr(32, over, 'M'),
            sgr(LEFT, over, 'm'),
        ]
    );
    assert_eq!(seen(&h).0, None, "the question has neither");
    report(&mut h, LEFT, over, 'M');
    report(&mut h, LEFT, over, 'm');
    assert_eq!(h.typed(0), NOTHING, "the next click is the question's");
    assert_eq!(seen(&h).0, Some(0));
}

#[test]
fn a_question_over_the_status_bar_has_the_mouse_there() {
    let (mut h, _rx) = pointing();
    let rect = ask(&mut h, &tall());
    assert_eq!((rect.row, rect.rows), (0, 24), "it covers the bar's row");
    h.clock.advance(ANSWER_GUARD);
    report(&mut h, WHEEL_DOWN, (rect.col + 1, 23), 'M');
    assert_eq!(seen(&h), (None, 3));
}
