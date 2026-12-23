use std::time::{Duration, Instant};

use flummux_config::BoxPosition;
use flummux_protocol::{Attrs, Color, Size};

use super::*;
use crate::bindings::TableId;
use crate::command::{Axis, Command, MessageOverrides};
use crate::floating::tests::{Y, float, line_box};
use crate::floating::{ANSWER_GUARD, Ending};
use crate::layout::Rect;
use crate::model::{PaneId, SessionId, StatusEntry, WindowId};
use crate::outbox::OutboxReceiver;
use crate::render::Grid;
use crate::state::harness::{Harness, INPUT_BACKLOG, Painted, agent, human, row_message};
use crate::testing::config_from;

const SIZE: Size = Size { cols: 80, rows: 24 };
/// Too small for any box.
const TINY: Size = Size { cols: 5, rows: 5 };
const DISPLAY_TIME: Duration = Duration::from_millis(750);
/// A message lasts until a key.
const UNTIMED: &str = "[options.message]\ndisplay-time = 0\n";
/// A message is a line.
const LINE: &str = "[options.message]\ntype = \"line\"\n";
/// Longer than the default `escape-time`.
const PAST_ESCAPE: Duration = Duration::from_millis(11);
/// Longer than a paste may go quiet before it counts as over.
const PAST_PASTE_IDLE: Duration = Duration::from_secs(6);
/// Nothing was typed into the pane.
const NOTHING: [Vec<u8>; 0] = [];

/// Client 1 of 80x24 viewing session `a` under the configuration `toml`.
fn viewing(toml: &str) -> (Harness, OutboxReceiver) {
    Harness::viewing_configured(config_from(toml), INPUT_BACKLOG, SIZE)
}

/// As [`viewing`], with the message `hi` up.
fn showing(toml: &str) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = viewing(toml);
    h.show_message(1, "hi");
    assert_eq!(boxes(&h), ["hi"]);
    (h, rx)
}

/// Shows client 1 the warning `text`, whose box takes input.
fn warn(h: &mut Harness, text: &str) {
    h.state
        .display_lasting(ClientId(1), text.to_owned())
        .unwrap();
}

/// As [`viewing`], with the warning `w` up in a box.
fn warned(toml: &str) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = viewing(toml);
    warn(&mut h, "w");
    assert_eq!(boxes(&h), ["w"]);
    (h, rx)
}

/// What client 1's message boxes say, in paint order.
fn boxes(h: &Harness) -> Vec<String> {
    h.state.notices_on(ClientId(1))
}

/// Where client 1's one message box is.
fn place(h: &Harness) -> Rect {
    let places = h.state.notice_places(ClientId(1));
    assert_eq!(places.len(), 1);
    places[0]
}

/// When the first of client 1's messages goes by itself.
fn due(h: &Harness) -> Option<Instant> {
    h.state.clients[&ClientId(1)].overlay_due()
}

fn windows(h: &Harness) -> usize {
    h.session(0).windows.len()
}

/// Renders what changed and gives client 1's last frame.
fn frame(h: &mut Harness) -> &Grid {
    h.state.render_dirty();
    let entry = &h.state.clients[&ClientId(1)];
    entry.last_frame.as_ref().unwrap()
}

/// Opens a box taking a line of text, which starts as `sh`, on client 1.
fn open_prompt(h: &mut Harness) {
    h.state.open_float(ClientId(1), line_box("sh"));
}

/// What the prompt on client 1's screen says.
fn prompt(h: &Harness) -> Option<&str> {
    let topmost = h.state.clients[&ClientId(1)].boxes.shown();
    let shown = topmost.filter(|shown| shown.float.tree().is_none())?;
    Some(&shown.float.content().body)
}

/// Asserts that client 1 shows `hi` on its line alone, and just started to.
fn assert_new_line(h: &Harness) {
    assert_eq!(boxes(h), [""; 0]);
    assert_eq!(row_message(h).as_deref(), Some("hi"));
    assert_eq!(due(h), Some(h.state.now() + DISPLAY_TIME));
}

// How a message is shown.

#[test]
fn a_message_opens_a_box_at_the_top_right() {
    let (mut h, mut rx) = showing("");
    let rect = place(&h);
    assert_eq!((rect.row, rect.col + rect.cols), (0, 80));
    assert_eq!(row_message(&h), None, "nothing on the bottom row");
    let mut screen = Painted::new(SIZE);
    screen.take(&mut rx, &mut h);
    assert!(screen.row_text(0).contains(" Message "));
    let text = &screen.row(1)[usize::from(rect.col) + 2];
    assert_eq!((text.ch, text.attrs), ('h', Attrs::EMPTY));
    assert_eq!(due(&h), Some(h.state.now() + DISPLAY_TIME));
    h.clock.advance(DISPLAY_TIME);
    h.state.on_deadline();
    assert_eq!(h.shown(1), None);
    screen.take(&mut rx, &mut h);
    assert!(!screen.row_text(0).contains("Message"));
}

fn show_for(h: &mut Harness, text: &str, lasts: Option<Duration>) {
    let notice = Notice {
        lasts,
        ..h.state.text_notice(text.to_owned())
    };
    h.state.show_notice(ClientId(1), notice).unwrap();
}

#[test]
fn middle_expiry_closes_the_gap() {
    let (mut h, _rx) = viewing("");
    let t0 = h.state.now();
    for (text, ms) in [("a", 750), ("b", 100), ("c", 300)] {
        show_for(&mut h, text, Some(Duration::from_millis(ms)));
    }
    h.clock.advance(Duration::from_millis(100));
    h.state.on_deadline();
    assert_eq!(boxes(&h), ["a", "c"]);
    let places = h.state.notice_places(ClientId(1));
    assert_eq!((places[0].row, places[1].row), (3, 0));
    assert_eq!(due(&h), Some(t0 + Duration::from_millis(300)));
    h.clock.advance(Duration::from_millis(200));
    h.state.on_deadline();
    assert_eq!(place(&h).row, 0);
    assert_eq!(due(&h), Some(t0 + DISPLAY_TIME));
}

#[test]
fn untimed_closure_repacks() {
    let (mut h, _rx) = viewing("");
    show_for(&mut h, "timed", Some(DISPLAY_TIME));
    show_for(&mut h, "untimed", None);
    h.input(1, b"x");
    assert_eq!(boxes(&h), ["timed"]);
    assert_eq!(place(&h).row, 0);
    assert_eq!(h.typed(0).concat(), b"x");
}

