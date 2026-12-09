//! Tests of `choose-tree` on a client.

use flummux_protocol::Size;

use crate::command::{Actor, Command, CommandError, CommandKind, Outcome, TreeOptions};
use crate::floating::tests::float;
use crate::floating::tree::Collapsed;
use crate::format::{Format, Scope};
use crate::layout::Rect;
use crate::model::ClientId;
use crate::state::harness::{Harness, INPUT_BACKLOG, agent, denied_kind, human};
use crate::testing::config_from;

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

/// How many of client 1's boxes are trees.
fn trees(h: &Harness) -> usize {
    let floats = h.state.floats_on(ClientId(1));
    floats.iter().filter(|float| float.tree.is_some()).count()
}

/// The text on client 1's message row.
pub(super) fn row_message(h: &Harness) -> Option<String> {
    let message = h.state.clients[&ClientId(1)].message.as_ref();
    message.map(crate::model::Message::text)
}

const TOO_SMALL: &str = "the screen is too small for choose-tree";

#[test]
fn choose_tree_opens_a_full_screen_tree() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    assert!(matches!(choose(&mut h, human(1)), Ok(Outcome::TreeShown)));
    let floats = h.state.floats_on(ClientId(1));
    assert!(floats[0].tree.is_some());
    assert_eq!(floats[0].content.title, "choose-tree");
    let shown = h.state.clients[&ClientId(1)].floats.shown().unwrap();
    let whole = Rect {
        col: 0,
        row: 0,
        cols: 80,
        rows: 24,
    };
    assert_eq!(shown.panel.rect, whole);
    assert!(h.state.clients[&ClientId(1)].floats.shows_tree());
}

#[test]
fn a_second_tree_replaces_the_first() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    choose(&mut h, human(1)).unwrap();
    choose(&mut h, human(1)).unwrap();
    assert_eq!(h.state.floats_on(ClientId(1)).len(), 1);
    assert_eq!(trees(&h), 1);
}

#[test]
fn a_tree_waits_behind_a_box_and_is_never_displaced() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.state.open_float(ClientId(1), float("first", &[], None));
    choose(&mut h, human(1)).unwrap();
    for n in 0..8 {
        h.state
            .open_float(ClientId(1), float(&n.to_string(), &[], None));
    }
    assert_eq!(trees(&h), 1);
    assert!(!h.state.clients[&ClientId(1)].floats.shows_tree());
    choose(&mut h, human(1)).unwrap();
    assert_eq!(trees(&h), 1, "a new tree replaces a waiting one");
}

#[test]
fn too_small_a_screen_closes_the_tree_with_a_message() {
    for size in [Size::new(11, 24), Size::new(80, 2)] {
        let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, size);
        assert!(matches!(choose(&mut h, human(1)), Ok(Outcome::TreeShown)));
        assert_eq!(trees(&h), 0, "{size:?}");
        assert_eq!(row_message(&h).as_deref(), Some(TOO_SMALL), "{size:?}");
    }
    let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, Size::new(12, 3));
    choose(&mut h, human(1)).unwrap();
    assert_eq!(trees(&h), 1, "12x3 is just large enough");
}

#[test]
fn shrinking_under_the_tree_closes_it() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    choose(&mut h, human(1)).unwrap();
    h.resize(1, Size::new(80, 2)).unwrap();
    assert_eq!(trees(&h), 0);
    assert_eq!(row_message(&h).as_deref(), Some(TOO_SMALL));
}

#[test]
fn a_resize_lays_the_tree_out_again_full_screen() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    choose(&mut h, human(1)).unwrap();
    h.resize(1, Size::new(40, 10)).unwrap();
    let shown = h.state.clients[&ClientId(1)].floats.shown().unwrap();
    assert_eq!((shown.panel.rect.cols, shown.panel.rect.rows), (40, 10));
}

#[test]
fn detaching_closes_the_tree() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    choose(&mut h, human(1)).unwrap();
    h.detach(1);
    assert!(h.state.floats_on(ClientId(1)).is_empty());
    assert_eq!(row_message(&h), None);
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
    h.press(1, b"\x02s");
    assert_eq!(trees(&h), 1);
    h.press(1, b"\x02w");
    assert_eq!(trees(&h), 1, "C-b w opens a tree in place of the first");
}

#[test]
fn keys_after_prefix_s_in_one_read_reach_the_tree() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.typed(0);
    h.input(1, b"\x02sj");
    assert_eq!(trees(&h), 1);
    assert!(h.typed(0).is_empty(), "j did not reach the pane");
}
