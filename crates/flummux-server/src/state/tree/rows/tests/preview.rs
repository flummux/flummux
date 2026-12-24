//! Tests of the preview in an open tree.

use flummux_protocol::Color;

use super::*;
use crate::floating::tree::preview::Preview;
use crate::state::harness::select_window;
use crate::state::tree::tests::mouse::{LEFT, MOUSE_ON, WHEEL_DOWN, report};

const RED: Color = Color::Indexed(1);
const BLUE: Color = Color::Indexed(4);

/// Has `%pane` print `text`.
fn print(h: &mut Harness, pane: u32, text: &str) {
    h.state.pane_output(PaneId(pane), text.as_bytes());
}

/// Opens a tree with a preview on client 1 with `args`, on `item`, and
/// paints it.
fn painted_on(h: &mut Harness, rx: &mut OutboxReceiver, args: &[&str], item: Item) -> Painted {
    open_showing(h, 1, args);
    select(h, item);
    paint(h, rx)
}

/// The row of the terminal that holds the divider of a tree on `screen`, and
/// what the divider says.
fn divider(screen: &Painted) -> Option<(u16, String)> {
    let row = (0..screen.size.rows).find(|&row| screen.row(row)[0].ch == '├')?;
    let text = screen.row_text(row);
    let label = text.trim_matches(['├', '─', '┤']).trim();
    Some((row, label.to_owned()))
}

/// The body row of the divider of a tree on `screen` that starts on the top
/// row.
fn divider_row(screen: &Painted) -> Option<u16> {
    divider(screen).map(|(row, _)| row - 1)
}

/// The colours `text` is drawn in on body row `line` of `screen`.
fn colours(screen: &Painted, line: u16, text: &str) -> Vec<Color> {
    let row = screen.row(line + 1);
    let chars: Vec<char> = text.chars().collect();
    let at = (0..row.len())
        .find(|&at| {
            row[at..]
                .iter()
                .map(|c| c.ch)
                .take(chars.len())
                .eq(chars.iter().copied())
        })
        .unwrap_or_else(|| panic!("{text:?} is not in {:?}", screen.row_text(line + 1)));
    let mut colours: Vec<Color> = row[at..at + chars.len()].iter().map(|c| c.fg).collect();
    colours.dedup();
    colours
}

/// Whether the selected line of client 1's tree is drawn on one of the first
/// `rows` body rows of `screen`.
fn selection_in_sight(screen: &Painted, rows: usize) -> bool {
    (0..rows).any(|line| reversed(screen, line))
}

#[test]
fn a_pane_s_screen_shows_under_the_list() {
    let (mut h, mut rx) = two_sessions();
    print(&mut h, 0, "hello");
    open_showing(&mut h, 1, &[]);
    let screen = paint(&mut h, &mut rx);
    let lines = body(&screen);
    assert!(lines[8].starts_with("(8)     └─> 0"), "{lines:?}");
    assert!(lines[11].starts_with(" 0 ─"), "{lines:?}");
    assert_eq!(lines[12], "hello");
    assert_eq!(divider(&screen), Some((12, "0".to_owned())));
}

#[test]
fn a_window_shows_its_panes_side_by_side() {
    let (mut h, mut rx) = two_sessions();
    print(&mut h, 0, "\x1b]2;vim\x07zero");
    print(&mut h, 1, "one");
    let screen = painted_on(&mut h, &mut rx, &[], Item::Window(WindowId(0)));
    let first = &body(&screen)[12];
    assert!(first.starts_with("zero "), "{first:?}");
    assert!(first.ends_with(" │one"), "{first:?}");
    assert_eq!(colours(&screen, 17, "0:vim"), [RED]);
    assert_eq!(
        colours(&screen, 17, " 1 "),
        [Color::Default, BLUE, Color::Default]
    );
}

#[test]
fn a_session_shows_the_active_pane_of_each_window() {
    let (mut h, mut rx) = two_sessions();
    for (pane, text) in [(0, "zero"), (1, "one"), (2, "two")] {
        print(&mut h, pane, text);
    }
    let screen = painted_on(&mut h, &mut rx, &[], Item::Session(SessionId(0)));
    let first = &body(&screen)[12];
    assert!(first.starts_with("zero "), "{first:?}");
    assert!(first.ends_with(" │two"), "{first:?}");
    assert_eq!(colours(&screen, 17, "0:sh"), [RED]);
    assert_eq!(colours(&screen, 17, "1:sh"), [BLUE]);
    assert_eq!(divider(&screen), Some((12, "a".to_owned())));
}

