//! Tests of a question among a client's boxes: how it scrolls, what covers
//! it, and how it ends.

use super::*;
use crate::command::QuestionText;
use crate::floating::question::tests::{DOWN, UP, answer, asks, colours, question_box};
use crate::floating::{Answer, Asker, Body, Opener, Question, ReadSoFar};
use crate::keys::{Key, KeyCode, Mods};
use crate::layout::Rect;

/// A read of one key alone at `at`.
fn alone(at: Instant) -> ReadSoFar {
    ReadSoFar {
        alone: true,
        ..ReadSoFar::new(false, at)
    }
}

/// Types `action` alone at `at` into the topmost box of a client of `size`,
/// which is then drawn. The pause of a summary that shows is over at `at`.
fn type_alone(boxes: &mut Boxes, action: &InputAction, at: Instant, size: Size) -> Option<Take> {
    let up = boxes.top_taking_keys_mut()?;
    let long_since = at.checked_sub(ANSWER_GUARD)?;
    let take = up.press_question(action, alone(at), long_since, size, CENTER);
    boxes.note_drawn();
    take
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

/// `text` asked on a client of `size` and drawn, for long enough to be
/// answered at the moment returned.
fn asked(text: &QuestionText, size: Size) -> (Boxes, Instant) {
    let t0 = Instant::now();
    let mut boxes = Boxes::default();
    assert_eq!(boxes.open(question_box(text), size, CENTER, t0), NOTHING);
    boxes.note_drawn();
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
fn a_tall_option_shows_from_its_start_and_enter_goes_on_to_its_end() {
    let size = Size::new(80, 12);
    let enter = plain(KeyCode::Char('\r'));
    let page_up = plain(KeyCode::PageUp);
    let (mut boxes, at) = asked(&described(20), size);
    let mut steps = |steps: &[(&InputAction, usize)]| {
        for (action, top) in steps {
            let take = type_alone(&mut boxes, action, at, size);
            assert_eq!(take, Some(Take::Swallow), "{action:?} to {top}");
            assert_eq!(in_view(&boxes), *top..top + 10, "{action:?}");
        }
        type_alone(&mut boxes, &enter, at, size)
    };
    // The option is on lines 31 to 51, and 10 lines are in view.
    let one = plain(KeyCode::Char('1'));
    let chosen = Some(Take::End(Ending::Chosen(answer(&[0], None))));
    assert_eq!(steps(&[(&one, 31), (&enter, 41), (&enter, 42)]), chosen);
    assert_eq!(steps(&[(&page_up, 32), (&enter, 42)]), chosen);
    let above = [(&page_up, 32), (&page_up, 22), (&enter, 31), (&enter, 41)];
    assert_eq!(steps(&above), Some(Take::Swallow));
    assert_eq!(steps(&[]), chosen);
    let (down, up) = (root_key(DOWN), root_key(UP));
    assert_eq!(
        steps(&[(&down, 52), (&up, 31), (&enter, 41), (&enter, 42)]),
        chosen
    );
}

#[test]
fn a_tall_option_stays_where_it_was_scrolled_to_until_the_highlight_moves() {
    let size = Size::new(80, 12);
    let (mut boxes, at) = asked(
        &QuestionText {
            multiple: true,
            ..described(20)
        },
        size,
    );
    let one = plain(KeyCode::Char('1'));
    let page_down = plain(KeyCode::PageDown);
    for (action, top) in [(&one, 31), (&page_down, 41), (&one, 41)] {
        type_alone(&mut boxes, action, at, size);
        assert_eq!(in_view(&boxes).start, top, "{action:?}");
    }
    type_alone(&mut boxes, &plain(KeyCode::Char(' ')), at, size);
    assert_eq!(in_view(&boxes).start, 41, "Space");
    assert_eq!(boxes.resize(Size::new(80, 14), CENTER, at).ended, NOTHING);
    assert_eq!(in_view(&boxes), 41..53, "a resize");
    let up = boxes.top_taking_keys_mut().expect("up");
    up.scroll_by(-100);
    assert_eq!(boxes.resize(size, CENTER, at).ended, NOTHING);
    assert_eq!(in_view(&boxes).start, 31, "none of it was in view");
}

/// Several answers are allowed to 30 lines of text with an option of each of
/// `lines` lines, the first of which is on line 31.
fn several(lines: &[usize]) -> QuestionText {
    let mut text = QuestionText {
        multiple: true,
        ..asks(&vec!["a"; lines.len()])
    };
    text.text = ["x"; 30].join("\n");
    for (option, &lines) in text.options.iter_mut().zip(lines) {
        option.description = (lines > 1).then(|| vec!["d"; lines - 1].join("\n"));
    }
    text
}

/// Types Enter, drawing the box after each, until it answers, and returns
/// what with and the first line in view after each Enter before that. For
/// several answers those are the Enters before the summary, from which it then
/// goes back to the question.
fn enter_until_answered(boxes: &mut Boxes, at: Instant, size: Size) -> (Answer, Vec<usize>) {
    let enter = plain(KeyCode::Char('\r'));
    let mut tops = Vec::new();
    for _ in 0..100 {
        if let Some(Take::End(Ending::Chosen(answer))) = type_alone(boxes, &enter, at, size) {
            type_alone(boxes, &plain(KeyCode::Escape), at, size);
            return (answer, tops);
        }
        if !boxes.shown().expect("a box is up").shows_summary() {
            tops.push(in_view(boxes).start);
        }
    }
    panic!("no answer after 100 Enters: {tops:?}");
}

/// Types each of `keys` alone, as [`type_alone`] does.
fn type_each(boxes: &mut Boxes, keys: &str, at: Instant, size: Size) {
    for key in keys.chars() {
        type_alone(boxes, &plain(KeyCode::Char(key)), at, size);
    }
}

#[test]
fn enter_answers_only_once_every_toggled_option_was_shown_to_its_end() {
    let size = Size::new(80, 12);
    let (mut boxes, at) = asked(&several(&[21, 21, 1]), size);
    type_each(&mut boxes, "1", at, size);
    assert_eq!(in_view(&boxes), 31..41);
    type_each(&mut boxes, "3", at, size);
    assert_eq!(in_view(&boxes), 64..74);
    type_each(&mut boxes, "\r", at, size);
    assert_eq!(question(&boxes).highlighted(), Some(0));
    let (answered, tops) = enter_until_answered(&mut boxes, at, size);
    assert_eq!((answered, tops), (answer(&[0, 2], None), vec![41, 42]));
}

#[test]
fn an_option_untoggled_need_not_be_shown() {
    let size = Size::new(80, 12);
    for keys in ["113", "311"] {
        let (mut boxes, at) = asked(&several(&[21, 21, 1]), size);
        type_each(&mut boxes, keys, at, size);
        let (answered, tops) = enter_until_answered(&mut boxes, at, size);
        assert_eq!((answered, tops), (answer(&[2], None), vec![]), "{keys}");
    }
}

#[test]
fn repeated_enter_shows_all_that_is_toggled_and_then_answers() {
    let lines = [21, 3, 35, 1, 12, 10, 11];
    for rows in [5, 6, 9, 12, 13, 40] {
        let size = Size::new(80, rows);
        for (toggled, scrolled) in [("1357", 0), ("1234567", 40), ("35", -7), ("7", -1000)] {
            let (mut boxes, at) = asked(&several(&lines), size);
            let mut drawn = vec![in_view(&boxes)];
            for key in toggled.chars() {
                type_alone(&mut boxes, &plain(KeyCode::Char(key)), at, size);
                drawn.push(in_view(&boxes));
            }
            let up = boxes.top_taking_keys_mut().expect("up");
            up.scroll_by(scrolled);
            boxes.note_drawn();
            drawn.push(in_view(&boxes));
            let (answered, tops) = enter_until_answered(&mut boxes, at, size);
            let view = in_view(&boxes).len();
            drawn.extend(tops.iter().map(|&top| top..top + view));
            let chosen: Vec<u8> = toggled.bytes().map(|key| key - b'1').collect();
            assert_eq!(answered, answer(&chosen, None), "{rows} {tops:?}");
            let panel = &boxes.shown().expect("up").panel;
            for at in chosen {
                let mut lines = panel.lines_of_row(at.into()).expect("an option");
                let all = lines.all(|line| drawn.iter().any(|view| view.contains(&line)));
                assert!(all, "{rows} rows, option {at}: {drawn:?}");
            }
        }
    }
}

#[test]
fn an_option_scrolled_past_undrawn_or_from_its_middle_was_not_shown() {
    let size = Size::new(80, 12);
    let one = plain(KeyCode::Char('1'));
    let enter = plain(KeyCode::Char('\r'));
    let (mut boxes, at) = asked(&described(20), size);
    type_alone(&mut boxes, &one, at, size);
    let up = boxes.top_taking_keys_mut().expect("up");
    for _ in 0..4 {
        up.scroll_by(3);
    }
    boxes.note_drawn();
    assert_eq!(in_view(&boxes), 43..53, "its last line is 51");
    let first = type_alone(&mut boxes, &enter, at, size);
    assert_eq!((first, in_view(&boxes)), (Some(Take::Swallow), 41..51));
}

#[test]
fn a_covered_question_shows_nothing() {
    let (mut boxes, at) = asked(&colours(false, false), SIZE);
    let mut covered = Boxes::default();
    covered.open(question_box(&colours(false, false)), SIZE, CENTER, at);
    covered.open(float("ok?", &[Y], None), SIZE, CENTER, at);
    covered.note_drawn();
    covered.end(Ending::Dismissed, SIZE, CENTER, at);
    let later = at + ANSWER_GUARD;
    for (boxes, answers) in [(&mut boxes, true), (&mut covered, false)] {
        let up = boxes.top_taking_keys_mut().expect("up");
        up.press_question(
            &plain(KeyCode::Char('1')),
            alone(later),
            later,
            SIZE,
            CENTER,
        );
        let enter = plain(KeyCode::Char('\r'));
        let take = up.press_question(&enter, alone(later), later, SIZE, CENTER);
        assert_eq!(matches!(take, Some(Take::End(_))), answers);
    }
}

/// [`asks`] of `labels`, with 500 characters of short words under the first.
fn wordy(labels: &[&str]) -> QuestionText {
    let mut text = asks(labels);
    let words: Vec<String> = (100..230).map(|n| n.to_string()).collect();
    text.options[0].description = Some(words.join(" ")[..500].to_owned());
    text
}

#[test]
fn an_option_wrapped_again_shows_from_its_start_and_must_be_shown_again() {
    let text = wordy(&["a"]);
    let (narrow, wide) = (Size::new(24, 9), Size::new(50, 9));
    let (mut boxes, at) = asked(&text, narrow);
    type_each(&mut boxes, "1\r", at, narrow);
    assert_eq!(in_view(&boxes), 9..16);
    assert_eq!(boxes.resize(wide, CENTER, at).ended, NOTHING);
    boxes.note_drawn();
    assert_eq!(in_view(&boxes), 2..9, "from its first line");
    let (answered, tops) = enter_until_answered(&mut boxes, at, wide);
    let last = boxes.shown().expect("up").panel.lines() - 7;
    assert!(last < 16, "{last}");
    assert_eq!((answered, tops), (answer(&[0], None), vec![last]));
}

#[test]
fn an_option_seen_to_its_end_must_be_seen_again_once_wrapped_unless_it_fits() {
    let text = QuestionText {
        multiple: true,
        ..wordy(&["a", "b"])
    };
    let narrow = Size::new(24, 9);
    for (rows, again) in [(9, true), (40, false)] {
        let (mut boxes, at) = asked(&text, narrow);
        type_each(&mut boxes, "1", at, narrow);
        let (_, tops) = enter_until_answered(&mut boxes, at, narrow);
        assert!(tops.len() > 2, "it is taller than the view: {tops:?}");
        type_each(&mut boxes, "2", at, narrow);
        let wide = Size::new(50, rows);
        assert_eq!(boxes.resize(wide, CENTER, at).ended, NOTHING);
        boxes.note_drawn();
        let (answered, tops) = enter_until_answered(&mut boxes, at, wide);
        assert_eq!(answered, answer(&[0, 1], None));
        assert_eq!(!tops.is_empty(), again, "{rows} rows: {tops:?}");
        assert_eq!(question(&boxes).highlighted(), Some(usize::from(!again)));
    }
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
    let below = [
        Layer::Tree,
        Layer::Message,
        Layer::Question,
        Layer::Warning,
        Layer::Prompt,
    ];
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