#[test]
fn the_state_wakes_when_a_box_is_due() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    assert_eq!(h.state.next_deadline(), None);
    h.show_message(1, "hi");
    assert_eq!(boxes(&h), ["hi"]);
    let end = h.state.now() + DISPLAY_TIME;
    assert_eq!(h.state.next_deadline(), Some(end));
}

#[test]
fn a_line_message_is_cut_at_the_width_of_the_bottom_row() {
    let (mut h, mut rx) = viewing(LINE);
    h.show_message(1, &"w".repeat(81));
    assert_eq!(boxes(&h), [""; 0]);
    let mut screen = Painted::new(SIZE);
    screen.take(&mut rx, &mut h);
    assert_eq!(screen.row_text(23), "w".repeat(80));
    assert!(screen.row(23).iter().all(|c| c.attrs == Attrs::REVERSE));
    assert_ne!(screen.row_text(22), "w".repeat(80));
}

#[test]
fn a_client_with_no_room_for_a_box_or_attached_to_nothing_gets_a_line() {
    let tiny = Size::new(5, 5);
    let (mut h, _rx) = Harness::viewing_configured(config_from(""), INPUT_BACKLOG, tiny);
    h.show_message(1, "hi");
    assert_new_line(&h);

    let mut h = Harness::safe();
    let _rx = h.client(1, 80, 24);
    h.show_message(1, "hi");
    assert_eq!(boxes(&h), [""; 0]);
    assert_eq!(row_message(&h).as_deref(), Some("hi"));
}

#[test]
fn a_box_and_a_line_take_their_styles_from_their_own_base() {
    let red = "display-message '#[fg=red]r#[default]d'";
    for (kind, base) in [("box", Attrs::EMPTY), ("line", Attrs::REVERSE)] {
        let toml = format!(
            "[options.message]\ntype = \"{kind}\"\n[root-bindings]\nF6 = \"{}\"\n",
            red.replace('"', "\\\"")
        );
        let (mut h, _rx) = viewing(&toml);
        h.input(1, b"\x1b[17~");
        assert_eq!(h.shown(1).as_deref(), Some("rd"), "{kind}");
        let row = if kind == "box" { 1 } else { 23 };
        let cells = &frame(&mut h).cells[row * 80..(row + 1) * 80];
        let at = cells.iter().position(|cell| cell.ch == 'r').unwrap();
        assert_eq!((cells[at].fg, cells[at].attrs), (Color::Indexed(1), base));
        assert_eq!(
            (cells[at + 1].fg, cells[at + 1].attrs),
            (Color::Default, base)
        );
    }
}

#[test]
fn boxes_and_lines_leave_each_other_alone() {
    let (mut h, _rx) = showing("");
    show_line(&mut h, "line", Some(DISPLAY_TIME));
    assert_eq!(boxes(&h), ["hi"]);
    assert_eq!(row_message(&h).as_deref(), Some("line"));
    h.show_message(1, "new");
    assert_eq!(boxes(&h), ["hi", "new"]);
    assert_eq!(row_message(&h).as_deref(), Some("line"));
}

#[test]
fn a_message_can_share_the_screen_with_a_warning() {
    let (mut h, _rx) = warned("");
    h.clock.advance(DISPLAY_TIME);
    h.show_message(1, "hi");
    assert_eq!(boxes(&h), ["hi", "w"]);
    assert_eq!(row_message(&h), None);
    assert_eq!(due(&h), Some(h.state.now() + DISPLAY_TIME));
}

#[test]
fn a_box_a_resize_leaves_no_room_for_is_a_line_for_the_rest_of_its_time() {
    let (mut h, _rx) = showing("");
    let end = h.state.now() + DISPLAY_TIME;
    h.clock.advance(DISPLAY_TIME / 2);
    h.resize(1, Size::new(100, 30)).unwrap();
    assert_eq!(place(&h).col + place(&h).cols, 100);
    assert_eq!(due(&h), Some(end));
    h.resize(1, Size::new(5, 5)).unwrap();
    assert_eq!(boxes(&h), [""; 0]);
    assert_eq!(row_message(&h).as_deref(), Some("hi"));
    assert_eq!(due(&h), Some(end));
}

/// Shows client 1 `text` as a line for `lasts`.
fn show_line(h: &mut Harness, text: &str, lasts: Option<Duration>) {
    let line = Notice {
        kind: MessageType::Line,
        lasts,
        ..h.state.text_notice(text.to_owned())
    };
    h.state.show_notice(ClientId(1), line).unwrap();
}

/// Asserts that client 1 has no box and `line` on its line.
fn assert_only_line(h: &Harness, line: Option<&str>) {
    assert_eq!(boxes(h), [""; 0]);
    assert_eq!(row_message(h).as_deref(), line);
}

#[test]
fn ordinary_lines_cannot_displace_a_warning() {
    let (mut h, _rx) = viewing("");
    h.resize(1, TINY).unwrap();
    warn_on_the_line(&mut h, "w");
    for _ in 0..10 {
        show_line(&mut h, "explicit", None);
        assert_only_line(&h, Some("w"));
        h.show_message(1, "fallback");
        assert_only_line(&h, Some("w"));
    }
    h.input(1, b"x");
    assert_only_line(&h, None);
    assert_eq!(h.typed(0).concat(), b"x");
}

#[test]
fn a_box_that_becomes_a_line_leaves_a_newer_warning_there() {
    let by_resize: fn(&mut Harness) = |h| {
        h.resize(1, TINY).unwrap();
    };
    let by_a_new_bar: fn(&mut Harness) = |h| h.state.apply_config(config_from(""));
    for (rows, lose_the_box) in [(24, by_resize), (3, by_a_new_bar)] {
        let no_bar = config_from("[options]\nstatus = \"off\"\n");
        let size = Size::new(40, rows);
        let (mut h, _rx) = Harness::viewing_configured(no_bar, INPUT_BACKLOG, size);
        h.show_message(1, "hi");
        let too_long = "w".repeat(1000);
        warn(&mut h, &too_long);
        assert_eq!(boxes(&h), ["hi"]);
        lose_the_box(&mut h);
        assert_only_line(&h, Some(&too_long));
        h.clock.advance(DISPLAY_TIME);
        h.state.on_deadline();
        assert_only_line(&h, Some(&too_long));
        h.input(1, b"x");
        assert_only_line(&h, None);
    }
}

#[test]
fn a_box_that_becomes_a_line_replaces_an_older_line_and_not_a_newer_one() {
    let (mut h, _rx) = viewing("");
    show_line(&mut h, "older", None);
    h.show_message(1, "hi");
    h.resize(1, TINY).unwrap();
    assert_only_line(&h, Some("hi"));

    let (mut h, _rx) = showing("");
    show_line(&mut h, "newer", None);
    h.resize(1, TINY).unwrap();
    assert_only_line(&h, Some("newer"));
    h.input(1, b"x");
    assert_only_line(&h, None);
}