#[test]
fn the_active_window_is_among_the_columns() {
    let (mut h, mut rx) = viewing(config_from(""), Size::new(80, 24));
    for _ in 0..6 {
        h.new_window(0, false);
    }
    h.run(human(1), select_window(WindowId(6))).unwrap();
    let screen = painted_on(&mut h, &mut rx, &[], Item::Session(SessionId(0)));
    let lines = body(&screen);
    let (arrows, labels) = (&lines[18], &lines[19]);
    assert!(arrows.starts_with("< │"), "{arrows:?}");
    assert!(!labels.contains("3:"), "{labels:?}");
    assert!(labels.contains("4:"), "{labels:?}");
    assert_eq!(colours(&screen, 19, "6:"), [RED]);
}

#[test]
fn a_zoomed_window_still_shows_every_pane() {
    let (mut h, mut rx) = two_sessions();
    h.zoom();
    let screen = painted_on(&mut h, &mut rx, &[], Item::Window(WindowId(0)));
    assert_eq!(colours(&screen, 17, "│ 0 │").len(), 5);
    assert_eq!(colours(&screen, 17, "│ 1 │").len(), 5);
}

#[test]
fn the_preview_follows_the_selection() {
    let (mut h, mut rx) = two_sessions_with(MOUSE_ON);
    for (pane, text) in [(0, "zero"), (1, "one"), (2, "two"), (3, "three")] {
        print(&mut h, pane, text);
    }
    open_showing(&mut h, 1, &[]);
    let mut screen = paint(&mut h, &mut rx);
    let mut shows = |h: &mut Harness, text: &str, name: &str| {
        screen.take(&mut rx, h);
        assert!(body(&screen)[12].starts_with(text), "{text}");
        assert_eq!(divider(&screen), Some((12, name.to_owned())), "{text}");
    };
    shows(&mut h, "zero", "0");
    h.input(1, b"j");
    shows(&mut h, "one", "1");
    report(&mut h, WHEEL_DOWN, 5, 17);
    shows(&mut h, "two", "1");
    report(&mut h, LEFT, 5, 10);
    shows(&mut h, "three", "0");
}

#[test]
fn a_click_in_the_preview_does_nothing() {
    let (mut h, mut rx) = two_sessions_with(MOUSE_ON);
    open_showing(&mut h, 1, &[]);
    paint(&mut h, &mut rx);
    for row in [13, 17] {
        report(&mut h, LEFT, 60, row);
        assert_no_frame(&mut h, &mut rx);
        assert_eq!(selected_at(&mut h), 2, "row {row}");
        assert_eq!(h.focus_of(0).0, PaneId(0), "row {row}");
    }
    report(&mut h, LEFT, 60, 6);
    assert_eq!(selected_at(&mut h), 4);
}

#[test]
fn n_starts_without_it_and_v_brings_the_big_one() {
    let (mut h, mut rx) = viewing(config_from(""), Size::new(80, 24));
    for _ in 0..15 {
        h.new_window(0, false);
    }
    open_showing(&mut h, 1, &["-N"]);
    let mut screen = paint(&mut h, &mut rx);
    assert_eq!(divider(&screen), None);
    assert!(
        body(&screen)
            .iter()
            .all(|line| line.contains("─> ") || line.starts_with("(0)"))
    );
    h.input(1, b"v");
    screen.take(&mut rx, &mut h);
    assert_eq!(divider_row(&screen), Some(5));
}

#[test]
fn a_resize_hides_the_preview_and_brings_it_back() {
    let (mut h, mut rx) = two_sessions();
    let mut screen = painted_on(&mut h, &mut rx, &["-NN"], Item::Pane(PaneId(3)));
    assert_eq!(divider_row(&screen), Some(5));
    assert!(selection_in_sight(&screen, 5));
    for (size, row) in [
        (Size::new(80, 20), None),
        (Size::new(39, 24), None),
        (Size::new(80, 24), Some(5)),
        (Size::new(40, 21), Some(5)),
    ] {
        h.resize(1, size).unwrap();
        screen.take(&mut rx, &mut h);
        assert_eq!(divider_row(&screen), row, "{size:?}");
        assert!(selection_in_sight(
            &screen,
            5 + 13 * usize::from(row.is_none())
        ));
    }
}

