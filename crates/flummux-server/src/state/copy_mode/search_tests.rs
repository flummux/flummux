//! Searching a pane's copy: the command, the pane's last search and the
//! highlights on show.

use flummux_protocol::Size;

use super::super::harness::{Command, Harness, INPUT_BACKLOG, P0, PaneId, human};
use super::super::prompt::tests::{NO_TITLES, titles};
use super::tests::{act, acting, acts, drawn, enter, newest};
use crate::command::{CommandError, Outcome};
use crate::copy::{AtCell, CopySearch, SearchDirection, SearchText};
use crate::keys::{Button, Mods, MouseEvent, MouseKind};
use crate::model::ClientId;
use crate::outbox::OutboxReceiver;
use crate::testing::config_from;

/// A new search for `text` going `direction` on `pane`.
pub(super) fn search(pane: PaneId, text: &str, direction: SearchDirection) -> Command {
    Command::CopyModeSearch {
        pane,
        search: CopySearch::New {
            text: SearchText::new(text).unwrap(),
            direction,
        },
        count: 1,
    }
}

/// `search` repeated once on `pane`.
pub(super) fn repeat(pane: PaneId, search: CopySearch) -> Command {
    Command::CopyModeSearch {
        pane,
        search,
        count: 1,
    }
}

/// The line and column of `%0`'s copy-mode cursor.
fn cursor(h: &Harness) -> (usize, u16) {
    let c = h.pane(0).copy.as_ref().unwrap().cursor();
    (c.line, c.col)
}

/// Client 1 viewing `%0` after it printed `output`, in copy mode at the
/// top.
fn at_top(output: &[u8]) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
    h.state.pane_output(P0, output);
    h.run(human(1), enter(P0)).unwrap();
    acts(&mut h, P0, &["history-top"]);
    (h, rx)
}

#[test]
fn a_search_moves_to_the_match_and_n_repeats_it() {
    let (mut h, _rx) = at_top(b"one\r\ntwo one\r\nthree");
    h.run(human(1), search(P0, "one", SearchDirection::Down))
        .unwrap();
    assert_eq!(cursor(&h), (1, 4));
    h.run(human(1), repeat(P0, CopySearch::Again)).unwrap();
    assert_eq!(cursor(&h), (0, 0));
    h.run(human(1), repeat(P0, CopySearch::Reverse)).unwrap();
    assert_eq!(cursor(&h), (1, 4));
    h.run(human(1), repeat(P0, CopySearch::Reverse)).unwrap();
    assert_eq!(cursor(&h), (0, 0), "N twice goes the reverse way twice");
}

#[test]
fn nothing_found_is_an_error_and_is_remembered() {
    let (mut h, _rx) = at_top(b"one");
    let err = h
        .run(human(1), search(P0, "zzz", SearchDirection::Down))
        .unwrap_err();
    assert_eq!(err.to_string(), "no match for \"zzz\"");
    assert_eq!(
        h.pane(0).last_search.as_ref().map(|l| l.text.as_str()),
        Some("zzz")
    );
}

#[test]
fn the_last_search_outlives_copy_mode() {
    let (mut h, _rx) = at_top(b"one\r\ntwo one");
    h.run(human(1), search(P0, "one", SearchDirection::Down))
        .unwrap();
    acts(&mut h, P0, &["cancel"]);
    h.run(human(1), enter(P0)).unwrap();
    acts(&mut h, P0, &["history-top"]);
    h.run(human(1), repeat(P0, CopySearch::Again)).unwrap();
    assert_eq!(cursor(&h), (1, 4));
}

#[test]
fn repeating_with_no_search_and_searching_outside_copy_mode_fail() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    let err = h
        .run(human(1), search(P0, "x", SearchDirection::Down))
        .unwrap_err();
    assert_eq!(err.to_string(), "pane %0 is not in copy mode");
    h.run(human(1), enter(P0)).unwrap();
    let err = h.run(human(1), repeat(P0, CopySearch::Again)).unwrap_err();
    assert_eq!(err.to_string(), "no search to repeat");
}