#[test]
fn a_warning_whose_box_goes_waits_for_the_line_to_be_free() {
    let by_key: fn(&mut Harness) = |h| h.input(1, b"x");
    let by_time: fn(&mut Harness) = |h| {
        h.clock.advance(DISPLAY_TIME);
        h.state.on_deadline();
    };
    for free_the_line in [by_key, by_time] {
        let (mut h, _rx) = warned("");
        show_line(&mut h, "newer", Some(DISPLAY_TIME));
        h.resize(1, TINY).unwrap();
        assert_only_line(&h, Some("newer"));
        free_the_line(&mut h);
        assert_only_line(&h, Some("w"));
        h.input(1, b"y");
        assert_only_line(&h, None);
    }
}

fn two_warnings() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = warned("");
    warn(&mut h, "second");
    (h, rx)
}

#[test]
fn warnings_close_one_at_a_time() {
    let (mut h, _rx) = two_warnings();
    h.input(1, b"x");
    assert_eq!(boxes(&h), ["w"]);
    assert_eq!(place(&h).row, 0);
    h.input(1, b"y");
    assert_eq!(boxes(&h), [""; 0]);
    assert_eq!(h.typed(0), NOTHING);
}

#[test]
fn resize_preserves_warnings() {
    let (mut h, _rx) = two_warnings();
    h.resize(1, TINY).unwrap();
    assert_only_line(&h, Some("second"));
    h.input(1, b"x");
    assert_only_line(&h, Some("w"));
    h.input(1, b"y");
    assert_only_line(&h, None);
    assert_eq!(h.typed(0).concat(), b"xy");
}

#[test]
fn a_visible_warning_keeps_the_line_ahead_of_displaced_boxes() {
    let (mut h, _rx) = two_warnings();
    warn_on_the_line(&mut h, "line");
    warn(&mut h, "third");
    h.resize(1, TINY).unwrap();
    for text in ["line", "third", "second", "w"] {
        assert_only_line(&h, Some(text));
        h.input(1, b"x");
    }
    assert_only_line(&h, None);
    assert_eq!(h.typed(0).concat(), b"xxxx", "a line takes no key");
}

#[test]
fn a_shorter_stack_moves_the_oldest_warning_to_the_line() {
    let (mut h, _rx) = two_warnings();
    h.resize(1, Size::new(80, 4)).unwrap();
    assert_eq!(boxes(&h), ["second"]);
    assert_eq!(row_message(&h).as_deref(), Some("w"));
    h.input(1, b"x");
    assert_only_line(&h, Some("w"));
    assert_eq!(h.typed(0), NOTHING);
}

#[test]
fn a_waiting_warning_goes_with_the_clients_other_messages() {
    let (mut h, _rx) = warned("");
    warn_on_the_line(&mut h, "second");
    h.resize(1, TINY).unwrap();
    h.detach(1);
    h.show_message(1, "hi");
    h.input(1, b"x");
    assert_eq!(row_message(&h), None);
}

fn barless_client(rows: u16) -> (Harness, OutboxReceiver) {
    let config = config_from(&without_bar("top-right"));
    Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, rows))
}

#[test]
fn bar_change_reduces_capacity() {
    let (mut h, _rx) = barless_client(6);
    h.show_message(1, "old");
    h.show_message(1, "new");
    assert_eq!(boxes(&h), ["old", "new"]);
    h.state
        .apply_config(config_from("[options]\nstatus-position = \"top\"\n"));
    assert_eq!(boxes(&h), ["new"]);
    assert_eq!(place(&h).row, 1);
    assert_eq!(row_message(&h), None);
}

#[test]
fn warning_paints_over_a_newer_position() {
    let (mut h, _rx) = barless_client(3);
    warn(&mut h, "w");
    let notice = Notice {
        position: BoxPosition::BottomRight,
        ..h.state.text_notice("x".to_owned())
    };
    h.state.show_notice(ClientId(1), notice).unwrap();
    assert_eq!(boxes(&h), ["x", "w"]);
    assert!(h.frame_row(1, 1).contains('w'));
}

#[test]
fn a_reload_lays_a_box_out_again_where_it_was_opened() {
    let (mut h, _rx) = showing("");
    let below_the_bar =
        "[options]\nstatus-position = \"top\"\n[options.message]\nposition = \"bottom-left\"\n";
    h.state.apply_config(config_from(below_the_bar));
    let rect = place(&h);
    assert_eq!((rect.row, rect.col + rect.cols), (1, 80));
}

#[test]
fn every_way_a_client_goes_closes_its_message_boxes() {
    let ways: [fn(&mut Harness); 3] = [
        |h| h.detach(1),
        |h| h.state.remove_session(SessionId(0)),
        |h| h.state.stop_server(),
    ];
    for (n, way) in ways.into_iter().enumerate() {
        let (mut h, _rx) = showing("");
        way(&mut h);
        let left = h.state.clients.get(&ClientId(1));
        assert!(
            left.is_none_or(|entry| entry.boxes.panels().count() == 0),
            "way {n}"
        );
        assert_eq!(h.state.next_deadline(), None, "way {n}");
    }
}

// Input under a box that does not take it.

#[test]
fn a_transparent_box_lets_keys_and_pastes_through_and_stays() {
    let (mut h, _rx) = showing("");
    let paste = b"\x1b[200~p\x1b[201~";
    h.input(1, b"x");
    h.input(1, paste);
    assert_eq!(h.typed(0).concat(), [&b"x"[..], paste].concat());
    h.input(1, b"\x02c");
    assert_eq!(windows(&h), 2, "a chord runs");
    assert_eq!(boxes(&h), ["hi"]);
}

#[test]
fn a_transparent_box_that_comes_or_goes_part_way_through_a_key_loses_none_of_it() {
    let (mut h, _rx) = viewing("");
    h.input(1, b"\x1b[1;");
    h.show_message(1, "hi");
    h.input(1, b"5A\x1b[200~p");
    h.clock.advance(DISPLAY_TIME);
    h.state.on_deadline();
    assert_eq!(boxes(&h), [""; 0]);
    h.input(1, b"q\x1b[201~");
    let typed = h.typed(0).concat();
    assert_eq!(typed, b"\x1b[1;5A\x1b[200~pq\x1b[201~");
}