#[test]
fn the_bar_s_row_does_not_count() {
    for position in ["top", "bottom"] {
        for (rows, shows) in [(22, true), (21, false)] {
            let toml = format!("[options]\nstatus-position = \"{position}\"\n");
            let (mut h, mut rx) =
                Harness::viewing_configured(config_from(&toml), INPUT_BACKLOG, Size::new(80, rows));
            open_showing(&mut h, 1, &[]);
            let screen = paint(&mut h, &mut rx);
            assert_eq!(divider(&screen).is_some(), shows, "{position}, {rows} rows");
        }
    }
}

#[test]
fn copy_mode_and_scrolling_do_not_show() {
    let (mut h, mut rx) = two_sessions();
    let lines: Vec<String> = (1..=100).map(|n| format!("line {n}")).collect();
    print(&mut h, 2, &lines.join("\r\n"));
    let back = Command::ScrollPane {
        pane: PaneId(2),
        lines: 5,
    };
    h.run(human(1), back).unwrap();
    let scrolled = h.pane(2).screen.scroll_position();
    assert_eq!(scrolled.0, 5);
    let screen = painted_on(&mut h, &mut rx, &[], Item::Pane(PaneId(2)));
    assert_eq!(body(&screen)[21], "line 100");
    assert_eq!(h.pane(2).screen.scroll_position(), scrolled);

    let copy = Command::EnterCopyMode {
        pane: PaneId(2),
        page_up: true,
        exit_at_bottom: false,
    };
    h.run(human(1), copy).unwrap();
    let place = |h: &Harness| h.pane(2).copy.as_ref().map(|copy| copy.position(24));
    let before = place(&h);
    assert!(before.is_some_and(|(offset, _)| offset > 0));
    let screen = painted_on(&mut h, &mut rx, &[], Item::Pane(PaneId(2)));
    assert_eq!(body(&screen)[21], "line 100");
    assert_eq!(place(&h), before);
}

#[test]
fn looking_changes_nothing() {
    let (mut h, mut rx) = two_sessions();
    h.resize(1, Size::new(100, 30)).unwrap();
    let highlight = Command::HighlightPane {
        pane: PaneId(2),
        duration_ms: None,
    };
    h.run(human(1), highlight).unwrap();
    print(&mut h, 2, "two");
    paint(&mut h, &mut rx);
    h.requests(2);
    let seen = |h: &Harness| {
        let window = h.window_of(2);
        let sizes = (h.pane(2).size, h.pane(2).screen.size());
        (sizes, window.active, window.highlighted, h.window_focus(0))
    };
    let before = seen(&h);
    assert_eq!(before.0.0, Size::new(80, 24), "hidden, so not fitted yet");
    assert!(before.2, "highlighted");
    for item in [
        Item::Pane(PaneId(2)),
        Item::Window(WindowId(1)),
        Item::Session(SessionId(0)),
    ] {
        let screen = painted_on(&mut h, &mut rx, &[], item);
        assert!(screen.cells.iter().any(|cell| cell.ch == 'w'), "{item:?}");
        assert_eq!(seen(&h), before, "{item:?}");
        assert!(h.requests(2).is_empty(), "{item:?}");
    }
}

#[test]
fn two_clients_have_their_own_previews() {
    let (mut h, mut rx) = two_sessions();
    let mut rx2 = h.client(2, 80, 24);
    h.attach(2, Some("a")).unwrap();
    open_showing(&mut h, 1, &[]);
    open_showing(&mut h, 2, &[]);
    let mut screen = paint(&mut h, &mut rx);
    let mut screen2 = Painted::new(Size::new(80, 24));
    screen2.take(&mut rx2, &mut h);
    h.input(1, b"v");
    screen.take(&mut rx, &mut h);
    screen2.take(&mut rx2, &mut h);
    assert_eq!(divider_row(&screen), None);
    assert_eq!(divider_row(&screen2), Some(11));
}

#[test]
fn a_second_tree_starts_with_its_own_preview() {
    let (mut h, _rx) = two_sessions();
    open_showing(&mut h, 1, &["-NN"]);
    open_showing(&mut h, 1, &[]);
    let boxes = &h.state.clients[&ClientId(1)].boxes;
    let tree = boxes.shown_tree().unwrap().float.tree().unwrap();
    assert_eq!(tree.options.preview(), Preview::Normal);
}
