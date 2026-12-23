//! Tests of `choose-tree`'s tree model.

use flummux_config::BorderLines;

use super::*;

fn key(name: &str) -> Key {
    name.parse().unwrap()
}

fn s(n: u32) -> Item {
    Item::Session(SessionId(n))
}

fn w(n: u32) -> Item {
    Item::Window(WindowId(n))
}

fn p(n: u32) -> Item {
    Item::Pane(PaneId(n))
}

/// `$0` with `@0` (`%0`, `%1`) and `@1` (`%2`), and `$1` with `@2` (`%3`).
fn fixture() -> Vec<Node> {
    nodes(&[
        (s(0), None),
        (w(0), Some(s(0))),
        (p(0), Some(w(0))),
        (p(1), Some(w(0))),
        (w(1), Some(s(0))),
        (p(2), Some(w(1))),
        (s(1), None),
        (w(2), Some(s(1))),
        (p(3), Some(w(2))),
    ])
}

/// One session with `windows` windows of one pane each.
fn wide(windows: u32) -> Vec<Node> {
    let mut items = vec![(s(0), None)];
    for n in 0..windows {
        items.push((w(n), Some(s(0))));
        items.push((p(n), Some(w(n))));
    }
    nodes(&items)
}

fn items(lines: &[Line]) -> Vec<Item> {
    lines.iter().map(|line| line.node.item).collect()
}

fn selected(view: &TreeView, nodes: &[Node]) -> Item {
    view.lines(nodes)[view.selected_at()].node.item
}

fn node(nodes: &[Node], item: Item) -> Node {
    *nodes.iter().find(|node| node.item == item).unwrap()
}

/// The items on the lines of the fixture under `collapsed`.
fn shown(collapsed: Collapsed) -> Vec<Item> {
    let nodes = fixture();
    items(&TreeView::new(collapsed, p(1)).lines(&nodes))
}

/// The fixture and a view of it on 20 rows that folds by `collapsed` and
/// has settled on `selected`.
fn opened(collapsed: Collapsed, selected: Item) -> (Vec<Node>, TreeView) {
    let nodes = fixture();
    let mut view = TreeView::new(collapsed, selected);
    view.settle(&nodes, 20);
    (nodes, view)
}

#[test]
fn nodes_mark_last_siblings_and_children() {
    let nodes = fixture();
    let last: Vec<Item> = nodes.iter().filter(|n| n.last).map(|n| n.item).collect();
    assert_eq!(last, [p(1), w(1), p(2), s(1), w(2), p(3)]);
    let parents: Vec<Item> = nodes
        .iter()
        .filter(|n| n.children)
        .map(|n| n.item)
        .collect();
    assert_eq!(parents, [s(0), w(0), w(1), s(1), w(2)]);
    assert_eq!(node(&nodes, p(2)).parent, Some(w(1)));
}

#[test]
fn ids_are_targets_and_kinds_are_depths() {
    assert_eq!(s(3).target(), "$3");
    assert_eq!(w(4).target(), "@4");
    assert_eq!(p(5).target(), "%5");
    assert_eq!((s(0).depth(), w(0).depth(), p(0).depth()), (0, 1, 2));
}

#[test]
fn nothing_collapsed_shows_everything() {
    assert_eq!(shown(Collapsed::Nothing).len(), 9);
}

#[test]
fn sessions_collapsed_shows_only_sessions() {
    assert_eq!(shown(Collapsed::Sessions), [s(0), s(1)]);
}

#[test]
fn windows_collapsed_shows_sessions_and_windows() {
    assert_eq!(shown(Collapsed::Windows), [s(0), w(0), w(1), s(1), w(2)]);
}

#[test]
fn hidden_selection_settles_on_its_visible_ancestor() {
    let nodes = fixture();
    let mut view = TreeView::new(Collapsed::Sessions, p(1));
    let lines = view.settle(&nodes, 10);
    assert_eq!(lines[view.selected_at()].node.item, s(0));
    let mut view = TreeView::new(Collapsed::Windows, p(3));
    let lines = view.settle(&nodes, 10);
    assert_eq!(lines[view.selected_at()].node.item, w(2));
}

