//! Tests of drawing `choose-tree`'s tree.

use std::time::Duration;

use flummux_protocol::{Attrs, CellWidth, ServerMessage, Size};

use crate::bindings::{Binding, parse_args};
use crate::command::{Axis, Command};
use crate::floating::tree::{Collapsed, Item, TreeView};
use crate::model::{ClientId, PaneAgent, PaneExit, PaneId, SessionId, WindowId};
use crate::outbox::OutboxReceiver;
use crate::settings::ServerConfig;
use crate::state::harness::{Harness, INPUT_BACKLOG, Painted, drain, human};
use crate::state::naming::RENAME_DELAY;
use crate::testing::config_from;

mod activity;
mod agents;
mod preview;

/// Client 1 viewing session `a` (`$0`) at `size`, run by `config` with
/// the status bar off, so the tree fills the screen, with every pane
/// running `sh`.
fn viewing(mut config: ServerConfig, size: Size) -> (Harness, OutboxReceiver) {
    config.status.position = None;
    let (h, rx) = Harness::viewing_configured(config, INPUT_BACKLOG, size);
    *h.foreground.lock().unwrap() = Some("sh".to_owned());
    (h, rx)
}

/// Client 1 viewing session `a` (`$0`): `@0` split into `%0` and `%1`, and
/// `@1` with `%2`; and session `b` (`$1`), `@2` with `%3`.
fn two_sessions() -> (Harness, OutboxReceiver) {
    two_sessions_with("")
}

/// [`two_sessions`], run by the configuration `toml`.
fn two_sessions_with(toml: &str) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = viewing(config_from(toml), Size::new(80, 24));
    h.split(0, Axis::LeftRight, false);
    h.new_window(0, false);
    h.create(Some("b"));
    h.settle();
    (h, rx)
}

/// [`two_sessions`], with client 2 at 80x24 viewing session `name`. The
/// receivers are the clients' outboxes, in order.
fn with_client_2_on(name: &str) -> (Harness, [OutboxReceiver; 2]) {
    let (mut h, rx) = two_sessions();
    let rx2 = h.client(2, 80, 24);
    h.attach(2, Some(name)).unwrap();
    (h, [rx, rx2])
}

/// Opens a tree without a preview on `client` as its person, from the
/// command line `choose-tree` with `args`.
fn open(h: &mut Harness, client: u64, args: &[&str]) {
    open_showing(h, client, &[&["-N"], args].concat());
}

/// Opens a tree on `client` as its person, from the command line
/// `choose-tree` with `args`.
fn open_showing(h: &mut Harness, client: u64, args: &[&str]) {
    let args: Vec<String> = std::iter::once("choose-tree")
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect();
    let Ok(Binding::ChooseTree(options)) = parse_args(&args) else {
        panic!("{args:?} is a choose-tree");
    };
    let cmd = Command::ChooseTree {
        client: ClientId(client),
        options,
    };
    h.run(human(client), cmd).unwrap();
}

/// Selects `item` in client 1's tree, which is drawn again on the next
/// frame, with the preview it opened with.
fn select(h: &mut Harness, item: Item) {
    let entry = h.state.clients.get_mut(&ClientId(1)).unwrap();
    let tree = entry.boxes.shown_tree_mut().unwrap();
    tree.view = TreeView::new(Collapsed::Nothing, item).with_preview(tree.options.preview);
    h.state.trees_stale = true;
}

/// The line on which client 1's tree has its selection.
fn selected_at(h: &mut Harness) -> usize {
    let entry = h.state.clients.get_mut(&ClientId(1)).unwrap();
    entry.boxes.shown_tree_mut().unwrap().view.selected_at()
}

/// The text of each body row of a full-screen box on `screen`, without
/// trailing blanks.
fn body(screen: &Painted) -> Vec<String> {
    let cols = usize::from(screen.size.cols);
    (1..screen.size.rows - 1)
        .map(|row| {
            let text: String = screen.row(row)[2..cols - 2].iter().map(|c| c.ch).collect();
            text.trim_end().to_owned()
        })
        .collect()
}

/// Whether every body cell of body row `line` on `screen` is in reverse.
fn reversed(screen: &Painted, line: usize) -> bool {
    let cols = usize::from(screen.size.cols);
    let row = u16::try_from(line + 1).unwrap();
    screen.row(row)[2..cols - 2]
        .iter()
        .all(|cell| cell.attrs.contains(Attrs::REVERSE))
}

/// Opens a tree without a preview with `args` on `h` and paints it.
fn painted(h: &mut Harness, rx: &mut OutboxReceiver, args: &[&str]) -> Painted {
    open(h, 1, args);
    paint(h, rx)
}

