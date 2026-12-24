//! Tests of `choose-tree` on a client.

use std::time::Duration;

use flummux_protocol::Size;

use crate::command::{Actor, Axis, Command, CommandError, CommandKind, Outcome, TreeOptions};
use crate::floating::tests::{Y, float, line_box};
use crate::floating::tree::Collapsed;
use crate::floating::tree::preview::Preview;
use crate::floating::{ANSWER_GUARD, Body, Renaming};
use crate::format::{Format, Scope};
use crate::layout::Rect;
use crate::model::{ClientId, PaneId, WindowId};
use crate::outbox::OutboxReceiver;
use crate::settings::ServerConfig;
use crate::state::harness::{Harness, INPUT_BACKLOG, agent, denied_kind, human};
use crate::testing::{config_from, test_config};

/// The options of a tree with nothing folded, a plain line format and no
/// template.
pub(super) fn options(collapsed: Collapsed) -> TreeOptions {
    let format = Format::parse("#{pane_id}", Scope::Pane, "choose-tree").unwrap();
    TreeOptions::new(collapsed, format, None)
}

/// Opens a tree with nothing folded on client 1 as `actor`.
pub(super) fn choose(h: &mut Harness, actor: Actor) -> Result<Outcome, CommandError> {
    let cmd = Command::ChooseTree {
        client: ClientId(1),
        options: options(Collapsed::Nothing),
    };
    h.run(actor, cmd)
}

mod choice;
pub(super) mod mouse;
mod pause;

/// Client 1 viewing a session, under a tree it opened.
fn tree_on_one_pane() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
    choose(&mut h, human(1)).unwrap();
    (h, rx)
}

/// How many of client 1's boxes are trees.
fn trees(h: &Harness) -> usize {
    let floats = h.state.floats_on(ClientId(1));
    floats.iter().filter(|float| float.tree().is_some()).count()
}

const TOO_SMALL: &str = "the screen is too small for choose-tree";
const QUEUE_FULL: &str = "too many boxes are waiting for choose-tree";

#[test]
fn choose_tree_opens_a_full_screen_tree() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    assert!(matches!(choose(&mut h, human(1)), Ok(Outcome::TreeShown)));
    let floats = h.state.floats_on(ClientId(1));
    assert!(floats[0].tree().is_some());
    assert_eq!(floats[0].content().title, "choose-tree");
    let shown = h.state.clients[&ClientId(1)].boxes.shown().unwrap();
    let whole = Rect {
        col: 0,
        row: 0,
        cols: 80,
        rows: 24,
    };
    assert_eq!(shown.panel.rect, whole);
    assert!(h.state.clients[&ClientId(1)].boxes.shows_tree());
}

#[test]
fn prefix_s_shows_the_preview() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.input(1, b"\x02s");
    let shown = h.state.clients[&ClientId(1)].boxes.shown_tree().unwrap();
    let tree = shown.float.tree().unwrap();
    assert_eq!(tree.options.preview(), Preview::Normal);
    let split = tree.view.split(3, shown.panel.body_size());
    assert!(split.preview.is_some());
}

#[test]
fn a_second_tree_replaces_the_first() {
    let (mut h, _rx) = tree_on_one_pane();
    choose(&mut h, human(1)).unwrap();
    assert_eq!(h.state.floats_on(ClientId(1)).len(), 1);
    assert_eq!(trees(&h), 1);
}

#[test]
fn a_tree_shows_under_a_prompt_and_is_never_displaced() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.state.open_float(ClientId(1), float("first", &[Y], None));
    choose(&mut h, human(1)).unwrap();
    for n in 0..8 {
        h.state
            .open_float(ClientId(1), float(&n.to_string(), &[Y], None));
    }
    assert_eq!(trees(&h), 1);
    let boxes = &h.state.clients[&ClientId(1)].boxes;
    assert!(boxes.shows_tree());
    assert_eq!(boxes.shown().unwrap().float.content().body, "first");
    choose(&mut h, human(1)).unwrap();
    assert_eq!(trees(&h), 1, "a new tree replaces the one under the prompt");
}

