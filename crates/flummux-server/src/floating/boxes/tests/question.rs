//! Tests of a question among a client's boxes: how it scrolls, what covers
//! it, and how it ends.

use super::*;
use crate::floating::question::tests::{DOWN, answer, asks, colours, question_box};
use crate::floating::{Asker, Body, Opener, Question, QuestionText, ReadSoFar};
use crate::keys::{Key, KeyCode, Mods};
use crate::layout::Rect;

/// A read of one key alone at `at`.
fn alone(at: Instant) -> ReadSoFar {
    ReadSoFar {
        alone: true,
        ..ReadSoFar::new(false, at)
    }
}

/// Types `action` alone at `at` into the topmost box of a client of `size`.
fn type_alone(boxes: &mut Boxes, action: &InputAction, at: Instant, size: Size) -> Option<Take> {
    let up = boxes.top_taking_keys_mut()?;
    up.press_question(action, alone(at), size, CENTER)
}

/// The key `code` with nothing held, typed without the prefix.
fn plain(code: KeyCode) -> InputAction {
    root_key(Key {
        code,
        mods: Mods::default(),
    })
}

/// A question whose text is 30 lines, with the options `a` and `b`, which are
/// on lines 31 and 32 counted from 0.
fn tall() -> QuestionText {
    QuestionText {
        text: ["x"; 30].join("\n"),
        ..asks(&["a", "b"])
    }
}

/// `text` asked on a client of `size` for long enough to be answered at the
/// moment returned.
fn asked(text: &QuestionText, size: Size) -> (Boxes, Instant) {
    let t0 = Instant::now();
    let mut boxes = Boxes::default();
    assert_eq!(boxes.open(question_box(text), size, CENTER, t0), NOTHING);
    (boxes, t0 + ANSWER_GUARD)
}

fn question(boxes: &Boxes) -> &Question {
    match &boxes.shown().expect("a box is up").float.body {
        Body::Question { question, .. } => question,
        body => panic!("{body:?}"),
    }
}

/// The lines in sight, the last not included.
fn in_view(boxes: &Boxes) -> std::ops::Range<usize> {
    let shown = boxes.shown().expect("a box is up");
    let top = shown.scroll.top;
    top..top + usize::from(shown.panel.body_size().rows)
}

#[test]
fn an_answer_ends_the_question_with_it() {
    let (mut boxes, at) = asked(&colours(false, false), SIZE);
    let two = plain(KeyCode::Char('2'));
    let enter = plain(KeyCode::Char('\r'));
    let mut press = |action| type_alone(&mut boxes, action, at, SIZE);
    assert_eq!(press(&two), Some(Take::Swallow));
    let chosen = Ending::Chosen(answer(&[1], None));
    assert_eq!(press(&enter), Some(Take::End(chosen.clone())));
    let ended = boxes.end(chosen.clone(), SIZE, CENTER, at);
    assert!(matches!(&ended[..], [(float, ending)]
        if float.opener == Opener::Question(7) && *ending == chosen));
}

#[test]
fn enter_first_scrolls_to_a_highlight_out_of_view() {
    let size = Size::new(80, 12);
    let (mut boxes, at) = asked(&tall(), size);
    assert_eq!(in_view(&boxes), 0..10);
    let enter = plain(KeyCode::Char('\r'));
    let mut press = |action: &InputAction| {
        let take = type_alone(&mut boxes, action, at, size);
        (take, in_view(&boxes))
    };
    let swallow = Some(Take::Swallow);
    assert_eq!(press(&root_key(DOWN)), (swallow.clone(), 22..32));
    assert_eq!(press(&plain(KeyCode::PageUp)), (swallow.clone(), 12..22));
    assert_eq!(press(&enter), (swallow, 22..32), "it only scrolls");
    let chosen = Take::End(Ending::Chosen(answer(&[0], None)));
    assert_eq!(press(&enter).0, Some(chosen));
}