#[test]
fn wrap_search_off_stops_at_the_end() {
    let config = config_from("[options]\nwrap-search = false\n");
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    h.state.pane_output(P0, b"one\r\ntwo");
    h.run(human(1), enter(P0)).unwrap();
    let err = h
        .run(human(1), search(P0, "one", SearchDirection::Down))
        .unwrap_err();
    assert_eq!(err.to_string(), "no match for \"one\"");
}

#[test]
fn a_stopped_search_says_how_to_go_on() {
    assert_eq!(
        CommandError::SearchStopped("needle".into()).to_string(),
        "search for \"needle\" stopped part way: search again to go on"
    );
}

#[test]
fn the_view_shows_the_matches_in_their_styles() {
    let (mut h, _rx) = at_top(b"ab ab");
    h.run(human(1), search(P0, "ab", SearchDirection::Down))
        .unwrap();
    let cells = drawn(&h).snapshot.cells;
    let look = &h.state.config.look;
    assert_eq!(
        (cells[3].fg, cells[3].bg),
        (look.copy_current_match.fg, look.copy_current_match.bg)
    );
    assert_eq!(
        (cells[0].fg, cells[0].bg),
        (look.copy_match.fg, look.copy_match.bg)
    );
}

/// The options that pick the vi copy-mode keys.
const VI: &str = "[options]\nmode-keys = \"vi\"\n";

/// Client 1 viewing `%0` after it printed `output`, with vi keys, put in
/// copy mode by its keys and moved to the top.
fn vi_at_top(output: &[u8]) -> (Harness, OutboxReceiver) {
    at_top_under(VI, output)
}

/// Like [`vi_at_top`], run by the configuration `toml`.
fn at_top_under(toml: &str, output: &[u8]) -> (Harness, OutboxReceiver) {
    let (mut h, rx) =
        Harness::viewing_configured(config_from(toml), INPUT_BACKLOG, Size::new(80, 24));
    h.state.pane_output(P0, output);
    h.input(1, b"\x02[");
    acts(&mut h, P0, &["history-top"]);
    (h, rx)
}

#[test]
fn slash_opens_the_prompt_and_enter_searches() {
    let (mut h, _rx) = vi_at_top(b"one\r\ntwo one");
    h.input(1, b"/");
    assert_eq!(titles(&h), ["Search down"]);
    let float = &h.state.floats_on(ClientId(1))[0];
    assert_eq!(
        (
            float.content().body.as_str(),
            float.content().footer.as_deref()
        ),
        ("", Some("Enter searches, Escape cancels"))
    );
    h.input(1, b"one\r");
    assert_eq!(titles(&h), NO_TITLES);
    assert_eq!(cursor(&h), (1, 4));
    h.input(1, b"N");
    assert_eq!(cursor(&h), (0, 0));
    h.input(1, b"n");
    assert_eq!(cursor(&h), (1, 4));
}

#[test]
fn question_mark_searches_up_and_emacs_keys_do_the_same() {
    let (mut h, _rx) = vi_at_top(b"one\r\ntwo one");
    acts(&mut h, P0, &["history-bottom"]);
    h.input(1, b"?");
    assert_eq!(titles(&h), ["Search up"]);
    h.input(1, b"one\r");
    assert_eq!(cursor(&h), (1, 4));
    let (mut e, _erx) = Harness::viewing(INPUT_BACKLOG);
    e.state.pane_output(P0, b"one\r\ntwo one");
    e.input(1, b"\x02[");
    e.input(1, b"\x12");
    assert_eq!(titles(&e), ["Search up"]);
    e.input(1, b"one\r");
    assert_eq!(titles(&e), NO_TITLES);
    assert_eq!(cursor(&e), (1, 4));
    e.input(1, b"\x13");
    assert_eq!(titles(&e), ["Search down"]);
}