#[test]
fn down_and_up_wrap() {
    let (nodes, mut view) = opened(Collapsed::Nothing, p(3));
    assert_eq!(view.press(key("Down"), &nodes, 20), Press::Redraw);
    assert_eq!(view.selected_at(), 0);
    assert_eq!(view.press(key("k"), &nodes, 20), Press::Redraw);
    assert_eq!(selected(&view, &nodes), p(3));
    for name in ["j", "C-n"] {
        view.press(key(name), &nodes, 20);
    }
    assert_eq!(view.selected_at(), 1);
    for name in ["Up", "C-p"] {
        view.press(key(name), &nodes, 20);
    }
    assert_eq!(selected(&view, &nodes), p(3));
}

#[test]
fn left_folds_then_moves_to_parent() {
    let (nodes, mut view) = opened(Collapsed::Nothing, w(0));
    assert_eq!(view.press(key("Left"), &nodes, 20), Press::Redraw);
    assert_eq!(items(&view.lines(&nodes))[..3], [s(0), w(0), w(1)]);
    assert_eq!(selected(&view, &nodes), w(0));
    assert_eq!(view.press(key("h"), &nodes, 20), Press::Redraw);
    assert_eq!(selected(&view, &nodes), s(0));
    assert_eq!(view.press(key("-"), &nodes, 20), Press::Redraw);
    assert_eq!(items(&view.lines(&nodes)), [s(0), s(1), w(2), p(3)]);
}

#[test]
fn right_unfolds_a_folded_item() {
    let (nodes, mut view) = opened(Collapsed::Sessions, s(0));
    assert_eq!(view.press(key("l"), &nodes, 20), Press::Redraw);
    assert_eq!(items(&view.lines(&nodes)), [s(0), w(0), w(1), s(1)]);
    view.press(key("Down"), &nodes, 20);
    assert_eq!(view.press(key("+"), &nodes, 20), Press::Redraw);
    assert_eq!(
        items(&view.lines(&nodes)),
        [s(0), w(0), p(0), p(1), w(1), s(1)]
    );
    assert_eq!(view.press(key("Right"), &nodes, 20), Press::Ignored);
}

#[test]
fn meta_plus_unfolds_all_and_meta_minus_folds_all() {
    let (nodes, mut view) = opened(Collapsed::Windows, p(2));
    assert_eq!(view.press(key("M-+"), &nodes, 20), Press::Redraw);
    assert_eq!(view.lines(&nodes).len(), 9);
    assert_eq!(selected(&view, &nodes), w(1));
    assert_eq!(view.press(key("M--"), &nodes, 20), Press::Redraw);
    assert_eq!(items(&view.lines(&nodes)), [s(0), s(1)]);
    assert_eq!(selected(&view, &nodes), s(0));
    view.press(key("l"), &nodes, 20);
    view.press(key("M-+"), &nodes, 20);
    view.press(key("M--"), &nodes, 20);
    assert_eq!(items(&view.lines(&nodes)), [s(0), s(1)], "M-- clears folds");
}

#[test]
fn enter_chooses_the_selected_item() {
    let (nodes, mut view) = opened(Collapsed::Nothing, p(1));
    assert_eq!(view.press(key("Enter"), &nodes, 20), Press::Choose(p(1)));
}

#[test]
fn shortcut_chooses_its_line() {
    let nodes = wide(6);
    let mut view = TreeView::new(Collapsed::Nothing, p(0));
    let lines = view.settle(&nodes, 5);
    assert_eq!(lines.len(), 13);
    assert_eq!(
        view.press(key("3"), &nodes, 5),
        Press::Choose(lines[3].node.item)
    );
    view.press(key("G"), &nodes, 5);
    assert_eq!(view.top(), 8);
    assert_eq!(
        view.press(key("M-a"), &nodes, 5),
        Press::Choose(lines[10].node.item)
    );
    let small = fixture();
    let mut view = TreeView::new(Collapsed::Sessions, p(0));
    view.settle(&small, 5);
    assert_eq!(view.press(key("5"), &small, 5), Press::Ignored);
}

