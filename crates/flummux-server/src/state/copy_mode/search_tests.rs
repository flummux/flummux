//! Searching a pane's copy: the command, the pane's last search and the
//! highlights on show.

use flummux_protocol::Size;

use super::super::harness::{Command, Harness, INPUT_BACKLOG, P0, PaneId, human};
use super::tests::{acts, drawn, enter};
use crate::command::CommandError;
use crate::copy::{CopySearch, SearchDirection, SearchText};
use crate::outbox::OutboxReceiver;
use crate::testing::config_from;

/// A new search for `text` going `direction` on `pane`.
fn search(pane: PaneId, text: &str, direction: SearchDirection) -> Command {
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
fn repeat(pane: PaneId, search: CopySearch) -> Command {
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
