//! What a copy of the selection takes when nothing is selected: the search
//! match at the cursor.

use flummux_config::ModeKeys;

use super::SearchDirection::{self, Down, Up};
use super::SearchEnd;
use super::tests::{WRAP, drawn, run, vi_at_top, wide_dense_copy};
use crate::copy::tests::{PERSON, copy_of, ctx, rect_of};
use crate::copy::{Acted, CopyAction, CopyLimits, CopyMode, Ctx, Motion, Pos};
use crate::model::AgentId;

/// The text `copy-selection` gives a person.
fn copied(c: &mut CopyMode, cx: &Ctx<'_>) -> String {
    copied_within(c, cx, PERSON)
}

/// The text `copy-selection` gives within `limits`.
fn copied_within(c: &mut CopyMode, cx: &Ctx<'_>, limits: CopyLimits) -> String {
    let action = CopyAction::from_name("copy-selection").unwrap();
    match c.act(action, 1, cx, limits) {
        Acted::Copied { text, .. } => text,
        other => panic!("copy-selection gave {other:?}"),
    }
}

/// A 3-row copy of `output` at `cols` columns under `keys`, after a search
/// for `text` that found it: down from the top, or up from the bottom.
fn landed(
    cols: u16,
    output: &str,
    text: &str,
    direction: SearchDirection,
    keys: ModeKeys,
) -> (CopyMode, Ctx<'static>) {
    let mut c = copy_of(cols, 3, 100, output.as_bytes());
    let cx = ctx(3, keys);
    let from = match direction {
        Down => Motion::HistoryTop,
        Up => Motion::HistoryBottom,
    };
    c.motion(from, &cx);
    assert_eq!(c.search(&run(text, direction), &cx, WRAP), SearchEnd::Found);
    (c, cx)
}

fn at(line: usize, col: u16) -> Pos {
    Pos { line, col }
}

#[test]
fn the_match_a_search_landed_on_is_copied() {
    for keys in [ModeKeys::Vi, ModeKeys::Emacs] {
        for direction in [Down, Up] {
            let (mut c, cx) = landed(20, "one two one", "two", direction, keys);
            assert_eq!(copied(&mut c, &cx), "two", "{keys:?} {direction:?}");
        }
    }
}

#[test]
fn the_text_copied_is_the_panes() {
    for (cols, output, text, want) in [
        (20, "x Beta", "beta", "Beta"),
        (4, "xxhello", "hello", "hello"),
        (4, "abc漢x", "漢x", "漢x"),
        (20, "x漢y", "漢", "漢"),
        (20, "x e\u{301}a", "e", "e\u{301}"),
        (20, "x e\u{301}a", "\u{301}", "e\u{301}"),
        (6, "foo   bar", " bar", " bar"),
        (1, "漢字", "漢", "漢"),
        (1, "漢字", "漢字", "漢字"),
        (20, "x \u{2764}\u{fe0f}y", "\u{2764}", "\u{2764}\u{fe0f}"),
        (20, "x 👨\u{200d}👩y", "👨\u{200d}👩", "👨\u{200d}👩"),
        (20, "x 👨\u{200d}👩y", "👨", "👨\u{200d}👩"),
        (20, "x 👨\u{200d}👩y", "👩", "👨\u{200d}👩"),
    ] {
        let (mut c, vi) = landed(cols, output, text, Down, ModeKeys::Vi);
        assert_eq!(copied(&mut c, &vi), want, "{text:?} in {output:?}");
    }
}

#[test]
fn the_match_at_or_just_before_the_cursor_is_copied() {
    let (mut c, vi) = landed(20, "one two  one", "two", Down, ModeKeys::Vi);
    let texts: Vec<String> = (2..=8)
        .map(|col| {
            c.move_to(at(0, col), &vi);
            copied(&mut c, &vi)
        })
        .collect();
    assert_eq!(texts, ["", "", "two", "two", "two", "two", ""]);
}

#[test]
fn the_match_holding_the_cursor_wins_over_one_ending_just_before_it() {
    let (mut c, vi) = landed(20, "TWOtwo", "two", Down, ModeKeys::Vi);
    c.move_to(at(0, 3), &vi);
    assert_eq!(copied(&mut c, &vi), "two");
}

#[test]
fn a_match_ending_a_full_row_is_just_before_the_next_rows_start() {
    for (keys, cursor) in [
        (ModeKeys::Vi, at(1, 0)),
        (ModeKeys::Emacs, at(1, 0)),
        (ModeKeys::Emacs, at(0, 6)),
    ] {
        let (mut c, cx) = landed(6, "abcdef\r\nnext", "def", Down, keys);
        c.move_to(cursor, &cx);
        assert_eq!(c.cursor(), cursor);
        assert_eq!(copied(&mut c, &cx), "def", "{keys:?} {cursor:?}");
    }
    let (mut c, vi) = landed(20, "abcdef\r\nnext", "def", Down, ModeKeys::Vi);
    c.move_to(at(1, 0), &vi);
    assert_eq!(copied(&mut c, &vi), "", "blanks lie between");
}