#[test]
fn any_key_closes_an_untimed_box_and_reaches_the_pane() {
    for read in [&b"x"[..], b"\x1b[200~p\x1b[201~"] {
        let (mut h, _rx) = showing(UNTIMED);
        assert_eq!(due(&h), None);
        h.input(1, read);
        assert_eq!(boxes(&h), [""; 0], "{read:?}");
        assert_eq!(h.typed(0).concat(), read);
    }
    let (mut h, _rx) = showing(UNTIMED);
    h.input(1, b"\x02");
    assert_eq!(boxes(&h), [""; 0], "the prefix is a key");
    h.input(1, b"c");
    assert_eq!(windows(&h), 2, "and its chord runs");
}

#[test]
fn a_key_a_prompt_takes_closes_an_untimed_box_too() {
    let (mut h, _rx) = showing(UNTIMED);
    open_prompt(&mut h);
    h.input(1, b"x");
    assert_eq!(boxes(&h), [""; 0]);
    assert_eq!(prompt(&h), Some("shx"));
}

#[test]
fn a_key_does_not_close_an_untimed_box_its_own_read_showed() {
    let toml = format!("{UNTIMED}[root-bindings]\nF6 = \"display-message new\"\n");
    let (mut h, _rx) = showing(&toml);
    h.input(1, b"a\x1b[17~b");
    assert_eq!(boxes(&h), ["new"]);
    assert_eq!(h.typed(0).concat(), b"ab");
    h.input(1, b"c");
    assert_eq!(boxes(&h), [""; 0]);
}

#[test]
fn copy_mode_keys_work_under_a_transparent_box() {
    let (mut h, _rx) = viewing("");
    h.input(1, b"\x02[");
    h.show_message(1, "hi");
    assert_ne!(
        h.state.base_table(ClientId(1), h.state.now()),
        TableId::ROOT
    );
    h.input(1, b"q");
    assert!(!h.state.in_copy_mode(PaneId(0)));
    assert_eq!(boxes(&h), ["hi"]);
}

#[test]
fn an_agents_message_is_transparent_to_input() {
    let (mut h, _rx) = viewing("[agents]\nallow = [\"client.message\"]\n");
    let show = Command::DisplayMessage {
        client: ClientId(1),
        text: "hi".into(),
        overrides: MessageOverrides::default(),
    };
    h.run(agent(7), show).unwrap();
    assert_eq!(boxes(&h), ["hi"]);
    assert_eq!(h.state.clients[&ClientId(1)].boxes.taker(), None);
    h.input(1, b"x");
    assert_eq!(boxes(&h), ["hi"]);
    assert_eq!(h.typed(0).concat(), b"x");
}

// Input under a box that takes it.

#[test]
fn a_key_closes_a_box_that_takes_input_and_goes_no_further() {
    for read in [&b"x"[..], b"\x1b[A", b"\x02c"] {
        let (mut h, _rx) = warned("");
        h.input(1, read);
        assert_eq!(boxes(&h), [""; 0], "{read:?}");
        assert_eq!(h.typed(0), NOTHING, "{read:?}");
        assert_eq!(windows(&h), 1, "{read:?}");
        h.input(1, b"y");
        assert_eq!(h.typed(0).concat(), b"y");
    }
}

#[test]
fn the_prefix_alone_leaves_a_box_that_takes_input_up() {
    let (mut h, _rx) = warned("");
    h.input(1, b"\x02");
    assert_eq!(boxes(&h), ["w"]);
    h.input(1, b"c");
    assert_eq!(boxes(&h), [""; 0]);
    assert_eq!(windows(&h), 1);
}

#[test]
fn the_keys_after_the_one_that_closes_a_box_act_on_what_is_there_then() {
    let (mut h, _rx) = warned("");
    h.input(1, b"xy\x02");
    assert_eq!(boxes(&h), [""; 0]);
    assert_eq!(h.typed(0).concat(), b"y");
    h.input(1, b"c");
    assert_eq!(windows(&h), 2, "the prefix came after the box had gone");
    warn(&mut h, "w");
    h.input(1, b"\x1b\x02");
    assert_eq!(boxes(&h), [""; 0]);
    h.input(1, b"c");
    assert_eq!(windows(&h), 3, "so did one that ended a lone Escape");
}

#[test]
fn a_paste_begun_under_a_box_that_takes_input_is_swallowed_and_leaves_it_up() {
    let (mut h, _rx) = warned("");
    let reads: [&[u8]; 5] = [
        b"\x1b[200~p\x1b[201~",
        b"\x1b[200~p\x1b[201~k",
        b"k\x1b[200~p\x1b[201~",
        b"\x1b[20",
        b"0~p\x1b[201~",
    ];
    for read in reads {
        h.input(1, read);
        assert_eq!(boxes(&h), ["w"], "{read:?}");
    }
    assert_eq!(h.typed(0), NOTHING);
    h.input(1, b"k");
    assert_eq!(boxes(&h), [""; 0], "a key typed alone still closes it");
}

#[test]
fn a_paste_is_swallowed_to_its_end_even_once_the_box_has_gone() {
    let (mut h, _rx) = warned("");
    h.input(1, b"\x1b[200~p");
    h.input(1, b"q");
    assert_eq!(boxes(&h), ["w"]);
    h.resize(1, Size::new(5, 5)).unwrap();
    assert_eq!(boxes(&h), [""; 0]);
    h.input(1, b"r\x1b[201~");
    assert_eq!(h.typed(0), NOTHING);
    h.input(1, b"x");
    assert_eq!(h.typed(0).concat(), b"x");
}

#[test]
fn a_paste_begun_before_a_box_that_takes_input_reaches_the_pane_whole() {
    let (mut h, _rx) = viewing("");
    h.input(1, b"\x1b[200~p");
    warn(&mut h, "w");
    h.input(1, b"q\x1b[201~");
    assert_eq!(h.typed(0).concat(), b"\x1b[200~pq\x1b[201~");
    assert_eq!(boxes(&h), ["w"]);
}

#[test]
fn the_rest_of_a_key_begun_under_a_box_that_has_gone_is_swallowed() {
    let (mut h, _rx) = warned("");
    h.input(1, b"\x1b[1");
    h.resize(1, Size::new(5, 5)).unwrap();
    h.input(1, b";5Ax");
    assert_eq!(h.typed(0).concat(), b"x");
}

/// Client 1 under [`UNTIMED`] with the message line `line`, which stays until
/// a key, and the message `w`, which takes input, up in a box.
fn warned_over_a_line() -> (Harness, OutboxReceiver) {
    let toml = format!("{UNTIMED}[root-bindings]\nF6 = \"display-message new\"\n");
    let (mut h, rx) = warned(&toml);
    show_line(&mut h, "line", None);
    assert_eq!(left(&h), (vec!["w".to_owned()], Some("line".to_owned())));
    (h, rx)
}