#[test]
fn shortcut_of_a_line_off_the_screen_does_nothing() {
    let nodes = wide(6);
    let mut view = TreeView::new(Collapsed::Nothing, p(0));
    view.settle(&nodes, 5);
    assert_eq!(view.top(), 0);
    assert_eq!(view.press(key("M-a"), &nodes, 5), Press::Ignored);
    assert_eq!(selected(&view, &nodes), p(0));
    view.press(key("G"), &nodes, 5);
    assert_eq!(view.top(), 8);
    assert_eq!(view.press(key("3"), &nodes, 5), Press::Ignored);
    assert_eq!(view.selected_at(), 12);
}

#[test]
fn quit_keys_quit() {
    let nodes = fixture();
    for name in ["q", "Escape", "C-g"] {
        let mut view = TreeView::new(Collapsed::Nothing, p(1));
        assert_eq!(view.press(key(name), &nodes, 20), Press::Quit, "{name}");
    }
}

#[test]
fn other_keys_are_ignored() {
    for name in ["x", "F5", "C-j", "M-j", "M-0"] {
        let (nodes, mut view) = opened(Collapsed::Nothing, p(1));
        assert_eq!(view.press(key(name), &nodes, 20), Press::Ignored, "{name}");
        assert_eq!(selected(&view, &nodes), p(1));
    }
}

#[test]
fn gone_selection_keeps_its_position() {
    let (nodes, mut view) = opened(Collapsed::Nothing, p(2));
    assert_eq!(view.selected_at(), 5);
    let fewer: Vec<Node> = nodes.iter().filter(|n| n.item != p(2)).copied().collect();
    let fewer = nodes_of(&fewer);
    let lines = view.settle(&fewer, 20);
    assert_eq!(view.selected_at(), 5);
    assert_eq!(lines[5].node.item, s(1));
    view.press(key("G"), &nodes, 20);
    assert_eq!(selected(&view, &nodes), p(3));
    let first: Vec<Node> = nodes[..6].to_vec();
    let lines = view.settle(&nodes_of(&first), 20);
    assert_eq!(view.selected_at(), 5);
    assert_eq!(lines[5].node.item, p(2));
}

/// The nodes rebuilt from `kept`, as a fresh listing would give them.
fn nodes_of(kept: &[Node]) -> Vec<Node> {
    let items: Vec<_> = kept.iter().map(|node| (node.item, node.parent)).collect();
    nodes(&items)
}

#[test]
fn selection_with_nothing_left_does_not_panic() {
    let mut view = TreeView::new(Collapsed::Nothing, p(1));
    assert_eq!(view.settle(&[], 10), []);
    assert_eq!(view.press(key("j"), &[], 10), Press::Ignored);
    assert_eq!(view.press(key("Enter"), &[], 10), Press::Ignored);
    assert_eq!(view.press(key("q"), &[], 10), Press::Quit);
}

#[test]
fn page_down_moves_by_rows_and_stops_at_the_end() {
    let nodes = fixture();
    let mut view = TreeView::new(Collapsed::Nothing, s(0));
    view.settle(&nodes, 3);
    assert_eq!(view.press(key("NPage"), &nodes, 3), Press::Redraw);
    assert_eq!(view.selected_at(), 3);
    view.press(key("End"), &nodes, 3);
    assert_eq!(view.selected_at(), 8);
    assert_eq!(view.press(key("PageDown"), &nodes, 3), Press::Ignored);
    assert_eq!(view.selected_at(), 8);
    view.press(key("PPage"), &nodes, 3);
    assert_eq!(view.selected_at(), 5);
    view.press(key("g"), &nodes, 3);
    assert_eq!(view.selected_at(), 0);
    view.press(key("G"), &nodes, 3);
    view.press(key("Home"), &nodes, 3);
    assert_eq!(view.selected_at(), 0);
}

#[test]
fn top_follows_the_selection() {
    let nodes = fixture();
    let mut view = TreeView::new(Collapsed::Nothing, s(0));
    view.settle(&nodes, 2);
    for _ in 0..5 {
        view.press(key("j"), &nodes, 2);
    }
    assert_eq!(view.selected_at(), 5);
    assert_eq!(view.top(), 4);
    view.press(key("g"), &nodes, 2);
    assert_eq!(view.top(), 0);
    view.press(key("G"), &nodes, 20);
    view.settle(&nodes, 20);
    assert_eq!(view.top(), 0, "a taller screen shows from the top");
}