/// [`tall`], with a description of `lines` lines under `a`, which then begins
/// on line 31 and has a line more, and one of 20 lines under `b`.
fn described(lines: usize) -> QuestionText {
    let mut text = tall();
    text.options[0].description = Some(vec!["d"; lines].join("\n"));
    text.options[1].description = Some(vec!["e"; 20].join("\n"));
    text
}

#[test]
fn enter_answers_only_with_the_whole_option_in_view() {
    let size = Size::new(80, 12);
    let enter = plain(KeyCode::Char('\r'));
    let chosen = Some(Take::End(Ending::Chosen(answer(&[0], None))));
    let one = plain(KeyCode::Char('1'));
    // The option is on lines 31 to 34, and 10 lines are in view.
    for (scrolled_to, revealed) in [(22, 25), (24, 25), (25, 25), (31, 31), (32, 31)] {
        let (mut boxes, at) = asked(&described(3), size);
        type_alone(&mut boxes, &one, at, size);
        assert_eq!(in_view(&boxes), 25..35, "moving to it shows all of it");
        let up = boxes.top_taking_keys_mut().expect("up");
        up.scroll_by(scrolled_to - 25);
        let top = in_view(&boxes).start;
        if top == revealed {
            assert_eq!(type_alone(&mut boxes, &enter, at, size), chosen, "{top}");
            continue;
        }
        let first = type_alone(&mut boxes, &enter, at, size);
        assert_eq!(first, Some(Take::Swallow), "{top}");
        assert_eq!(in_view(&boxes).start, revealed, "from {top}");
        assert_eq!(type_alone(&mut boxes, &enter, at, size), chosen, "{top}");
    }
}

#[test]
fn enter_answers_an_option_taller_than_the_view_from_its_last_line() {
    let size = Size::new(80, 12);
    let enter = plain(KeyCode::Char('\r'));
    let (mut boxes, at) = asked(&described(20), size);
    type_alone(&mut boxes, &plain(KeyCode::Char('1')), at, size);
    assert_eq!(in_view(&boxes), 42..52, "its last line is 51");
    type_alone(&mut boxes, &plain(KeyCode::PageUp), at, size);
    assert_eq!(in_view(&boxes), 32..42);
    let first = type_alone(&mut boxes, &enter, at, size);
    assert_eq!((first, in_view(&boxes)), (Some(Take::Swallow), 42..52));
    let chosen = Take::End(Ending::Chosen(answer(&[0], None)));
    assert_eq!(type_alone(&mut boxes, &enter, at, size), Some(chosen));
}

#[test]
fn page_down_and_page_up_scroll_one_view() {
    let size = Size::new(80, 12);
    let (mut boxes, at) = asked(&tall(), size);
    for (code, view) in [
        (KeyCode::PageDown, 10..20),
        (KeyCode::PageDown, 20..30),
        (KeyCode::PageDown, 23..33),
        (KeyCode::PageUp, 13..23),
        (KeyCode::PageUp, 3..13),
        (KeyCode::PageUp, 0..10),
    ] {
        type_alone(&mut boxes, &plain(code), at, size);
        assert_eq!(in_view(&boxes), view, "{code:?}");
    }
}

#[test]
fn the_highlight_stays_in_view_when_the_screen_shrinks_until_none_fits() {
    let (mut boxes, at) = asked(&tall(), Size::new(80, 40));
    type_alone(&mut boxes, &plain(KeyCode::Char('2')), at, SIZE);
    for rows in [24, 12, 5, 40, 7] {
        let squeezed = boxes.resize(Size::new(80, rows), CENTER, at);
        assert_eq!(squeezed.ended, NOTHING);
        assert!(
            in_view(&boxes).contains(&32),
            "{rows}: {:?}",
            in_view(&boxes)
        );
    }
    let ended = boxes.resize(Size::new(80, 4), CENTER, at).ended;
    assert!(matches!(&ended[..], [(_, Ending::CannotShow)]));
}