/// What client 1's message boxes and its message line say.
fn left(h: &Harness) -> (Vec<String>, Option<String>) {
    (boxes(h), row_message(h))
}

#[test]
fn a_key_that_closes_a_box_that_takes_input_leaves_the_line_to_the_next() {
    for closing in [&b"x"[..], b"\x1b[A", b"\x02c"] {
        let (mut h, _rx) = warned_over_a_line();
        h.input(1, closing);
        assert_eq!(left(&h), (vec![], Some("line".to_owned())), "{closing:?}");
        assert_eq!(h.typed(0), NOTHING, "{closing:?}");
        h.input(1, b"y");
        assert_eq!(left(&h), (vec![], None), "{closing:?}");
        assert_eq!(h.typed(0).concat(), b"y", "{closing:?}");
        assert_eq!(windows(&h), 1, "{closing:?}");

        let (mut h, _rx) = warned_over_a_line();
        h.input(1, &[closing, b"y"].concat());
        assert_eq!(left(&h), (vec![], None), "{closing:?} and y in one read");
        assert_eq!(h.typed(0).concat(), b"y", "{closing:?}");
    }
}

#[test]
fn the_prefix_before_a_key_a_box_takes_leaves_the_line() {
    let (mut h, _rx) = warned_over_a_line();
    h.input(1, b"\x02");
    assert_eq!(left(&h), (vec!["w".to_owned()], Some("line".to_owned())));
    h.input(1, b"c");
    assert_eq!(left(&h), (vec![], Some("line".to_owned())));
    h.input(1, b"\x02");
    assert_eq!(left(&h), (vec![], None), "the box had gone");
    h.input(1, b"c");
    assert_eq!(windows(&h), 2, "and its chord runs");

    let (mut h, _rx) = warned_over_a_line();
    h.input(1, b"x\x02");
    assert_eq!(left(&h), (vec![], None), "nor is it the box's in one read");
}

#[test]
fn what_a_box_swallows_of_a_read_that_held_a_paste_leaves_the_line() {
    let (mut h, _rx) = warned_over_a_line();
    for read in [&b"k\x1b[200~p\x1b[201~k"[..], b"\x1b[200~p", b"p"] {
        h.input(1, read);
        let both = (vec!["w".to_owned()], Some("line".to_owned()));
        assert_eq!(left(&h), both, "{read:?}");
    }
    h.state.end_shown_float(ClientId(1), Ending::Dismissed);
    h.input(1, b"p\x1b[201~");
    assert_eq!(left(&h), (vec![], Some("line".to_owned())), "its last part");
    assert_eq!(h.typed(0), NOTHING);
    h.input(1, b"\x1b[200~p\x1b[201~");
    assert_eq!(left(&h), (vec![], None), "a paste begun once it has gone");
}

#[test]
fn a_lone_escape_closes_a_box_that_takes_input_once_escape_time_has_passed() {
    let (mut h, _rx) = warned_over_a_line();
    h.input(1, b"\x1b");
    assert_eq!(left(&h), (vec!["w".to_owned()], Some("line".to_owned())));
    h.clock.advance(PAST_ESCAPE);
    h.state.act_on_due_keys();
    assert_eq!(left(&h), (vec![], Some("line".to_owned())));
    assert_eq!(h.typed(0), NOTHING);
}

#[test]
fn a_key_closes_a_box_after_a_paste_that_never_ended_and_a_new_paste_is_the_panes() {
    let (mut h, _rx) = warned("");
    h.input(1, b"\x1b[200~lost");
    h.clock.advance(PAST_PASTE_IDLE);
    h.state.on_deadline();
    assert_eq!(boxes(&h), ["w"]);
    h.input(1, b"k");
    assert_eq!(boxes(&h), [""; 0]);
    assert_eq!(h.typed(0), NOTHING);
    let paste = b"\x1b[200~p\x1b[201~";
    h.input(1, paste);
    assert_eq!(h.typed(0).concat(), paste);
}

#[test]
fn a_key_held_at_a_reload_is_the_boxs_and_leaves_the_line() {
    let line = || Some("line".to_owned());
    for (held, boxes) in [(&b"\x1b"[..], vec![]), (b"\x02", vec!["w".to_owned()])] {
        let (mut h, _rx) = warned_over_a_line();
        h.input(1, held);
        assert_eq!(left(&h), (vec!["w".to_owned()], line()), "{held:?}");
        h.state.apply_config(config_from(UNTIMED));
        assert_eq!(left(&h), (boxes, line()), "{held:?}");
        assert_eq!(h.typed(0), NOTHING, "{held:?}");
    }
}

#[test]
fn a_paste_begun_before_a_box_clears_the_line_under_it() {
    let to_the_pane = (&b"\x1b[200~a"[..], &b"\x1b[200~ab"[..]);
    let at_the_numbers = (&b"\x02q\x1b[200~a"[..], &b""[..]);
    for (begun, typed) in [to_the_pane, at_the_numbers] {
        let (mut h, _rx) = viewing("");
        h.input(1, begun);
        warn(&mut h, "w");
        show_line(&mut h, "line", None);
        h.input(1, b"b");
        let box_only = (vec!["w".to_owned()], None);
        assert_eq!(left(&h), box_only, "{begun:?}");
        assert_eq!(h.typed(0).concat(), typed, "{begun:?}");
    }
}

#[test]
fn a_key_after_one_a_box_took_does_not_clear_what_its_read_showed() {
    let (mut h, _rx) = warned_over_a_line();
    h.input(1, b"x\x1b[17~y");
    assert_eq!(left(&h), (vec!["new".to_owned()], None));
    assert_eq!(h.typed(0).concat(), b"y");
}

#[test]
fn a_prompt_over_a_box_clears_the_line_with_its_own_keys() {
    let (mut h, _rx) = warned_over_a_line();
    open_prompt(&mut h);
    h.input(1, b"x");
    assert_eq!(left(&h), (vec!["w".to_owned()], None));
}

#[test]
fn the_mouse_passes_a_box_that_takes_input() {
    let config = config_from("[options]\nmouse = true\n");
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, SIZE);
    h.split(0, Axis::LeftRight, false);
    h.state.render_dirty();
    warn(&mut h, "w");
    h.state.render_dirty();
    h.input(1, b"\x1b[<0;60;10M\x1b[<0;60;10m");
    assert_eq!(h.focus_of(0).0, PaneId(1), "the click picked its pane");
    assert_eq!(boxes(&h), ["w"]);
}