const WHEEL_BACK: BoxMouse = BoxMouse::Wheel { back: true };
const WHEEL_ON: BoxMouse = BoxMouse::Wheel { back: false };

#[test]
fn the_wheel_moves_a_line_and_stops_at_both_ends() {
    let (nodes, mut view) = opened(Collapsed::Nothing, w(0));
    assert_eq!(view.point(WHEEL_BACK, &nodes, 20), Press::Redraw);
    assert_eq!(selected(&view, &nodes), s(0));
    assert_eq!(view.point(WHEEL_BACK, &nodes, 20), Press::Ignored);
    assert_eq!(selected(&view, &nodes), s(0), "no wrapping to the end");
    view.press(key("G"), &nodes, 20);
    assert_eq!(view.point(WHEEL_ON, &nodes, 20), Press::Ignored);
    assert_eq!(selected(&view, &nodes), p(3), "no wrapping to the start");
}

#[test]
fn the_wheel_scrolls_past_the_bottom_row() {
    let (nodes, mut view) = opened(Collapsed::Nothing, s(0));
    for _ in 0..3 {
        view.point(WHEEL_ON, &nodes, 2);
    }
    assert_eq!((view.selected_at(), view.top()), (3, 2));
}

#[test]
fn a_click_selects_the_line_on_its_row_and_never_chooses() {
    let (nodes, mut view) = opened(Collapsed::Nothing, s(0));
    view.press(key("G"), &nodes, 3);
    assert_eq!(view.top(), 6);
    let click = |row| BoxMouse::Press { row };
    assert_eq!(view.point(click(1), &nodes, 3), Press::Redraw);
    assert_eq!((view.selected_at(), view.top()), (7, 6));
    assert_eq!(view.point(click(1), &nodes, 3), Press::Ignored);
    assert_eq!(view.point(click(9), &nodes, 20), Press::Ignored);
    assert_eq!(view.selected_at(), 7, "no line is on that row");
}

#[test]
fn the_mouse_in_an_empty_tree_does_nothing() {
    let mut view = TreeView::new(Collapsed::Nothing, s(0));
    for input in [WHEEL_BACK, WHEEL_ON, BoxMouse::Press { row: 0 }] {
        assert_eq!(view.point(input, &[], 10), Press::Ignored);
    }
}

#[test]
fn shortcuts_cover_36_lines() {
    assert_eq!(shortcut(0), Some(key("0")));
    assert_eq!(shortcut(9), Some(key("9")));
    assert_eq!(shortcut(10), Some(key("M-a")));
    assert_eq!(shortcut(35), Some(key("M-z")));
    assert_eq!(shortcut(36), None);
    assert_eq!(shortcut_label(0).as_deref(), Some("(0) "));
    assert_eq!(shortcut_label(35).as_deref(), Some("(M-z) "));
    assert_eq!(shortcut_label(36), None);
}

#[test]
fn prefix_draws_rails_and_markers() {
    let nodes = fixture();
    let mut view = TreeView::new(Collapsed::Nothing, p(0));
    let lines = view.settle(&nodes, 20);
    let glyphs = Glyphs::for_lines(BorderLines::Single);
    let prefix = |item| {
        lines
            .iter()
            .find(|line| line.node.item == item)
            .unwrap()
            .prefix(&glyphs)
    };
    assert_eq!(prefix(p(0)), "│   ├─> ");
    assert_eq!(prefix(p(2)), "    └─> ");
    assert_eq!(prefix(w(1)), "└─> - ");
    assert_eq!(prefix(s(0)), "- ");
    view.press(key("Left"), &nodes, 20);
    view.press(key("Left"), &nodes, 20);
    let lines = view.lines(&nodes);
    assert_eq!(lines[1].prefix(&glyphs), "├─> + ");
    let simple = Glyphs::for_lines(BorderLines::Simple);
    assert_eq!(lines[2].prefix(&simple), "`-> - ");
    assert_eq!(lines[3].prefix(&simple), "    `-> ");
}
