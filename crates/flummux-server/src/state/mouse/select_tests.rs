//! Mouse gestures that select: who a gesture belongs to, drags that select
//! in copy mode and the copies they make.

use super::super::harness::{Command, Harness, P1, PaneId, human, side_by_side};
use crate::keys::{Button, Mods, MouseEvent, MouseKind};
use crate::model::ClientId;

const PRESS: MouseKind = MouseKind::Press(Button::Left);
const RELEASE: MouseKind = MouseKind::Release(Button::Left);
const DRAG: MouseKind = MouseKind::Drag(Button::Left);

/// What was typed when nothing was.
fn nothing() -> Vec<Vec<u8>> {
    Vec::new()
}

/// A mouse event of `kind` at `col`, `row` with no modifiers.
fn at(kind: MouseKind, col: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        col,
        row,
        mods: Mods::default(),
    }
}

/// Client 1's mouse event of `kind` at `col`, `row`.
fn mouse(h: &mut Harness, kind: MouseKind, col: u16, row: u16) {
    h.state.mouse(ClientId(1), at(kind, col, row));
}

/// `copy-mode` on `pane`.
fn enter(pane: PaneId) -> Command {
    Command::EnterCopyMode {
        pane,
        page_up: false,
        exit_at_bottom: false,
    }
}

#[test]
fn a_program_that_heard_the_press_hears_the_release_after_copy_mode_begins() {
    let (mut h, _rx) = side_by_side();
    h.state.pane_output(P1, b"\x1b[?1002h\x1b[?1006h");
    mouse(&mut h, PRESS, 50, 5);
    assert_eq!(h.typed(1), [b"\x1b[<0;10;6M".to_vec()]);
    h.run(human(1), enter(P1)).unwrap();
    mouse(&mut h, DRAG, 51, 5);
    assert_eq!(h.typed(1), nothing(), "no drag reaches a pane in copy mode");
    mouse(&mut h, RELEASE, 51, 5);
    assert_eq!(h.typed(1), [b"\x1b[<0;11;6m".to_vec()]);
}