/// Client 1's screen as it is now, painted from a full frame.
fn paint(h: &mut Harness, rx: &mut OutboxReceiver) -> Painted {
    let client = h.state.clients.get_mut(&ClientId(1)).unwrap();
    client.needs_full = true;
    let mut screen = Painted::new(client.size);
    screen.take(rx, h);
    screen
}

/// Client 1 viewing session `a` with one pane, at 80x24, under a tree it
/// opened, and the screen painted.
fn a_tree_on_one_pane() -> (Harness, OutboxReceiver, Painted) {
    tree_over(viewing(config_from(""), Size::new(80, 24)))
}

/// `viewed`, a harness and its client's outbox, under a tree the client
/// opened, and the screen painted.
fn tree_over((mut h, mut rx): (Harness, OutboxReceiver)) -> (Harness, OutboxReceiver, Painted) {
    let screen = painted(&mut h, &mut rx, &[]);
    (h, rx, screen)
}

/// Shows the message `hello` on client 1 and paints it on `screen`.
fn say_hello(h: &mut Harness, rx: &mut OutboxReceiver, screen: &mut Painted) {
    h.state
        .display_message(ClientId(1), "hello".to_owned())
        .unwrap();
    screen.take(rx, h);
}

#[test]
fn the_tree_lists_sessions_windows_and_panes() {
    let (mut h, mut rx) = two_sessions();
    let screen = painted(&mut h, &mut rx, &[]);
    let lines = body(&screen);
    assert_eq!(
        lines[..9],
        [
            "(0) - a: 2 windows (attached)",
            "(1) ├─> - 0: sh*",
            "(2) │   ├─> 0: sh*",
            "(3) │   └─> 1: sh",
            "(4) └─> - 1: sh",
            "(5)     └─> 0: sh*",
            "(6) - b: 1 windows",
            "(7) └─> - 0: sh*",
            "(8)     └─> 0: sh*",
        ]
    );
    assert!(lines[9..].iter().all(String::is_empty), "{lines:?}");
}

#[test]
fn the_selected_line_is_reverse_across_the_width() {
    let (mut h, mut rx) = two_sessions();
    let screen = painted(&mut h, &mut rx, &[]);
    assert!(reversed(&screen, 2), "the client's active pane, %0");
    assert!(
        !(0..9)
            .filter(|&line| line != 2)
            .any(|line| reversed(&screen, line))
    );
}

#[test]
fn simple_border_lines_draw_ascii_glyphs() {
    let config = config_from("[options]\npane-border-lines = \"simple\"\n");
    let (mut h, mut rx) = viewing(config, Size::new(80, 24));
    h.split(0, Axis::LeftRight, false);
    let lines = body(&painted(&mut h, &mut rx, &[]));
    assert_eq!(lines[1], "(1) `-> - 0: sh*");
    assert_eq!(lines[2], "(2)     |-> 0: sh*");
    assert_eq!(lines[3], "(3)     `-> 1: sh");
}

#[test]
fn a_new_window_shows_in_the_open_tree() {
    let (mut h, mut rx, mut screen) = a_tree_on_one_pane();
    assert_eq!(body(&screen)[3], "");
    h.new_window(0, false);
    screen.take(&mut rx, &mut h);
    assert_eq!(body(&screen)[3], "(3) └─> - 1: sh");
    assert!(reversed(&screen, 2), "the selection stays on %0");
}

#[test]
fn a_renamed_session_elsewhere_shows_in_the_open_tree() {
    let (mut h, mut rx) = two_sessions();
    let mut screen = painted(&mut h, &mut rx, &[]);
    let rename = Command::RenameSession {
        session: SessionId(1),
        name: "c".to_owned(),
    };
    h.run(human(1), rename).unwrap();
    screen.take(&mut rx, &mut h);
    assert_eq!(body(&screen)[6], "(6) - c: 1 windows");
}

#[test]
fn each_line_reads_its_sessions_options() {
    let config = config_from("[user-options]\nx = \"config\"");
    let (mut h, mut rx) = viewing(config, Size::new(80, 24));
    h.create(Some("b"));
    h.settle();
    let mut screen = painted(&mut h, &mut rx, &["-F", "#{@x}"]);
    let set = Command::SetOption {
        session: SessionId(0),
        name: "@x".to_owned(),
        value: Some("own".to_owned()),
    };
    h.run(human(1), set).unwrap();
    screen.take(&mut rx, &mut h);
    let lines = body(&screen);
    assert!(
        lines[..3].iter().all(|line| line.ends_with(": own")),
        "{lines:?}"
    );
    assert!(
        lines[3..6].iter().all(|line| line.ends_with(": config")),
        "{lines:?}"
    );
}