#[test]
fn a_tree_refused_by_a_full_queue_says_so() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.fill_with_asking_boxes(1);
    choose(&mut h, human(1)).unwrap();
    assert_eq!(trees(&h), 0);
    assert_eq!(h.shown(1).as_deref(), Some(QUEUE_FULL));
}

#[test]
fn too_small_a_screen_closes_the_tree_with_a_message() {
    for size in [Size::new(11, 24), Size::new(80, 2)] {
        let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, size);
        assert!(matches!(choose(&mut h, human(1)), Ok(Outcome::TreeShown)));
        assert_eq!(trees(&h), 0, "{size:?}");
        assert_eq!(h.shown(1).as_deref(), Some(TOO_SMALL), "{size:?}");
    }
    let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, Size::new(12, 3));
    choose(&mut h, human(1)).unwrap();
    assert_eq!(trees(&h), 1, "12x3 is just large enough");
}

#[test]
fn the_bar_s_row_counts_against_the_tree_s_smallest_screen() {
    let bar_on = || config_from("[options]\nstatus = \"on\"\n");
    let (mut h, _rx) = Harness::viewing_configured(bar_on(), INPUT_BACKLOG, Size::new(12, 3));
    choose(&mut h, human(1)).unwrap();
    assert_eq!(trees(&h), 0, "the bar leaves 12x2");
    assert_eq!(h.shown(1).as_deref(), Some(TOO_SMALL));
    let (mut h, _rx) = Harness::viewing_configured(bar_on(), INPUT_BACKLOG, Size::new(12, 4));
    choose(&mut h, human(1)).unwrap();
    assert_eq!(trees(&h), 1, "the bar leaves 12x3");
}

/// Where client 1's tree is laid out.
fn tree_rect(h: &Harness) -> Rect {
    h.state.clients[&ClientId(1)]
        .boxes
        .shown()
        .unwrap()
        .panel
        .rect
}

#[test]
fn a_reload_that_moves_the_bar_lays_the_tree_out_again_in_the_rows_it_leaves() {
    let (mut h, _rx) = tree_on_one_pane();
    let rows = |row, rows| Rect {
        col: 0,
        row,
        cols: 80,
        rows,
    };
    assert_eq!(tree_rect(&h), rows(0, 24));
    h.state
        .apply_config(config_from("[options]\nstatus-position = \"top\"\n"));
    assert_eq!(tree_rect(&h), rows(1, 23));
    h.state
        .apply_config(config_from("[options]\nstatus-position = \"bottom\"\n"));
    assert_eq!(tree_rect(&h), rows(0, 23));
    h.state
        .apply_config(config_from("[options]\nstatus = \"off\"\n"));
    assert_eq!(tree_rect(&h), rows(0, 24));
}

#[test]
fn shrinking_under_the_tree_closes_it() {
    let (mut h, _rx) = tree_on_one_pane();
    h.resize(1, Size::new(80, 2)).unwrap();
    assert_eq!(trees(&h), 0);
    assert_eq!(h.shown(1).as_deref(), Some(TOO_SMALL));
}

#[test]
fn a_resize_lays_the_tree_out_again_full_screen() {
    let (mut h, _rx) = tree_on_one_pane();
    h.resize(1, Size::new(40, 10)).unwrap();
    let shown = h.state.clients[&ClientId(1)].boxes.shown().unwrap();
    assert_eq!((shown.panel.rect.cols, shown.panel.rect.rows), (40, 10));
}

#[test]
fn detaching_closes_the_tree() {
    let (mut h, _rx) = tree_on_one_pane();
    h.detach(1);
    assert_eq!(h.state.floats_on(ClientId(1)).len(), 0);
    assert_eq!(h.shown(1), None);
}

#[test]
fn an_unattached_client_cannot_open_a_tree() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    let cmd = |client| Command::ChooseTree {
        client: ClientId(client),
        options: options(Collapsed::Nothing),
    };
    assert!(matches!(
        h.run(human(9), cmd(9)),
        Err(CommandError::ClientNotFound(ClientId(9)))
    ));
    let _rx2 = h.client(2, 80, 24);
    assert!(matches!(
        h.run(human(2), cmd(2)),
        Err(CommandError::ClientNotFound(ClientId(2)))
    ));
}