#[test]
fn a_box_that_takes_input_comes_before_copy_mode_and_the_pane_numbers() {
    let (mut h, _rx) = viewing("");
    h.input(1, b"\x02[");
    warn(&mut h, "w");
    assert_eq!(
        h.state.base_table(ClientId(1), h.state.now()),
        TableId::ROOT
    );
    h.input(1, b"q");
    assert_eq!(boxes(&h), [""; 0]);
    assert!(h.state.in_copy_mode(PaneId(0)));

    let numbers = Command::DisplayPanes {
        client: ClientId(1),
    };
    h.run(human(1), numbers).unwrap();
    warn(&mut h, "w");
    h.input(1, b"0");
    assert_eq!(boxes(&h), [""; 0]);
    assert!(h.state.clients[&ClientId(1)].picker.is_some());
}

#[test]
fn a_prompt_over_a_box_that_takes_input_takes_the_keys_first() {
    let (mut h, _rx) = warned("");
    open_prompt(&mut h);
    h.input(1, b"x\x1b[200~p\x1b[201~");
    h.input(1, b"x");
    assert_eq!(prompt(&h), Some("shx"));
    h.input(1, b"\r");
    assert_eq!((prompt(&h), boxes(&h)), (None, vec!["w".to_owned()]));

    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    h.input(1, b"y");
    assert_eq!(prompt(&h), Some("ok?"), "inside the guard");
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"yy");
    assert_eq!(prompt(&h), Some("ok?"), "a burst is not an answer");
    h.input(1, b"y");
    assert_eq!((prompt(&h), boxes(&h)), (None, vec!["w".to_owned()]));
    h.input(1, b"y");
    assert_eq!(boxes(&h), [""; 0], "the next key is the box's");
    assert_eq!(h.typed(0), NOTHING);
}

/// Client 1 viewing `%0` and `%1`, side by side, over them a tree that kills
/// the pane chosen in it, with `%1` selected, which is its line 3.
fn killing_tree(options: &str) -> (Harness, OutboxReceiver) {
    let binding = "[bindings]\nb = \"choose-tree 'kill-pane -t %%'\"\n";
    let (mut h, rx) = viewing(&format!("{options}{binding}"));
    h.split(0, Axis::LeftRight, false);
    h.input(1, b"\x02b");
    h.input(1, b"j");
    assert_eq!(selected(&h), Some(3));
    (h, rx)
}

/// As [`killing_tree`], with the warning `w` over the tree and the message
/// line `line`, which stays until a key.
fn warned_over_a_tree() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = killing_tree(UNTIMED);
    warn(&mut h, "w");
    show_line(&mut h, "line", None);
    assert_eq!(left(&h), (vec!["w".to_owned()], Some("line".to_owned())));
    (h, rx)
}

/// The line selected in the tree on client 1's screen, if it shows one.
fn selected(h: &Harness) -> Option<usize> {
    let shown = h.state.clients[&ClientId(1)].boxes.shown_tree()?;
    Some(shown.float.tree()?.view.selected_at())
}

fn panes(h: &Harness) -> usize {
    h.session(0).windows[&WindowId(0)].panes.len()
}

/// Asserts that the tree of [`warned_over_a_tree`] is as it was, that
/// nothing ran or was typed, that the message line is still up, and that the
/// warning is up only if `warned`.
fn assert_tree_untouched(h: &Harness, warned: bool, after: &[u8]) {
    let up = if warned { vec!["w".to_owned()] } else { vec![] };
    assert_eq!(left(h), (up, Some("line".to_owned())), "{after:?}");
    assert_eq!(selected(h), Some(3), "{after:?}");
    assert_eq!((panes(h), windows(h)), (2, 1), "{after:?}");
    assert_eq!(h.typed(0), NOTHING, "{after:?}");
}

/// Asserts that Enter chooses in the tree, which runs its template.
fn assert_enter_chooses(h: &mut Harness, after: &[u8]) {
    h.input(1, b"\r");
    assert_eq!((selected(h), panes(h)), (None, 1), "{after:?}");
}

#[test]
fn a_key_closes_a_warning_over_a_tree_and_the_next_is_the_trees() {
    for closing in [&b"\r"[..], b"3", b"0", b"j", b"q", b"\x1b[A", b"\x02c"] {
        let (mut h, _rx) = warned_over_a_tree();
        h.input(1, closing);
        assert_tree_untouched(&h, false, closing);
        assert_enter_chooses(&mut h, closing);
        assert_eq!(left(&h), (vec![], None), "{closing:?}: the tree's own key");
    }
}

#[test]
fn a_lone_escape_closes_a_warning_over_a_tree_and_not_the_tree() {
    let (mut h, _rx) = warned_over_a_tree();
    h.input(1, b"\x1b");
    assert_tree_untouched(&h, true, b"\x1b");
    h.clock.advance(PAST_ESCAPE);
    h.state.act_on_due_keys();
    assert_tree_untouched(&h, false, b"\x1b");
    assert_enter_chooses(&mut h, b"\x1b");
}

#[test]
fn the_prefix_alone_leaves_a_warning_over_a_tree() {
    let (mut h, _rx) = warned_over_a_tree();
    h.input(1, b"\x02");
    assert_tree_untouched(&h, true, b"\x02");
    h.input(1, b"c");
    assert_tree_untouched(&h, false, b"\x02c");
    assert_enter_chooses(&mut h, b"\x02c");
}

#[test]
fn of_several_keys_in_one_read_only_the_first_is_a_warnings_over_a_tree() {
    let (mut h, _rx) = warned_over_a_tree();
    h.input(1, b"\rk");
    assert_eq!((boxes(&h), selected(&h)), (vec![], Some(2)));
    assert_eq!(panes(&h), 2);

    let (mut h, _rx) = warned_over_a_tree();
    h.input(1, b"3\r");
    assert_eq!((selected(&h), panes(&h)), (None, 1));

    let (mut h, _rx) = warned_over_a_tree();
    h.input(1, b"x\x02");
    h.input(1, b"c");
    assert_eq!(windows(&h), 2, "the tree lets the chord after it pass");
}

#[test]
fn a_paste_over_a_warning_and_a_tree_reaches_neither() {
    let (mut h, _rx) = warned_over_a_tree();
    for read in [
        &b"\x1b[200~\r3\x1b[201~"[..],
        b"\x1b[200~p\x1b[201~\r",
        b"\x1b[200~p",
        b"\r",
    ] {
        h.input(1, read);
        assert_tree_untouched(&h, true, read);
    }
    h.state.end_shown_float(ClientId(1), Ending::Dismissed);
    let last = b"\r\x1b[201~";
    h.input(1, last);
    assert_tree_untouched(&h, false, last);
    assert_enter_chooses(&mut h, last);
}

