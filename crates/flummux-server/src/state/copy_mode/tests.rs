//! Copy mode on a pane: entering it, running its commands, and what output,
//! resizes and closing do to it.

use std::fmt::Write as _;

use flummux_protocol::{Size, TermModes};

use super::super::harness::{Command, Harness, INPUT_BACKLOG, P0, P1, PaneId, human};
use crate::buffers::{BufferError, MAX_BUFFER_BYTES};
use crate::command::{Axis, CommandError, Outcome};
use crate::copy::CopyAction;
use crate::model::ClientId;
use crate::render::Look;
use crate::testing::config_from;

/// `copy-mode` on `pane`.
pub(super) fn enter(pane: PaneId) -> Command {
    Command::EnterCopyMode {
        pane,
        page_up: false,
        exit_at_bottom: false,
    }
}

/// `send-keys -X name` on `pane`, with no clipboard.
pub(super) fn act(pane: PaneId, name: &str) -> Command {
    acting(pane, name, None)
}

/// `send-keys -X name` on `pane`, copying to `clipboard`'s clipboard.
pub(super) fn acting(pane: PaneId, name: &str, clipboard: Option<ClientId>) -> Command {
    Command::CopyModeAction {
        pane,
        action: CopyAction::from_name(name).unwrap(),
        count: 1,
        clipboard,
    }
}

/// Runs each named copy-mode command on `pane` as client 1, expecting
/// success.
pub(super) fn acts(h: &mut Harness, pane: PaneId, names: &[&str]) {
    for name in names {
        h.run(human(1), act(pane, name)).unwrap();
    }
}

/// The rows `%0` shows in copy mode.
fn shown(h: &Harness) -> Vec<String> {
    let pane = h.pane(0);
    let copy = pane.copy.as_ref().unwrap();
    let snapshot = copy.snapshot(
        pane.size,
        TermModes::default(),
        &Look::default().mode,
        flummux_config::ModeKeys::Emacs,
    );
    let cols = usize::from(snapshot.size.cols);
    snapshot
        .cells
        .chunks(cols)
        .map(|row| {
            row.iter()
                .map(|c| c.ch)
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

/// `n` lines, each `text` and its number.
fn numbered(text: &str, n: usize) -> String {
    let mut lines = String::new();
    for i in 0..n {
        write!(lines, "{text}{i}\r\n").unwrap();
    }
    lines
}

/// The text of the newest automatic buffer.
fn newest(h: &Harness) -> Option<String> {
    h.state
        .buffers
        .newest_automatic()
        .map(|buffer| buffer.text.clone())
}

#[test]
fn entering_freezes_the_pane_until_cancel() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.print_lines(0, 5);
    h.take_dirty(0);
    assert_eq!(
        h.run(human(1), enter(P0)).ok(),
        Some(Outcome::CopyModeEntered)
    );
    assert!(h.take_dirty(0));
    let frozen = shown(&h);
    h.state.pane_output(P0, b"new output\r\n");
    assert_eq!(shown(&h), frozen);
    h.run(human(1), act(P0, "cancel")).unwrap();
    assert!(h.pane(0).copy.is_none());
}

#[test]
fn copy_selection_and_cancel_makes_a_buffer_and_leaves() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.state.pane_output(P0, b"first line\r\nsecond");
    h.run(human(1), enter(P0)).unwrap();
    acts(
        &mut h,
        P0,
        &["history-top", "begin-selection", "end-of-line"],
    );
    assert_eq!(
        h.run(human(1), act(P0, "copy-selection-and-cancel")).ok(),
        Some(Outcome::CopyModeActed {
            buffer: Some("buffer0".to_owned()),
            clipboard: false,
            left: true,
        })
    );
    assert_eq!(newest(&h).as_deref(), Some("first line"));
    assert!(h.pane(0).copy.is_none());
}

#[test]
fn copy_selection_clears_the_selection_and_no_clear_keeps_it() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.state.pane_output(P0, b"abc");
    h.run(human(1), enter(P0)).unwrap();
    acts(
        &mut h,
        P0,
        &["history-top", "begin-selection", "cursor-right"],
    );
    acts(&mut h, P0, &["copy-selection-no-clear"]);
    assert!(h.pane(0).copy.as_ref().unwrap().selection().is_some());
    acts(&mut h, P0, &["copy-selection"]);
    let copy = h.pane(0).copy.as_ref().unwrap();
    assert!(copy.selection().is_none());
    assert_eq!(newest(&h).as_deref(), Some("a"));
    assert_eq!(h.state.buffers.iter().count(), 2);
}

#[test]
fn a_copy_with_no_selection_makes_no_buffer_and_still_cancels() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.run(human(1), enter(P0)).unwrap();
    assert_eq!(
        h.run(human(1), act(P0, "copy-selection-and-cancel")).ok(),
        Some(Outcome::CopyModeActed {
            buffer: None,
            clipboard: false,
            left: true,
        })
    );
    assert_eq!(h.state.buffers.iter().count(), 0);
}