#[test]
fn the_prompt_keeps_every_character_a_copy_can_hold() {
    let (mut h, _rx) = vi_at_top("ab a\u{200d}b".as_bytes());
    h.input(1, "/a\u{200d}".as_bytes());
    let float = &h.state.floats_on(ClientId(1))[0];
    assert_eq!(
        float.content().body,
        "a\u{fffd}",
        "shown marked, as a hidden character is"
    );
    h.input(1, b"b\r");
    let last = h.pane(0).last_search.as_ref().map(|l| l.text.as_str());
    assert_eq!(last, Some("a\u{200d}b"));
    assert_eq!(cursor(&h), (0, 3), "not the `ab` at column 0");
}

#[test]
fn keys_after_enter_in_a_search_burst_act() {
    let (mut h, _rx) = vi_at_top(b"one\r\ntwo one");
    h.typed(0);
    h.input(1, b"/one\rn\x02c");
    assert_eq!(cursor(&h), (0, 0), "the n after Enter searched on, round");
    assert_eq!(h.session(0).windows.len(), 2, "the chord ran");
    assert!(h.typed(0).is_empty(), "nothing reached the pane");
}

#[test]
fn escape_or_an_empty_answer_searches_nothing() {
    let (mut h, _rx) = vi_at_top(b"one");
    h.input(1, b"/\r");
    assert_eq!(titles(&h), NO_TITLES);
    assert!(h.pane(0).last_search.is_none());
    h.input(1, b"/one\x03");
    assert_eq!(titles(&h), NO_TITLES);
    assert!(h.pane(0).last_search.is_none());
}