#[test]
fn a_transparent_box_over_a_tree_leaves_it_the_keys() {
    let (mut h, _rx) = killing_tree("");
    h.show_message(1, "hi");
    h.input(1, b"k");
    assert_eq!((boxes(&h), selected(&h)), (vec!["hi".to_owned()], Some(2)));
    h.input(1, b"3");
    assert_eq!((selected(&h), panes(&h)), (None, 1));
}

#[test]
fn the_mouse_over_a_warning_and_a_tree_reaches_no_pane() {
    let (mut h, _rx) = killing_tree("[options]\nmouse = true\n");
    warn(&mut h, "w");
    h.state.render_dirty();
    h.input(1, b"\x1b[<0;60;10M\x1b[<0;60;10m");
    assert_eq!(h.focus_of(0).0, PaneId(0));
    assert_eq!((boxes(&h), selected(&h)), (vec!["w".to_owned()], Some(3)));
}

#[test]
fn a_prompt_over_a_warning_and_a_tree_takes_the_keys_first() {
    let (mut h, _rx) = warned_over_a_tree();
    h.state.open_float(ClientId(1), float("ok?", &[Y], None));
    let all = (Some("ok?"), vec!["w".to_owned()]);
    h.input(1, b"y");
    assert_eq!((prompt(&h), boxes(&h)), all, "inside the guard");
    h.clock.advance(ANSWER_GUARD);
    for read in [&b"\x1b[200~y\x1b[201~"[..], b"\x02c", b"k", b"\r"] {
        h.input(1, read);
        assert_eq!((prompt(&h), boxes(&h)), all, "{read:?}");
    }
    h.input(1, b"y");
    assert_eq!((prompt(&h), boxes(&h)), (None, vec!["w".to_owned()]));
    h.input(1, b"k");
    assert_eq!(boxes(&h), [""; 0], "the next key is the warning's");
    h.input(1, b"k");
    assert_eq!((selected(&h), panes(&h)), (Some(3), 2), "the tree pauses");
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"k");
    assert_eq!(selected(&h), Some(2), "then the keys are the tree's");
    assert_eq!((windows(&h), h.typed(0)), (1, vec![]));
}

// What a frame shows.

#[test]
fn the_cursor_and_paste_mode_change_only_under_a_box_that_takes_input() {
    let (mut h, _rx) = showing("");
    let grid = frame(&mut h);
    assert!(grid.cursor.visible && !grid.modes.bracketed_paste);
    warn(&mut h, "w");
    let grid = frame(&mut h);
    assert!(!grid.cursor.visible && grid.modes.bracketed_paste);
    h.input(1, b"x");
    let grid = frame(&mut h);
    assert!(grid.cursor.visible && !grid.modes.bracketed_paste);
}

#[test]
fn a_box_is_drawn_over_a_tree_and_a_line_and_under_a_prompt() {
    let (mut h, _rx) = viewing("[options.message]\nposition = \"center\"\n");
    h.input(1, b"\x02w");
    let line = Notice {
        kind: MessageType::Line,
        ..h.state.text_notice("-".repeat(80))
    };
    h.state.show_notice(ClientId(1), line).unwrap();
    h.show_message(1, &"m\n".repeat(21));
    let rect = place(&h);
    assert_eq!((rect.row, rect.rows), (0, 24), "it covers the bottom row");
    assert!(h.frame_row(1, 0).contains(" Message "), "over the tree");
    let bottom = h.frame_row(1, 23);
    assert!(
        bottom.starts_with("--") && bottom.contains("╰"),
        "{bottom:?}"
    );

    h.input(1, b"q");
    open_prompt(&mut h);
    let row = h.state.clients[&ClientId(1)].boxes.shown().unwrap();
    let row = row.panel.rect.row;
    assert!(h.frame_row(1, row).contains(" Rename "));
    assert!(frame(&mut h).cursor.visible, "after the prompt's text");
}

/// A configuration without a status bar, whose messages go at `position`
/// and stay until a key.
fn without_bar(position: &str) -> String {
    format!(
        "[options]\nstatus = \"off\"\n[options.message]\nposition = \"{position}\"\ndisplay-time = 0\n"
    )
}

/// Shows client 1 the warning `text` as a line.
fn warn_on_the_line(h: &mut Harness, text: &str) {
    let warning = Notice {
        kind: MessageType::Line,
        lasts: None,
        ..h.state.text_notice(text.to_owned())
    };
    h.state
        .show_in_layer(ClientId(1), warning, MessageLayer::Warning)
        .unwrap();
}

/// Shows client 1 the message `hi` in a box, and asserts that the box
/// reaches row `last` and that the row still shows the warning `text`, cut
/// at the client's width.
fn assert_warning_over_a_new_box(h: &mut Harness, last: u16, text: &str) {
    h.show_message(1, "hi");
    let rect = place(h);
    assert_eq!(rect.row + rect.rows, last + 1, "the box reaches the line");
    let row = h.frame_row(1, last);
    assert!(text.starts_with(row.trim_end()), "{row:?}");
    assert_ne!(row.trim_end(), "");
}

#[test]
fn a_warning_line_is_drawn_over_a_box_on_the_bottom_row() {
    let (mut h, _rx) = viewing(&without_bar("bottom"));
    let text = "w".repeat(80);
    warn_on_the_line(&mut h, &text);
    assert_warning_over_a_new_box(&mut h, 23, &text);
}

#[test]
fn a_warning_that_never_fitted_a_box_is_drawn_over_a_centred_one() {
    let bar = "[options.message]\nposition = \"center\"\n";
    for toml in [without_bar("center").as_str(), bar] {
        let small = Size::new(20, 3);
        let (mut h, _rx) = Harness::viewing_configured(config_from(toml), INPUT_BACKLOG, small);
        let text = "w".repeat(200);
        warn(&mut h, &text);
        assert_eq!(boxes(&h), [""; 0], "no room for its box");
        assert_warning_over_a_new_box(&mut h, 2, &text);
        let entries = &h.state.clients[&ClientId(1)].offsets.shown(false).entries;
        assert_eq!(entries, &[], "the line covers the whole bar");
    }
}