#[test]
fn agent_choose_tree_denied_by_default() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    assert_eq!(
        denied_kind(&choose(&mut h, agent(7))),
        Some(CommandKind::DisplayMessage)
    );
    assert_eq!(trees(&h), 0);
}

#[test]
fn agent_choose_tree_allowed_when_listed() {
    let config = config_from("[agents]\nallow = [\"client.message\"]\n");
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    assert!(matches!(choose(&mut h, agent(7)), Ok(Outcome::TreeShown)));
    assert_eq!(trees(&h), 1);
}

#[test]
fn prefix_s_opens_a_tree() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.input(1, b"\x02s");
    assert_eq!(trees(&h), 1);
    h.input(1, b"\x02w");
    assert_eq!(trees(&h), 1, "C-b w opens a tree in place of the first");
}

#[test]
fn keys_after_prefix_s_in_one_read_reach_the_tree() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.create(Some("b"));
    h.typed(0);
    h.input(1, b"\x02sj");
    assert_eq!(trees(&h), 1);
    assert!(h.typed(0).is_empty(), "j did not reach the pane");
    assert_eq!(selected(&mut h), 1, "j moved the new tree from a to b");
}

/// Client 1 viewing `a`: `@0` split into `%0` and `%1`, and `@1` with
/// `%2`, under a tree with nothing folded, drawn once, so its selection is
/// on `%0`, line 2 of 6.
fn under_a_tree(config: ServerConfig) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    h.split(0, Axis::LeftRight, false);
    h.new_window(0, false);
    choose(&mut h, human(1)).unwrap();
    assert_eq!(selected(&mut h), 2);
    (h, rx)
}

/// The line client 1's tree has its selection on, once drawn, whatever is
/// over it.
fn selected(h: &mut Harness) -> usize {
    h.state.render_dirty();
    let shown = h.state.clients[&ClientId(1)].boxes.shown_tree().unwrap();
    shown.float.tree().unwrap().view.selected_at()
}

/// The window client 1 is looking at.
fn active_window(h: &Harness) -> WindowId {
    h.state.focus(ClientId(1)).unwrap().window
}

#[test]
fn arrow_and_vi_keys_move_the_selection() {
    let (mut h, _rx) = under_a_tree(test_config());
    h.input(1, b"j");
    assert_eq!(selected(&mut h), 3);
    h.input(1, b"\x1b[A");
    assert_eq!(selected(&mut h), 2);
    h.input(1, b"\x0e");
    assert_eq!(selected(&mut h), 3, "C-n");
}

#[test]
fn a_held_arrow_moves_twice() {
    let (mut h, _rx) = under_a_tree(test_config());
    h.input(1, b"\x1b[B\x1b[B");
    assert_eq!(selected(&mut h), 4);
}

#[test]
fn keys_under_the_tree_never_reach_the_pane() {
    let (mut h, _rx) = under_a_tree(test_config());
    h.typed(0);
    h.input(1, b"jkx\x1b[C");
    assert!(h.typed(0).is_empty(), "{:?}", h.typed(0));
    assert_eq!(trees(&h), 1);
}

#[test]
fn root_bindings_do_not_run_under_the_tree() {
    let config = config_from("[root-bindings]\n\"M-x\" = \"next-window\"\n");
    let (mut h, _rx) = under_a_tree(config);
    h.input(1, b"\x1bx");
    assert_eq!(active_window(&h), WindowId(0));
    assert_eq!(trees(&h), 1);
}

/// Asserts that `C-b c` opens a window from under the tree on client 1's
/// screen.
fn assert_a_chord_runs(h: &mut Harness) {
    h.input(1, b"\x02c");
    assert_eq!(active_window(h), WindowId(2), "C-b c opened a window");
    assert_eq!(trees(h), 1);
}

#[test]
fn the_prefix_still_works_under_the_tree() {
    let (mut h, _rx) = under_a_tree(test_config());
    assert_a_chord_runs(&mut h);
}