#[test]
fn a_failed_search_shows_in_a_message() {
    let (mut h, _rx) = vi_at_top(b"one");
    h.input(1, b"/zzz\r");
    assert_eq!(h.shown(1).as_deref(), Some("no match for \"zzz\""));
    let config = config_from("[root-bindings]\nF5 = \"send-keys -X search-forward\"\n");
    let (mut r, _rrx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    r.input(1, b"\x1b[15~");
    assert_eq!(titles(&r), NO_TITLES, "no prompt outside copy mode");
    assert_eq!(r.shown(1).as_deref(), Some("pane %0 is not in copy mode"));
}

#[test]
fn a_prompt_whose_pane_left_copy_mode_shows_why() {
    let (mut h, _rx) = vi_at_top(b"one");
    h.input(1, b"/");
    h.run(human(1), act(P0, "cancel")).unwrap();
    h.input(1, b"one\r");
    assert_eq!(h.shown(1).as_deref(), Some("pane %0 is not in copy mode"));
}

/// `pane`'s copy-mode cursor moved to `col`, `row` of its view, then
/// `then` done there, as a mouse drag or click does.
fn at_cell(pane: PaneId, col: u16, row: u16, then: AtCell) -> Command {
    Command::CopyModeAt {
        pane,
        col,
        row,
        then,
    }
}

#[test]
fn a_cursor_the_mouse_moved_away_and_back_searches_again_from_itself() {
    let config = config_from(&format!("{VI}wrap-search = false\n"));
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    h.state
        .pane_output(P0, format!("foo{}bar", " ".repeat(77)).as_bytes());
    h.run(human(1), enter(P0)).unwrap();
    acts(&mut h, P0, &["history-top"]);
    h.run(human(1), search(P0, " bar", SearchDirection::Down))
        .unwrap();
    assert_eq!(
        cursor(&h),
        (0, 2),
        "on the last character of the match's row"
    );
    h.run(human(1), at_cell(P0, 0, 1, AtCell::Move)).unwrap();
    h.run(human(1), at_cell(P0, 2, 0, AtCell::Move)).unwrap();
    assert_eq!(cursor(&h), (0, 2));
    h.run(human(1), repeat(P0, CopySearch::Again))
        .expect("the match after the cursor, not after the match it left");
}

#[test]
fn a_mouse_selection_is_drawn_over_the_matches() {
    let (mut h, _rx) = at_top(b"ab ab ab ab");
    h.run(human(1), search(P0, "ab", SearchDirection::Down))
        .unwrap();
    h.run(human(1), at_cell(P0, 0, 0, AtCell::BeginSelection))
        .unwrap();
    h.run(human(1), at_cell(P0, 5, 0, AtCell::Move)).unwrap();
    let cells = drawn(&h).snapshot.cells;
    let look = &h.state.config.look;
    let style = |col: usize| (cells[col].fg, cells[col].bg);
    for col in 0..5 {
        assert_eq!(style(col), (look.mode.fg, look.mode.bg), "column {col}");
    }
    for col in [6, 7, 9, 10] {
        assert_eq!(
            style(col),
            (look.copy_match.fg, look.copy_match.bg),
            "column {col}"
        );
    }
}

/// The mouse event `kind` at column `col` of the top row.
fn at_row_0(kind: MouseKind, col: u16) -> MouseEvent {
    MouseEvent {
        kind,
        col,
        row: 0,
        mods: Mods::default(),
    }
}

#[test]
fn a_drag_while_the_search_prompt_is_open_selects_and_enter_searches_after_it() {
    let (mut h, _rx) = at_top_under(&format!("{VI}mouse = true\n"), b"one two one");
    h.input(1, b"/");
    h.state
        .mouse(ClientId(1), at_row_0(MouseKind::Press(Button::Left), 4));
    h.state
        .mouse(ClientId(1), at_row_0(MouseKind::Drag(Button::Left), 6));
    assert_eq!(cursor(&h), (0, 6));
    assert_eq!(titles(&h), ["Search down"], "the prompt stays open");
    h.input(1, b"one\r");
    assert_eq!(cursor(&h), (0, 8), "searched from where the drag left it");
    h.state
        .mouse(ClientId(1), at_row_0(MouseKind::Release(Button::Left), 8));
    let copied = h.state.buffers.newest_automatic().map(|b| b.text.clone());
    assert_eq!(copied.as_deref(), Some("two o"));
    assert!(h.pane(0).copy.is_none(), "the release copies and leaves");
}

#[test]
fn a_click_after_a_search_copies_nothing() {
    let (mut h, _rx) = at_top_under(&format!("{VI}mouse = true\n"), b"one two one");
    h.input(1, b"/two\r");
    for kind in [MouseKind::Press, MouseKind::Release] {
        h.state.mouse(ClientId(1), at_row_0(kind(Button::Left), 5));
    }
    assert_eq!(h.state.buffers.iter().count(), 0);
    assert!(h.pane(0).copy.is_some());
}

#[test]
fn copying_after_a_search_copies_the_match_and_leaves() {
    let cases: [(&str, [&[u8]; 2]); 2] = [(VI, [b"/two\r", b"\r"]), ("", [b"\x13two\r", b"\x1bw"])];
    for (toml, inputs) in cases {
        let (mut h, _rx) = at_top_under(toml, b"one two one");
        for input in inputs {
            h.input(1, input);
        }
        assert_eq!(newest(&h).as_deref(), Some("two"), "{toml:?}");
        assert!(h.pane(0).copy.is_none(), "{toml:?}");
    }
}

#[test]
fn every_selection_copy_takes_the_match_and_line_copies_do_not() {
    let (mut h, _rx) = at_top(b"one two");
    h.run(human(1), search(P0, "two", SearchDirection::Down))
        .unwrap();
    let copied = h.run(human(1), acting(P0, "copy-selection", Some(ClientId(1))));
    let want = Outcome::CopyModeActed {
        buffer: Some("buffer0".into()),
        clipboard: true,
        left: false,
    };
    assert_eq!(copied.ok(), Some(want));
    acts(
        &mut h,
        P0,
        &["append-selection", "copy-line", "copy-end-of-line"],
    );
    let texts: Vec<&str> = h.state.buffers.iter().map(|b| b.text.as_str()).collect();
    assert_eq!(texts, ["two", "one two", "twotwo"]);
    acts(&mut h, P0, &["copy-pipe-and-cancel"]);
    assert_eq!(newest(&h).as_deref(), Some("two"));
    assert!(h.pane(0).copy.is_none());
}