#[test]
fn an_automatic_rename_of_a_window_not_shown_shows_in_the_open_tree() {
    let (mut h, mut rx) = two_sessions();
    let mut screen = painted(&mut h, &mut rx, &[]);
    *h.foreground.lock().unwrap() = Some("vim".to_owned());
    h.state.pane_output(PaneId(2), b"x");
    h.state.render_dirty();
    h.clock.advance(RENAME_DELAY);
    h.state.rename_due();
    screen.take(&mut rx, &mut h);
    assert_eq!(body(&screen)[4], "(4) └─> - 1: vim");
}

#[test]
fn a_program_naming_a_window_not_shown_shows_in_the_open_tree() {
    let config = config_from("[options]\nallow-rename = true\n");
    let (mut h, mut rx) = viewing(config, Size::new(80, 24));
    h.new_window(0, false);
    let mut screen = painted(&mut h, &mut rx, &[]);
    h.state.pane_output(PaneId(1), b"\x1bkedit\x1b\\");
    screen.take(&mut rx, &mut h);
    assert_eq!(body(&screen)[3], "(3) └─> - 1: edit");
}

/// Client 1 viewing `@0` with `%0` under a tree it opened with `args`,
/// run by the options `toml`, and `@1` with `%1` not on show.
fn a_tree_over_a_window_not_shown(toml: &str, args: &[&str]) -> (Harness, OutboxReceiver, Painted) {
    let (mut h, mut rx) = viewing(config_from(toml), Size::new(80, 24));
    h.new_window(0, false);
    let screen = painted(&mut h, &mut rx, args);
    (h, rx, screen)
}

#[test]
fn a_title_set_in_a_window_not_shown_shows_in_the_open_tree() {
    let (mut h, mut rx, mut screen) = a_tree_over_a_window_not_shown("", &["-F", "#{pane_title}"]);
    h.state.pane_output(PaneId(1), b"\x1b]2;build\x07");
    screen.take(&mut rx, &mut h);
    assert_eq!(body(&screen)[4], "(4)     └─> 0: build");
}

/// Draws what is dirty and asserts that the client whose outbox is `rx` is
/// sent no frame.
fn assert_no_frame(h: &mut Harness, rx: &mut OutboxReceiver) {
    h.state.render_dirty();
    let frames = drain(rx);
    assert!(
        !frames
            .iter()
            .any(|msg| matches!(msg, ServerMessage::Frame(_))),
        "{frames:?}"
    );
}

#[test]
fn history_in_a_window_not_shown_shows_in_a_tree_that_reads_it() {
    let (mut h, mut rx, mut screen) =
        a_tree_over_a_window_not_shown("", &["-F", "#{history_size}"]);
    h.state
        .pane_output(PaneId(1), "x\r\n".repeat(30).as_bytes());
    screen.take(&mut rx, &mut h);
    assert_eq!(body(&screen)[4], "(4)     └─> 0: 7");
}

#[test]
fn history_in_a_window_not_shown_sends_no_frame_to_a_tree_that_does_not_read_it() {
    let (mut h, mut rx, _) = a_tree_over_a_window_not_shown("", &[]);
    h.state
        .pane_output(PaneId(1), "x\r\n".repeat(30).as_bytes());
    assert_no_frame(&mut h, &mut rx);
}

#[test]
fn a_use_of_another_session_shows_in_a_tree_that_reads_it() {
    let (mut h, mut rx) = two_sessions();
    let mut screen = painted(&mut h, &mut rx, &["-F", "#{session_activity}"]);
    assert_eq!(body(&screen)[6], "(6) - b: 1700000000");
    h.clock.advance(Duration::from_secs(60));
    h.state.mark_active(SessionId(1));
    screen.take(&mut rx, &mut h);
    assert_eq!(body(&screen)[6], "(6) - b: 1700000060");
}

#[test]
fn a_use_of_another_session_sends_no_frame_to_a_tree_that_does_not_read_it() {
    let (mut h, mut rx) = two_sessions();
    painted(&mut h, &mut rx, &[]);
    h.clock.advance(Duration::from_secs(60));
    h.state.mark_active(SessionId(1));
    assert_no_frame(&mut h, &mut rx);
}

