//! What ends each piece of a client's gesture state: its held button and
//! edge scrolling, its run of clicks, and the selection a drag or a double
//! or triple click's waiting copy is bound to.

use super::{
    DRAG, PRESS, RELEASE, act, back_to_last_window, buffers, click, copying,
    double_clicked_on_world, drag, drag_from_row_10_to, enter, later, mouse, newest, offset,
    respawn_restarted, selecting_hello, two_lines, with_history,
};
use crate::command::{Command, TreeOptions};
use crate::floating::Ending;
use crate::floating::tests::{Y, float};
use crate::floating::tree::Collapsed;
use crate::format::{Format, Scope};
use crate::model::ClientId;
use crate::state::harness::{Harness, P0, human};

/// Opens `choose-tree` on client 1.
fn choose_tree(h: &mut Harness) {
    let format = Format::parse("#{pane_id}", Scope::Pane, "choose-tree").unwrap();
    let cmd = Command::ChooseTree {
        client: ClientId(1),
        options: TreeOptions::new(Collapsed::Nothing, format, None),
    };
    h.run(human(1), cmd).unwrap();
}

/// Client 1 dragging on the top row, which has scrolled its pane up once.
fn scrolling_up() -> Harness {
    let mut h = with_history();
    drag_from_row_10_to(&mut h, 0);
    assert_eq!(offset(&h), 1);
    h
}

/// Opens a tree on client 1 and asserts that its pane scrolls no further.
fn assert_a_tree_ends_the_scroll(h: &mut Harness) {
    let before = offset(h);
    choose_tree(h);
    later(h, 50);
    assert_eq!(offset(h), before, "no step once the tree is up");
    assert_eq!(h.state.next_deadline(), None);
}

#[test]
fn a_tree_taking_the_mouse_ends_the_edge_scroll_and_the_selection() {
    let mut h = scrolling_up();
    assert_a_tree_ends_the_scroll(&mut h);
    mouse(&mut h, RELEASE, 0, 0);
    h.state.end_shown_float(ClientId(1), Ending::Dismissed);
    mouse(&mut h, DRAG, 0, 5);
    mouse(&mut h, RELEASE, 0, 5);
    assert_eq!(buffers(&h), 0, "the gesture ended with the tree");
}

#[test]
fn a_tree_that_opens_under_a_prompt_ends_the_edge_scroll() {
    let mut h = scrolling_up();
    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    later(&mut h, 50);
    assert_eq!(offset(&h), 2, "a prompt leaves the mouse alone");
    assert_a_tree_ends_the_scroll(&mut h);
}

#[test]
fn a_waiting_copy_does_not_touch_a_copy_mode_entered_after_its_own_ended() {
    let mut h = double_clicked_on_world();
    h.run(human(1), act(P0, "cancel")).unwrap();
    h.run(human(1), enter(P0)).unwrap();
    h.run(human(1), act(P0, "begin-selection")).unwrap();
    h.run(human(1), act(P0, "end-of-line")).unwrap();
    later(&mut h, 300);
    assert!(copying(&h, 0), "the new copy mode stays");
    assert_eq!(buffers(&h), 0);
}

#[test]
fn a_selection_does_not_carry_over_into_a_copy_mode_entered_after_its_own_ended() {
    let (mut h, _rx) = selecting_hello();
    h.run(human(1), act(P0, "cancel")).unwrap();
    h.run(human(1), enter(P0)).unwrap();
    let cursor = h.pane(0).copy.as_ref().unwrap().cursor();
    mouse(&mut h, DRAG, 5, 0);
    mouse(&mut h, RELEASE, 5, 0);
    assert!(copying(&h, 0), "the new copy mode stays");
    assert_eq!(h.pane(0).copy.as_ref().unwrap().cursor(), cursor);
    assert_eq!(buffers(&h), 0);
}

#[test]
fn a_waiting_copy_does_not_copy_a_selection_that_replaced_its_own() {
    let mut h = double_clicked_on_world();
    h.run(human(1), act(P0, "begin-selection")).unwrap();
    h.run(human(1), act(P0, "start-of-line")).unwrap();
    later(&mut h, 300);
    assert!(copying(&h, 0), "the replacing selection's copy mode stays");
    assert_eq!(buffers(&h), 0);
}

#[test]
fn a_drag_does_not_copy_a_selection_that_replaced_its_own() {
    let (mut h, _rx) = selecting_hello();
    h.run(human(1), act(P0, "begin-selection")).unwrap();
    mouse(&mut h, DRAG, 5, 0);
    mouse(&mut h, RELEASE, 5, 0);
    assert!(copying(&h, 0), "the replacing selection's copy mode stays");
    assert_eq!(buffers(&h), 0);
}

#[test]
fn a_press_soon_after_a_drag_starts_a_new_drag() {
    let mut h = two_lines();
    drag(&mut h, (0, 0), &[(3, 0)]);
    assert_eq!(newest(&h).as_deref(), Some("hel"));
    drag(&mut h, (0, 1), &[(3, 1)]);
    assert_eq!(newest(&h).as_deref(), Some("sec"));
}

#[test]
fn a_respawn_forgets_the_clicks_in_its_pane() {
    let mut h = two_lines();
    click(&mut h, 7, 0);
    respawn_restarted(&mut h, P0);
    mouse(&mut h, PRESS, 7, 0);
    assert!(!copying(&h, 0), "a single click on the new program");
}

#[test]
fn a_detach_forgets_the_clicks() {
    let mut h = two_lines();
    click(&mut h, 7, 0);
    h.detach(1);
    h.attach(1, None).unwrap();
    mouse(&mut h, PRESS, 7, 0);
    assert!(!copying(&h, 0), "a single click after attaching again");
}

#[test]
fn a_drag_whose_pane_was_hidden_and_shown_again_copies_nothing() {
    let (mut h, _rx) = selecting_hello();
    h.new_window(0, true);
    back_to_last_window(&mut h);
    mouse(&mut h, RELEASE, 5, 0);
    assert_eq!(buffers(&h), 0);
    assert!(copying(&h, 0), "the release ended nothing");
}

#[test]
fn a_command_that_leaves_the_pane_on_show_keeps_the_drag() {
    let (mut h, _rx) = selecting_hello();
    h.human_selects(1);
    mouse(&mut h, DRAG, 5, 0);
    mouse(&mut h, RELEASE, 5, 0);
    assert_eq!(newest(&h).as_deref(), Some("hello"));
}