#[test]
fn the_end_of_a_long_answer_stays_in_view_as_it_is_typed() {
    let size = Size::new(24, 6);
    let (mut boxes, at) = asked(&asks(&[]), size);
    for _ in 0..200 {
        type_alone(&mut boxes, &plain(KeyCode::Char('w')), at, size);
    }
    let shown = boxes.shown().expect("up");
    assert_eq!(in_view(&boxes).end, shown.panel.lines());
}

#[test]
fn a_question_is_refused_where_it_or_who_asks_does_not_fit() {
    let t0 = Instant::now();
    for (small, size) in [(true, (23, 24)), (true, (80, 4)), (false, (24, 5))] {
        let size = Size::new(size.0, size.1);
        let ended = Boxes::default().open(question_box(&asks(&["a"])), size, CENTER, t0);
        assert_eq!(!ended.is_empty(), small, "{size:?}");
        assert!(
            ended
                .iter()
                .all(|(_, ending)| *ending == Ending::CannotShow)
        );
    }
    let id = "agent 12345678901";
    let asker = Asker::new(id, "", None);
    let question = Question::new(&asks(&["a"])).unwrap();
    let long = Float::question(asker, question, 7, None);
    let narrow = Boxes::default().open(long.clone(), Size::new(24, 24), CENTER, t0);
    assert_eq!(
        narrow,
        [(long.clone(), Ending::CannotShow)],
        "the id is cut"
    );
    assert_eq!(
        Boxes::default().open(long, Size::new(26, 24), CENTER, t0),
        NOTHING
    );
}

#[test]
fn a_question_lies_over_a_message_and_under_a_warning_and_a_prompt() {
    let t0 = Instant::now();
    let mut boxes = Boxes::default();
    boxes.open(float("ok?", &[Y], None), SIZE, CENTER, t0);
    boxes.open(question_box(&asks(&["a"])), SIZE, CENTER, t0);
    boxes.open(tree_box(), SIZE, CENTER, t0);
    push(&mut boxes, ordinary("hi", None), SIZE, t0);
    let below = [Layer::Tree, Layer::Message, Layer::Question, Layer::Prompt];
    assert_eq!(layers(&boxes), below);
    push(&mut boxes, warning("w"), SIZE, t0);
    let below = [Layer::Tree, Layer::Question, Layer::Warning, Layer::Prompt];
    assert_eq!(layers(&boxes), below);
    for kind in [
        BoxKind::Named,
        BoxKind::AnyCloses,
        BoxKind::Every,
        BoxKind::Unprefixed,
    ] {
        assert_eq!(taking(&boxes), Some(kind));
        close_by_key(&mut boxes, t0);
    }
}

#[test]
fn questions_show_one_at_a_time_and_do_not_count_with_prompts() {
    let t0 = Instant::now();
    let mut boxes = Boxes::default();
    for n in 0..MAX_FLOATS {
        let prompt = float(&n.to_string(), &[Y], None);
        assert_eq!(boxes.open(prompt, SIZE, CENTER, t0), NOTHING);
        let asking = question_box(&asks(&["a"]));
        assert_eq!(boxes.open(asking, SIZE, CENTER, t0), NOTHING, "{n}");
    }
    assert_eq!(layers(&boxes), [Layer::Question, Layer::Prompt]);
    let refused = boxes.open(float("x", &[Y], None), SIZE, CENTER, t0);
    assert_eq!(refused, [(float("x", &[Y], None), Ending::Displaced)]);
}

#[test]
fn the_status_bar_stays_clear_of_a_question_that_scrolls_beside_it() {
    let screen = Screen {
        size: SIZE,
        window: Rect {
            col: 0,
            row: 1,
            cols: 80,
            rows: 23,
        },
    };
    let mut boxes = Boxes::default();
    let t0 = Instant::now();
    boxes.open(question_box(&tall()), screen, BoxPosition::Top, t0);
    let rect = boxes.shown().unwrap().panel.rect;
    assert_eq!((rect.row, rect.rows), (1, 23));
    assert_eq!(question(&boxes).highlighted(), None);
}
