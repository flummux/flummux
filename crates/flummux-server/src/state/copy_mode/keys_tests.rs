//! Copy mode driven by keys, read as the event loop reads them.

use flummux_protocol::Size;

use super::super::harness::{Command, Harness, INPUT_BACKLOG, P0, P1, human};
use super::tests::{enter, newest};
use crate::command::Axis;
use crate::testing::config_from;

/// Client 1 viewing `%0` under `config`'s text.
fn viewing(config: &str) -> Harness {
    let config = config_from(config);
    Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24)).0
}

/// The config text that sets `mode-keys = "vi"`.
const VI: &str = "[options]\nmode-keys = \"vi\"\n";

/// Client 1 viewing `%0` with `mode-keys = "vi"`.
fn vi() -> Harness {
    viewing(VI)
}

/// The line of `%0`'s copy-mode cursor.
fn cursor_line(h: &Harness) -> usize {
    h.pane(0).copy.as_ref().unwrap().cursor().line
}

/// Client 1 viewing `%0` under `config`'s text after 10 lines of output,
/// put in copy mode with `prefix [`, and the line its cursor entered on.
fn entered_by_keys(config: &str) -> (Harness, usize) {
    let mut h = viewing(config);
    h.print_lines(0, 10);
    h.input(1, b"\x02[");
    let entered = cursor_line(&h);
    (h, entered)
}

/// Everything typed into `%pane` since the last look, as one text.
fn typed_text(h: &Harness, pane: u32) -> String {
    String::from_utf8(h.typed(pane).concat()).unwrap()
}

#[test]
fn prefix_bracket_enters_and_q_leaves() {
    let mut h = vi();
    h.input(1, b"\x02[");
    assert!(h.pane(0).copy.is_some());
    h.input(1, b"q");
    assert!(h.pane(0).copy.is_none());
}

#[test]
fn emacs_is_the_default_table() {
    let (mut h, entered) = entered_by_keys("");
    h.input(1, b"k");
    assert_eq!(cursor_line(&h), entered, "k is not an emacs key");
    h.input(1, b"\x10");
    assert_eq!(cursor_line(&h), entered - 1, "C-p moves up");
}

#[test]
fn a_chord_in_one_read_is_read_by_copy_mode() {
    let mut h = vi();
    h.print_lines(0, 10);
    h.typed(0);
    h.input(1, b"\x02[kk");
    assert_eq!(cursor_line(&h), 8);
    assert_eq!(h.typed(0), [] as [Vec<u8>; 0]);
}

#[test]
fn keys_after_a_cancel_in_the_same_read_reach_the_program() {
    let mut h = vi();
    h.typed(0);
    h.input(1, b"\x02[qx");
    assert!(h.pane(0).copy.is_none());
    assert_eq!(h.typed(0), [b"x".to_vec()]);
}

#[test]
fn unbound_keys_are_dropped_and_a_paste_reaches_the_program() {
    let mut h = vi();
    h.typed(0);
    h.input(1, b"\x02[z");
    assert_eq!(h.typed(0), [] as [Vec<u8>; 0]);
    assert!(h.pane(0).copy.is_some());
    h.input(1, b"\x1b[200~hi\x1b[201~");
    assert!(typed_text(&h, 0).contains("hi"));
    assert!(h.pane(0).copy.is_some());
    h.input(1, b"\x02c");
    assert_eq!(h.session(0).windows.len(), 2, "prefix c opened a window");
}

#[test]
fn copying_with_keys_fills_the_buffer_prefix_bracket_pastes() {
    let mut h = vi();
    h.state.pane_output(P0, b"hello world");
    for keys in [&b"\x02["[..], b"0", b" ", b"$", b"\r"] {
        h.input(1, keys);
    }
    assert_eq!(newest(&h).as_deref(), Some("hello world"));
    assert!(h.pane(0).copy.is_none());
    h.typed(0);
    h.input(1, b"\x02]");
    assert!(typed_text(&h, 0).contains("hello world"));
}

#[test]
fn user_keys_overlay_the_vi_table() {
    let mut h = viewing(
        "[options]\nmode-keys = \"vi\"\n[key-tables.copy-mode-vi]\ny = \"send-keys -X copy-selection-and-cancel\"\n",
    );
    h.state.pane_output(P0, b"yanked");
    h.input(1, b"\x02[0 $y");
    assert_eq!(newest(&h).as_deref(), Some("yanked"));
    assert!(h.pane(0).copy.is_none());
}