#[test]
fn a_chord_under_a_tree_runs_with_pane_numbers_up() {
    let (mut h, _rx) = under_a_tree(test_config());
    h.input(1, b"\x02q");
    assert!(h.state.clients[&ClientId(1)].picker.is_some());
    assert_a_chord_runs(&mut h);
}

#[test]
fn a_confirmation_shows_over_a_tree_and_the_tree_keeps_its_selection() {
    let (mut h, _rx) = under_a_tree(test_config());
    h.input(1, b"j");
    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    h.clock.advance(ANSWER_GUARD);
    let drawn = (0..24).any(|row| h.frame_row(1, row).contains("ok?"));
    assert!(drawn, "over the tree");
    h.input(1, b"j");
    assert_eq!(h.state.floats_on(ClientId(1)).len(), 2, "both are up");
    h.input(1, b"y");
    assert_eq!(h.state.floats_on(ClientId(1)).len(), 1, "y answered");
    h.input(1, b"j");
    assert_eq!(selected(&mut h), 3, "the tree pauses");
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"j");
    assert_eq!(selected(&mut h), 4, "the tree has the keys again");
}

#[test]
fn q_escape_and_c_g_close_the_tree() {
    for read in [&b"q"[..], b"\x07", b"\x1b"] {
        let (mut h, _rx) = under_a_tree(test_config());
        h.input(1, read);
        h.clock.advance(Duration::from_secs(1));
        h.state.act_on_due_keys();
        assert_eq!(trees(&h), 0, "{read:?}");
        assert!(h.typed(0).iter().all(Vec::is_empty), "{read:?}");
    }
}

#[test]
fn a_paste_under_the_tree_is_swallowed_whole() {
    let (mut h, _rx) = under_a_tree(test_config());
    h.typed(0);
    h.input(1, b"\x1b[200~j\r\x1b[201~");
    assert_eq!(trees(&h), 1);
    assert_eq!(selected(&mut h), 2);
    assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
    h.input(1, b"j\x1b[200~x\x1b[201~");
    assert_eq!(selected(&mut h), 2, "a key in a read that held a paste");
}

/// Asserts that a click beside pane 0 goes nowhere.
fn assert_click_swallowed(h: &mut Harness) {
    h.input(1, b"\x1b[<0;70;5M\x1b[<0;70;5m");
    assert_eq!(h.state.focus(ClientId(1)).unwrap().pane, PaneId(0));
    assert_eq!(trees(h), 1);
    assert_eq!(h.typed(1), Vec::<Vec<u8>>::new());
}

#[test]
fn mouse_under_the_tree_is_swallowed() {
    let (mut h, _rx) = under_a_tree(config_from("[options]\nmouse = true\n"));
    assert_click_swallowed(&mut h);
    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    assert_click_swallowed(&mut h);
}

#[test]
fn focus_reports_pass_through_the_tree() {
    let (mut h, _rx) = under_a_tree(config_from("[options]\nfocus-events = true\n"));
    h.input(1, b"\x1b[O");
    assert!(!h.state.clients[&ClientId(1)].host_focused);
    assert_eq!(trees(&h), 1);
    h.input(1, b"\x1b[I");
    assert!(h.state.clients[&ClientId(1)].host_focused);
    assert_eq!(trees(&h), 1);
    assert_eq!(selected(&mut h), 2);
}

#[test]
fn keys_after_enter_in_one_read_reach_the_pane_chosen() {
    let (mut h, _rx) = under_a_tree(test_config());
    h.typed(0);
    h.input(1, b"\rjj");
    assert_eq!(trees(&h), 0);
    assert_eq!(h.typed(0).concat(), b"jj");
}

#[test]
fn keys_after_q_in_one_read_run_their_bindings() {
    for (read, active) in [(&b"q\x1bx"[..], WindowId(1)), (b"q\x02c", WindowId(2))] {
        let config = config_from("[root-bindings]\n\"M-x\" = \"next-window\"\n");
        let (mut h, _rx) = under_a_tree(config);
        h.typed(0);
        h.input(1, read);
        assert_eq!(trees(&h), 0, "{read:?}");
        assert_eq!(active_window(&h), active, "{read:?}");
        assert!(h.typed(0).is_empty(), "{read:?}: {:?}", h.typed(0));
    }
}