#[test]
fn selection_survives_eviction_and_clear() {
    let config = config_from("[options]\nhistory-limit = 10\n");
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    h.state.pane_output(P0, numbered("line", 5).as_bytes());
    h.run(human(1), enter(P0)).unwrap();
    acts(
        &mut h,
        P0,
        &[
            "history-top",
            "begin-selection",
            "cursor-down",
            "end-of-line",
        ],
    );
    h.state.pane_output(P0, numbered("", 200).as_bytes());
    h.state.pane_output(P0, b"\x1b[2J\x1b[3J");
    acts(&mut h, P0, &["copy-selection"]);
    assert_eq!(newest(&h).as_deref(), Some("line0\nline1"));
}

#[test]
fn a_command_on_a_pane_not_in_copy_mode_fails() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    assert!(matches!(
        h.run(human(1), act(P0, "cursor-up")),
        Err(CommandError::NotInCopyMode(P0))
    ));
    assert_eq!(
        CommandError::NotInCopyMode(P0).to_string(),
        "pane %0 is not in copy mode"
    );
}

#[test]
fn entering_again_keeps_the_selection_and_u_pages_up() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.print_lines(0, 100);
    h.run(human(1), enter(P0)).unwrap();
    acts(&mut h, P0, &["begin-selection"]);
    let page_up = Command::EnterCopyMode {
        pane: P0,
        page_up: true,
        exit_at_bottom: false,
    };
    h.run(human(1), page_up).unwrap();
    let copy = h.pane(0).copy.as_ref().unwrap();
    assert!(copy.selection().is_some());
    assert_eq!(copy.position(24).0, 22);
}

#[test]
fn entering_a_scrolled_pane_starts_at_its_offset_and_resets_it() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.print_lines(0, 40);
    h.run(human(1), Command::ScrollPane { pane: P0, lines: 5 })
        .unwrap();
    h.run(human(1), enter(P0)).unwrap();
    let pane = h.pane(0);
    assert_eq!(pane.copy.as_ref().unwrap().position(pane.size.rows).0, 5);
    assert_eq!(pane.screen.scroll_position().0, 0);
}

#[test]
fn exit_at_bottom_leaves_when_scrolling_reaches_the_bottom() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.print_lines(0, 100);
    let enter_e = Command::EnterCopyMode {
        pane: P0,
        page_up: true,
        exit_at_bottom: true,
    };
    h.run(human(1), enter_e).unwrap();
    assert_eq!(
        h.run(human(1), act(P0, "page-down")).ok(),
        Some(Outcome::CopyModeActed {
            buffer: None,
            clipboard: false,
            left: true,
        })
    );
    assert!(h.pane(0).copy.is_none());
}

#[test]
fn resizing_keeps_cursor_selection_and_text() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.state
        .pane_output(P0, numbered("a long line number ", 30).as_bytes());
    h.run(human(1), enter(P0)).unwrap();
    acts(
        &mut h,
        P0,
        &[
            "history-top",
            "begin-selection",
            "cursor-down",
            "end-of-line",
        ],
    );
    let before = h.pane(0).copy.as_ref().unwrap().cursor();
    h.resize(1, Size::new(10, 4)).unwrap();
    assert_eq!(h.pane(0).copy.as_ref().unwrap().cursor(), before);
    shown(&h);
    acts(&mut h, P0, &["copy-selection"]);
    assert_eq!(
        newest(&h).as_deref(),
        Some("a long line number 0\na long line number 1")
    );
}

#[test]
fn alternate_screen_copies_the_screen_alone() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.print_lines(0, 100);
    h.state.pane_output(P0, b"\x1b[?1049hx");
    h.run(human(1), enter(P0)).unwrap();
    let pane = h.pane(0);
    assert_eq!(pane.copy.as_ref().unwrap().position(pane.size.rows), (0, 0));
}

#[test]
fn a_too_large_copy_fails_and_stays_in_copy_mode() {
    let config = config_from("[options]\nhistory-limit = 20000\n");
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    let line = format!("{}\r\n", "x".repeat(79));
    for _ in 0..14 {
        h.state.pane_output(P0, line.repeat(1000).as_bytes());
    }
    h.run(human(1), enter(P0)).unwrap();
    acts(
        &mut h,
        P0,
        &["history-top", "begin-selection", "history-bottom"],
    );
    let result = h.run(human(1), act(P0, "copy-selection-and-cancel"));
    assert!(
        matches!(result, Err(CommandError::Buffer(BufferError::TooLarge(n))) if n > MAX_BUFFER_BYTES),
        "{result:?}"
    );
    assert!(h.pane(0).copy.is_some());
    assert_eq!(h.state.buffers.iter().count(), 0);
}

#[test]
fn killing_a_pane_in_copy_mode_is_clean() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.split(0, Axis::LeftRight, false);
    h.run(human(1), enter(P1)).unwrap();
    assert_eq!(
        h.run(human(1), Command::KillPane { pane: P1 }).ok(),
        Some(Outcome::PaneKilled)
    );
    assert!(matches!(
        h.run(human(1), act(P1, "cancel")),
        Err(CommandError::PaneNotFound(P1))
    ));
}