#[test]
fn keys_follow_focus_out_of_copy_mode() {
    let mut h = viewing("");
    h.split(0, Axis::LeftRight, true);
    h.run(human(1), enter(P0)).unwrap();
    h.typed(1);
    h.input(1, b"x");
    assert_eq!(
        h.typed(1),
        [b"x".to_vec()],
        "%1 is focused, not in copy mode"
    );
    h.human_selects(0);
    h.typed(0);
    h.input(1, b"x");
    assert_eq!(h.typed(0), [] as [Vec<u8>; 0], "%0 is in copy mode");
    h.run(human(1), Command::KillPane { pane: P0 }).unwrap();
    h.input(1, b"x");
    assert_eq!(h.typed(1), [b"x".to_vec()], "keys reach %1 through root");
    assert_eq!(h.focus_of(1).0, P1);
}

#[test]
fn page_up_action_enters_and_pages() {
    let mut h = viewing("");
    h.print_lines(0, 40);
    h.input(1, b"\x02\x1b[5~");
    let pane = h.pane(0);
    assert!(pane.copy.as_ref().unwrap().position(pane.size.rows).0 > 0);
}

#[test]
fn a_reload_keeps_copy_mode_and_changes_its_keys_at_the_next_key() {
    let (mut h, entered) = entered_by_keys("");
    h.state.apply_config(config_from(VI));
    assert!(h.pane(0).copy.is_some(), "still in copy mode");
    h.input(1, b"k");
    assert_eq!(cursor_line(&h), entered - 1, "k is a vi key now");
}

#[test]
fn detaching_keeps_copy_mode_for_the_next_attach() {
    let (mut h, entered) = entered_by_keys(VI);
    h.detach(1);
    assert!(h.pane(0).copy.is_some(), "kept while nobody looks");
    h.attach(1, None).unwrap();
    h.typed(0);
    h.input(1, b"k");
    assert_eq!(cursor_line(&h), entered - 1);
    assert_eq!(h.typed(0), [] as [Vec<u8>; 0]);
}

/// Whether client 1 shows a `choose-tree` tree.
fn shows_tree(h: &Harness) -> bool {
    h.state.clients[&crate::model::ClientId(1)]
        .floats
        .shows_tree()
}

#[test]
fn a_tree_over_a_pane_in_copy_mode_takes_its_keys() {
    let (mut h, entered) = entered_by_keys(VI);
    h.input(1, b"\x02sk");
    assert!(shows_tree(&h), "the prefix wins over copy mode's keys");
    assert_eq!(cursor_line(&h), entered, "k went to the tree");
    h.input(1, b"q");
    assert!(!shows_tree(&h));
    assert!(h.pane(0).copy.is_some(), "q closed the tree, not copy mode");
    h.input(1, b"k");
    assert_eq!(cursor_line(&h), entered - 1);
}

#[test]
fn copy_mode_entered_under_a_tree_takes_keys_once_the_tree_closes() {
    let mut h = vi();
    h.print_lines(0, 10);
    h.input(1, b"\x02s\x02[");
    assert!(shows_tree(&h));
    let entered = cursor_line(&h);
    h.typed(0);
    h.input(1, b"kx");
    assert_eq!(cursor_line(&h), entered, "the tree takes the keys");
    assert_eq!(h.typed(0), [] as [Vec<u8>; 0]);
    h.input(1, b"q");
    h.input(1, b"k");
    assert_eq!(cursor_line(&h), entered - 1, "copy mode's k");
}

#[test]
fn choosing_a_pane_in_copy_mode_hands_the_keys_to_copy_mode() {
    let config = config_from(&format!("{VI}[bindings]\nt = \"choose-tree\"\n"));
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    h.split(0, Axis::LeftRight, false);
    h.print_lines(1, 10);
    h.run(human(1), enter(P1)).unwrap();
    let entered = h.pane(1).copy.as_ref().unwrap().cursor().line;
    h.input(1, b"\x02t");
    h.state.render_dirty();
    h.typed(0);
    h.input(1, b"j\rk");
    assert!(!shows_tree(&h));
    assert_eq!(h.focus_of(1).0, P1, "j moved from %0 to %1");
    let cursor = h.pane(1).copy.as_ref().unwrap().cursor().line;
    assert_eq!(
        cursor,
        entered - 1,
        "%1's copy mode reads the key after the choice in its read"
    );
    h.input(1, b"k");
    let cursor = h.pane(1).copy.as_ref().unwrap().cursor().line;
    assert_eq!(cursor, entered - 2, "and the next read's");
    assert_eq!(h.typed(0), [] as [Vec<u8>; 0]);
}