#[test]
fn a_chord_after_the_enter_that_ends_a_prompt_passes_the_tree_it_uncovers() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.state
        .open_rename_prompt(ClientId(1), Renaming::Window(WindowId(0)))
        .unwrap();
    choose(&mut h, human(1)).unwrap();
    h.input(1, b"\r\x02c");
    assert_eq!(trees(&h), 1, "the tree shows once the prompt ends");
    assert_eq!(active_window(&h), WindowId(1), "C-b c ran");
}

/// The text of the prompt on client 1's screen, if the box it shows is one.
fn prompt_text(h: &Harness) -> Option<String> {
    let shown = h.state.clients[&ClientId(1)].boxes.shown()?;
    match &shown.float.body {
        Body::Line { entry, .. } => Some(entry.text().to_owned()),
        _ => None,
    }
}

/// Client 1 under a prompt that starts as `first`, with a prompt to rename
/// `@0` waiting behind it.
fn prompt_behind_another() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
    h.state.open_float(ClientId(1), line_box("first"));
    h.state
        .open_rename_prompt(ClientId(1), Renaming::Window(WindowId(0)))
        .unwrap();
    assert_eq!(prompt_text(&h).as_deref(), Some("first"), "the other waits");
    (h, rx)
}

/// Asserts that client 1 shows the prompt to rename `@0`, which nothing was
/// typed into.
fn assert_prompt_untouched(h: &Harness, read: &[u8]) {
    let text = prompt_text(h).unwrap_or_else(|| panic!("no prompt after {read:?}"));
    assert!(!text.contains('z'), "{read:?} typed {text:?}");
}

#[test]
fn keys_after_the_key_that_ends_a_prompt_reach_the_prompt_it_uncovers() {
    for read in [&b"\x07zz\r"[..], b"\rzz\r"] {
        let (mut h, _rx) = prompt_behind_another();
        h.input(1, read);
        assert_eq!(prompt_text(&h), None, "{read:?}");
        assert_eq!(h.window_of(0).name, "shzz", "{read:?}");
    }
}

#[test]
fn a_prefix_typed_into_the_prompt_another_uncovers_waits_for_its_key() {
    let (mut h, _rx) = prompt_behind_another();
    h.input(1, b"\x07\x02w\x02");
    assert_eq!(trees(&h), 0, "C-b w opened no tree");
    assert_prompt_untouched(&h, b"\x07\x02w\x02");
    h.input(1, b"\r");
    assert_prompt_untouched(&h, b"\r");
    h.input(1, b"\r");
    assert_eq!(prompt_text(&h), None, "Enter alone ended the prompt");
}

/// Client 1 of [`under_a_tree`] with a prompt to rename `@0` over the
/// tree.
fn prompt_over_a_tree() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = under_a_tree(test_config());
    h.state
        .open_rename_prompt(ClientId(1), Renaming::Window(WindowId(0)))
        .unwrap();
    assert_eq!(prompt_text(&h).as_deref(), Some("sh"));
    (h, rx)
}

#[test]
fn keys_after_the_key_that_ends_a_prompt_do_nothing_to_the_tree_it_uncovers() {
    let (mut h, _rx) = prompt_over_a_tree();
    h.input(1, b"j\rj");
    assert_eq!(prompt_text(&h), None);
    assert_eq!(h.window_of(0).name, "shj");
    assert_eq!(selected(&mut h), 2, "neither j moved the selection");
}

#[test]
fn a_resize_too_small_for_a_tree_leaves_the_prompt_over_it() {
    let (mut h, _rx) = prompt_over_a_tree();
    h.resize(1, Size::new(11, 24)).unwrap();
    assert_eq!(trees(&h), 0);
    assert_eq!(prompt_text(&h).as_deref(), Some("sh"));
}