/// Asserts that when `change` happens, after `before`, under client 1's tree
/// with the default lines and client 2's opened with `args`, only client 2 is
/// sent a frame.
fn assert_only_the_tree_that_reads_it_is_drawn(
    args: &[&str],
    before: fn(&mut Harness),
    change: fn(&mut Harness),
) {
    let (mut h, [mut rx, mut rx2]) = with_client_2_on("a");
    before(&mut h);
    open(&mut h, 1, &[]);
    open(&mut h, 2, args);
    h.state.render_dirty();
    drain(&mut rx);
    drain(&mut rx2);
    change(&mut h);
    assert_no_frame(&mut h, &mut rx);
    assert!(
        drain(&mut rx2)
            .iter()
            .any(|msg| matches!(msg, ServerMessage::Frame(_))),
        "{args:?} changed"
    );
}

#[test]
fn a_tree_that_reads_more_has_no_other_tree_drawn_again() {
    let nothing: fn(&mut Harness) = |_| {};
    assert_only_the_tree_that_reads_it_is_drawn(&["-F", "#{session_activity}"], nothing, |h| {
        h.clock.advance(Duration::from_secs(60));
        h.state.mark_active(SessionId(1));
    });
    assert_only_the_tree_that_reads_it_is_drawn(&["-F", "#{history_size}"], nothing, |h| {
        h.state
            .pane_output(PaneId(3), "x\r\n".repeat(30).as_bytes());
    });
    for format in ["#{pane_agent_state}", "#{window_agent_state}"] {
        assert_only_the_tree_that_reads_it_is_drawn(&["-F", format], nothing, |h| {
            h.state.pane_mut(PaneId(3)).unwrap().agent = Some(PaneAgent::new(0));
        });
    }
}

#[test]
fn a_pane_dying_in_a_window_not_shown_shows_in_the_open_tree() {
    let toml = "[options]\nremain-on-exit = \"on\"\n";
    let (mut h, mut rx, mut screen) = a_tree_over_a_window_not_shown(toml, &["-F", "#{pane_dead}"]);
    h.state.process_exited(PaneId(1), PaneExit::Status(1));
    screen.take(&mut rx, &mut h);
    assert_eq!(body(&screen)[4], "(4)     └─> 0: 1");
}

#[test]
fn a_client_leaving_another_session_shows_in_the_open_tree() {
    let (mut h, [mut rx, _rx2]) = with_client_2_on("b");
    let mut screen = painted(&mut h, &mut rx, &[]);
    assert_eq!(body(&screen)[6], "(6) - b: 1 windows (attached)");
    h.state.remove_client(ClientId(2));
    screen.take(&mut rx, &mut h);
    assert_eq!(body(&screen)[6], "(6) - b: 1 windows");
}

#[test]
fn a_killed_selected_item_moves_the_selection() {
    let (mut h, mut rx) = two_sessions();
    let mut screen = painted(&mut h, &mut rx, &[]);
    select(&mut h, Item::Pane(PaneId(1)));
    screen.take(&mut rx, &mut h);
    h.run(human(1), Command::KillPane { pane: PaneId(1) })
        .unwrap();
    screen.take(&mut rx, &mut h);
    assert_eq!(selected_at(&mut h), 3, "the same line, now @1's");
    assert!(reversed(&screen, 3));
    select(&mut h, Item::Pane(PaneId(3)));
    screen.take(&mut rx, &mut h);
    h.run(
        human(1),
        Command::KillSession {
            session: SessionId(1),
        },
    )
    .unwrap();
    screen.take(&mut rx, &mut h);
    assert_eq!(selected_at(&mut h), 4, "the last line, %2's");
    assert_eq!(body(&screen)[4], "(4)     └─> 0: sh*");
    assert!(reversed(&screen, 4));
}

/// Client 1 viewing session `a` at 80x10, with 30 windows of one pane each.
fn thirty_windows() -> (Harness, OutboxReceiver) {
    with_windows(30, Size::new(80, 10))
}

/// Client 1 viewing session `a` at `size`, with `count` windows of one pane
/// each.
fn with_windows(count: usize, size: Size) -> (Harness, OutboxReceiver) {
    let (mut h, rx) = viewing(config_from(""), size);
    for _ in 1..count {
        h.new_window(0, false);
    }
    (h, rx)
}

#[test]
fn a_tree_probes_only_what_its_format_shows() {
    let (mut h, mut rx) = two_sessions();
    h.foreground.set_directory("/srv/a\x1bb");
    let mut screen = painted(&mut h, &mut rx, &[]);
    assert_eq!(h.foreground.directory_lookups(), 0);
    let named = h.foreground.lookups();
    open(&mut h, 1, &["-F", "#{?pane_format,#{pane_current_path},}"]);
    screen.take(&mut rx, &mut h);
    assert_eq!(body(&screen)[2], "(2) │   ├─> 0: /srv/a b");
    assert!(h.foreground.directory_lookups() > 0);
    assert_eq!(h.foreground.lookups(), named);
}