#[test]
fn a_match_partly_off_the_view_is_copied_whole() {
    let output = format!("{}xxxxhello\r\nq", "z\r\n".repeat(10));
    let mut c = copy_of(6, 2, 50, output.as_bytes());
    let vi = ctx(2, ModeKeys::Vi);
    c.search(&run("hello", Up), &vi, WRAP);
    c.motion(Motion::HistoryBottom, &vi);
    c.move_to(at(11, 0), &vi);
    assert_eq!((c.top(), copied(&mut c, &vi)), (11, "hello".to_owned()));

    let output = format!("xxxxhello\r\n{}", "z\r\n".repeat(10));
    let mut c = copy_of(6, 1, 50, output.as_bytes());
    let one_row = ctx(1, ModeKeys::Vi);
    c.motion(Motion::HistoryTop, &one_row);
    c.search(&run("hello", Down), &one_row, WRAP);
    assert_eq!((c.top(), copied(&mut c, &one_row)), (0, "hello".to_owned()));
}

#[test]
fn a_match_wholly_above_the_view_is_not_copied() {
    let mut c = copy_of(6, 2, 50, b"z\r\nabcdef\r\nq\r\nr");
    let vi = ctx(2, ModeKeys::Vi);
    c.search(&run("def", Up), &vi, WRAP);
    c.motion(Motion::HistoryBottom, &vi);
    c.move_to(at(2, 0), &vi);
    assert_eq!((c.top(), copied(&mut c, &vi)), (2, String::new()));
}

#[test]
fn a_narrowed_view_still_copies_the_match_at_the_cursor() {
    let mut c = wide_dense_copy(45);
    let vi = ctx(50, ModeKeys::Vi);
    c.move_to(at(45, 2), &vi);
    assert_eq!(drawn(&c, 4, 50)[45], "....", "past the highlight budget");
    assert_eq!(copied(&mut c, &vi), "needle");
}

#[test]
fn a_selection_wins_over_the_match_even_when_empty() {
    let (mut c, emacs) = landed(20, "one two", "two", Down, ModeKeys::Emacs);
    c.begin_selection();
    assert_eq!(copied(&mut c, &emacs), "");
    c.clear_selection(&emacs);
    assert_eq!(copied(&mut c, &emacs), "two");
}

#[test]
fn without_a_match_nothing_is_copied() {
    let (mut c, vi) = vi_at_top(20, b"one two");
    assert_eq!(copied(&mut c, &vi), "", "no search yet");
    c.search(&run("two", Down), &vi, WRAP);
    assert_eq!(c.search(&run("zzz", Down), &vi, WRAP), SearchEnd::Absent);
    assert_eq!(copied(&mut c, &vi), "", "the last search found nothing");
}

#[test]
fn of_overlapping_matches_the_landed_one_is_copied() {
    let (mut c, vi) = landed(12, "ABabA", "aba", Up, ModeKeys::Vi);
    assert_eq!(c.cursor(), at(0, 2));
    assert_eq!(
        copied(&mut c, &vi),
        "abA",
        "not `ABa`, which starts before it"
    );
}

#[test]
fn a_match_is_copied_for_whoever_may_repeat_its_search() {
    for (typed_by, asked_by, want) in [
        (None, None, "two"),
        (None, Some(7), ""),
        (Some(7), Some(7), "two"),
        (Some(7), Some(8), ""),
        (Some(7), None, "two"),
    ] {
        let (mut c, vi) = vi_at_top(20, b"one two");
        let mut search = run("two", Down);
        search.last.by = typed_by.map(AgentId);
        assert_eq!(c.search(&search, &vi, WRAP), SearchEnd::Found);
        let limits = CopyLimits {
            agent: asked_by.map(AgentId),
            ..PERSON
        };
        assert_eq!(
            copied_within(&mut c, &vi, limits),
            want,
            "typed by {typed_by:?}, asked by {asked_by:?}"
        );
    }
}

#[test]
fn a_search_from_the_right_half_of_a_wide_character_finds_it_only_going_up() {
    let output = "abcdefgh\r\n漢字\r\n字".as_bytes();
    for keys in [ModeKeys::Vi, ModeKeys::Emacs] {
        for (direction, found) in [(Up, at(1, 2)), (Down, at(2, 0))] {
            let k = ctx(3, keys);
            let mut c = rect_of(12, output, keys, (0, 0), (1, 3));
            assert_eq!(c.search(&run("字", direction), &k, WRAP), SearchEnd::Found);
            assert_eq!(c.cursor(), found, "{direction:?}, {keys:?}");
        }
    }
}