#[test]
fn a_warning_a_resize_put_on_the_line_is_drawn_over_a_box() {
    let (mut h, _rx) = viewing(&without_bar("bottom"));
    let text = "w".repeat(200);
    warn(&mut h, &text);
    assert_eq!(boxes(&h).len(), 1);
    h.resize(1, Size::new(20, 5)).unwrap();
    assert_eq!(boxes(&h), [""; 0]);
    assert_warning_over_a_new_box(&mut h, 4, &text);
}

#[test]
fn an_ordinary_line_without_a_time_limit_stays_under_a_box() {
    let (mut h, _rx) = viewing(&without_bar("bottom"));
    let line = MessageOverrides {
        kind: Some(MessageType::Line),
        ..MessageOverrides::default()
    };
    show_with(&mut h, line);
    h.show_message(1, "hi");
    let row = h.frame_row(1, 23);
    assert!(row.starts_with("hi") && row.contains('╰'), "{row:?}");
}

#[test]
fn a_prompt_is_drawn_over_a_warning_line() {
    let prompt_below = "[options.prompt]\nposition = \"bottom\"\n";
    let (mut h, _rx) = viewing(&format!("{}{prompt_below}", without_bar("top")));
    warn_on_the_line(&mut h, &"w".repeat(80));
    open_prompt(&mut h);
    let row = h.frame_row(1, 23);
    assert!(row.starts_with('w') && row.contains('╰'), "{row:?}");
}

#[test]
fn a_centred_box_over_the_status_bar_hides_its_entries_from_the_mouse() {
    let (mut h, _rx) = viewing(
        "[options]\nwindow-status-format = \"#I:w\"\nwindow-status-current-format = \"#I:w*\"\n[options.message]\nposition = \"center\"\n",
    );
    let entries = |h: &mut Harness| -> Vec<StatusEntry> {
        h.state.render_dirty();
        h.state.clients[&ClientId(1)]
            .offsets
            .shown(false)
            .entries
            .clone()
    };
    let entry = StatusEntry {
        cols: 4..8,
        window: WindowId(0),
    };
    assert_eq!(entries(&mut h), std::slice::from_ref(&entry));
    h.show_message(1, &format!("{}{}", "x\n".repeat(21), "x".repeat(70)));
    assert_eq!(place(&h).rows, 24);
    let left = entries(&mut h);
    let covered = place(&h).col..place(&h).col + place(&h).cols;
    assert_ne!(left, [entry]);
    assert!(
        left.iter()
            .all(|e| e.cols.end <= covered.start || e.cols.start >= covered.end),
        "{left:?} under {covered:?}"
    );
}

// Overrides for one message.

/// Shows client 1 `hi` with `overrides`, as a person asks for it.
fn show_with(h: &mut Harness, overrides: MessageOverrides) {
    let show = Command::DisplayMessage {
        client: ClientId(1),
        text: "hi".into(),
        overrides,
    };
    h.run(human(1), show).unwrap();
}

#[test]
fn one_message_can_be_a_line_where_messages_are_boxes() {
    let (mut h, _rx) = viewing("");
    let line = MessageOverrides {
        kind: Some(MessageType::Line),
        position: Some(BoxPosition::Top),
        ..MessageOverrides::default()
    };
    show_with(&mut h, line);
    assert_new_line(&h);
    h.show_message(1, "next");
    assert_eq!(boxes(&h), ["next"]);
}

#[test]
fn one_message_can_be_a_box_where_messages_are_lines() {
    let (mut h, _rx) = viewing(LINE);
    let boxed = MessageOverrides {
        kind: Some(MessageType::Box),
        ..MessageOverrides::default()
    };
    show_with(&mut h, boxed);
    assert_eq!(boxes(&h), ["hi"]);
    let rect = place(&h);
    assert_eq!((rect.row, rect.col + rect.cols), (0, 80));
    assert_eq!(row_message(&h), None);
    h.show_message(1, "next");
    assert_eq!(boxes(&h), ["hi"]);
    assert_eq!(row_message(&h).as_deref(), Some("next"));
}

#[test]
fn one_message_can_go_somewhere_else() {
    let (configured, _rx) = showing("[options.message]\nposition = \"bottom-left\"\n");
    let (mut h, _rx) = viewing("");
    let moved = MessageOverrides {
        position: Some(BoxPosition::BottomLeft),
        ..MessageOverrides::default()
    };
    show_with(&mut h, moved);
    assert_eq!(place(&h), place(&configured));
    assert_eq!(due(&h), Some(h.state.now() + DISPLAY_TIME));
    h.show_message(1, "hi");
    let places = h.state.notice_places(ClientId(1));
    assert_eq!(places[0], place(&configured));
    assert_eq!(places[1].row, 0);
}

#[test]
fn one_message_can_last_another_time() {
    let lasting = |lasts| MessageOverrides {
        lasts: Some(lasts),
        ..MessageOverrides::default()
    };
    let (mut h, _rx) = viewing("");
    show_with(&mut h, lasting(None));
    assert_eq!(due(&h), None);
    h.input(1, b"x");
    assert_eq!(boxes(&h), [""; 0]);
    assert_eq!(h.typed(0).concat(), b"x");
    h.show_message(1, "hi");
    assert_eq!(due(&h), Some(h.state.now() + DISPLAY_TIME));

    let (mut h, _rx) = viewing(UNTIMED);
    let five = Duration::from_secs(5);
    show_with(&mut h, lasting(Some(five)));
    assert_eq!(due(&h), Some(h.state.now() + five));
    h.show_message(1, "hi");
    assert_eq!(boxes(&h), ["hi", "hi"]);
    assert_eq!(due(&h), Some(h.state.now() + five));
}

#[test]
fn a_bound_message_is_shown_as_its_flags_say() {
    let bound = "[root-bindings]\nF6 = \"display-message -T line -d 0 '#S'\"\n";
    let (mut h, _rx) = viewing(bound);
    h.input(1, b"\x1b[17~");
    assert_eq!(boxes(&h), [""; 0]);
    assert_eq!(row_message(&h).as_deref(), Some("a"));
    assert_eq!(due(&h), None);
}

// What a message asks the pane's program.

#[test]
fn a_message_reads_only_the_directory_when_its_format_shows_only_that() {
    let bound = "[root-bindings]\nF6 = \"display-message '#{pane_current_path}'\"\n";
    let (mut h, _rx) = viewing(bound);
    h.foreground.set_directory("/srv");
    let counts = |h: &Harness| (h.foreground.directory_lookups(), h.foreground.lookups());
    let (directories, commands) = counts(&h);
    h.input(1, b"\x1b[17~");
    assert_eq!(boxes(&h), ["/srv"]);
    assert_eq!(counts(&h), (directories + 1, commands));
}