#[test]
fn a_tree_reads_directories_only_for_the_lines_on_screen() {
    let (mut h, mut rx) = thirty_windows();
    painted(&mut h, &mut rx, &["-F", "#{pane_current_path}"]);
    let lookups = h.foreground.directory_lookups();
    assert!((1..30).contains(&lookups), "{lookups}");
}

#[test]
fn the_tree_scrolls_to_the_selection() {
    let (mut h, mut rx) = thirty_windows();
    let mut screen = painted(&mut h, &mut rx, &[]);
    assert!(body(&screen)[0].starts_with("(0)   - a: 30 windows"));
    select(&mut h, Item::Pane(PaneId(29)));
    screen.take(&mut rx, &mut h);
    let lines = body(&screen);
    assert_eq!(lines[7], "          └─> 0: sh*", "{lines:?}");
    assert!(reversed(&screen, 7));
}

#[test]
fn a_format_error_shows_in_its_row() {
    let config = config_from("[user-options]\nloop = \"#{E:@loop}\"\n");
    let (mut h, mut rx) = viewing(config, Size::new(80, 24));
    let lines = body(&painted(
        &mut h,
        &mut rx,
        &["-F", "#{?pane_format,#{E:@loop},ok}"],
    ));
    assert_eq!(
        lines[..3],
        [
            "(0) - a: ok",
            "(1) └─> - 0: ok",
            "(2)     └─> 0: E: expansions nested more than 8 deep",
        ]
    );
}

#[test]
fn control_characters_in_a_name_draw_as_spaces() {
    let (mut h, mut rx) = viewing(config_from(""), Size::new(80, 24));
    *h.foreground.lock().unwrap() = Some("a\x1b[31mb\x07".to_owned());
    let screen = painted(&mut h, &mut rx, &[]);
    assert!(screen.cells.iter().all(|cell| !cell.ch.is_control()));
    assert_eq!(body(&screen)[2], "(2)     └─> 0: a [31mb *");
}

#[test]
fn a_narrow_screen_cuts_a_line_without_splitting_a_wide_character() {
    let (mut h, mut rx) = viewing(config_from(""), Size::new(16, 5));
    let rename = Command::RenameSession {
        session: SessionId(0),
        name: "x日本語".to_owned(),
    };
    h.run(human(1), rename).unwrap();
    let screen = painted(&mut h, &mut rx, &[]);
    let row = screen.row(1);
    let wide = row.iter().filter(|c| c.width == CellWidth::Wide).count();
    assert_eq!(wide, 2, "日 and 本 fit; 語 does not");
    assert_ne!(row[13].width, CellWidth::Wide);
}

#[test]
fn a_message_shows_over_the_tree() {
    let config = config_from("[options.message]\ntype = \"line\"\n");
    let (mut h, mut rx, mut screen) = tree_over(viewing(config, Size::new(80, 24)));
    say_hello(&mut h, &mut rx, &mut screen);
    assert!(screen.row_text(23).starts_with("hello"));
}

/// Client 1 viewing session `a` at 80x24 with the status bar at
/// `position` and messages shown as a line, under a tree it opened, and the
/// screen painted.
fn a_tree_with_the_bar(position: &str) -> (Harness, OutboxReceiver, Painted) {
    let config = config_from(&format!(
        "[options]\nstatus-position = \"{position}\"\nmessage.type = \"line\"\n"
    ));
    tree_over(Harness::viewing_configured(
        config,
        INPUT_BACKLOG,
        Size::new(80, 24),
    ))
}

#[test]
fn a_tree_leaves_the_bar_s_row_and_a_message_takes_it() {
    for (position, bar, top, bottom) in [("bottom", 23, 0, 22), ("top", 0, 1, 23)] {
        let (mut h, mut rx, mut screen) = a_tree_with_the_bar(position);
        let framed = |screen: &Painted| {
            screen.row_text(top).contains("choose-tree")
                && screen.row_text(bottom).contains("Enter chooses, q quits")
        };
        assert!(framed(&screen), "{position}");
        assert!(screen.row_text(top + 1).contains("(0) - a: 1 windows"));
        assert!(screen.row_text(bar).starts_with("[a] 0:"), "{position}");
        say_hello(&mut h, &mut rx, &mut screen);
        assert!(screen.row_text(bar).starts_with("hello"), "{position}");
        assert!(framed(&screen), "{position}");
    }
}
