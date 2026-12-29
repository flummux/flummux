use std::path::{Path, PathBuf};
use std::time::Duration;

use flummux_config::{Config, MessageType, Options, Status, StatusPosition, WindowSize};
use flummux_protocol::{Attrs, ReportedState, ServerMessage, Size};

use super::*;
use crate::command::{Axis, Command, WindowTarget};
use crate::format::{MAX_STEPS, Span, sample_time};
use crate::job::JobStart;
use crate::keys::{Button, Mods, MouseEvent, MouseKind};
use crate::model::{Buttons, ClientId, Grab, PaneId, WindowId};
use crate::outbox::OutboxReceiver;
use crate::render::{compose, parse_style};
use crate::settings::ServerConfig;
use crate::state::harness::{CWD, Harness, INPUT_BACKLOG, PaneRequest, drain, human};
use crate::state::naming::RENAME_DELAY;
use crate::state::{Effect, StatusReport, StatusWork};
use crate::testing::config_from;

fn text(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

fn line_of(h: &Harness) -> StatusLine {
    h.state.status_line(SessionId(0)).unwrap().line
}

fn entries(line: &StatusLine) -> Vec<String> {
    line.windows.iter().map(|entry| text(entry)).collect()
}

/// The names of session `$0`'s windows, by index.
fn names(h: &Harness) -> Vec<String> {
    let mut windows: Vec<_> = h.session(0).windows.values().collect();
    windows.sort_by_key(|window| window.index);
    windows.iter().map(|window| window.name.clone()).collect()
}

#[test]
fn the_line_names_the_window_of_each_entry() {
    let (mut h, _rx) = Harness::viewing_options(|_| {});
    let (one, _) = h.new_window(0, false);
    let (two, _) = h.new_window(0, false);
    let line = h.state.status_line(SessionId(0)).unwrap();
    assert_eq!(line.windows, [WindowId(0), one, two]);
    assert_eq!(line.line.windows.len(), 3);
}

#[test]
fn the_default_bar_names_the_session_and_its_window() {
    let (h, _rx) = Harness::viewing_options(|_| {});
    let line = line_of(&h);
    assert_eq!(text(&line.left), "[a] ");
    let [name] = &names(&h)[..] else {
        panic!("one window");
    };
    assert_eq!(entries(&line), [format!("0:{name}*")]);
    assert_eq!(line.current, Some(0));
}

#[test]
fn windows_are_listed_by_index_with_the_current_one_marked() {
    let (mut h, _rx) = Harness::viewing_options(|o| {
        o.window_status_current_format = "<#I>".into();
    });
    h.new_window(0, false);
    h.new_window(0, false);
    let select = Command::SelectWindow {
        session: SessionId(0),
        target: WindowTarget::Index(1),
    };
    h.run(human(1), select).unwrap();
    let names = names(&h);
    let line = line_of(&h);
    assert_eq!(
        entries(&line),
        [
            format!("0:{}-", names[0]),
            "<1>".to_owned(),
            format!("2:{} ", names[2])
        ]
    );
    assert_eq!(line.current, Some(1));
}

#[test]
fn left_and_right_use_the_active_pane() {
    let (mut h, _rx) = Harness::viewing_options(|o| {
        o.status_left = "#{pane_id}<".into();
        o.status_right = "#{pane_id}".into();
    });
    h.split(0, Axis::LeftRight, true);
    let line = line_of(&h);
    assert_eq!(text(&line.left), "%1<");
    assert_eq!(text(&line.right), "%1");
}

#[test]
fn outside_text_with_format_characters_is_drawn_as_text() {
    for (format, shown) in [
        ("#T", "#[fg=red]#{pane_id}"),
        ("#{pane_current_path}", "/#[fg=red]#{pane_id}"),
    ] {
        let (mut h, _rx) = Harness::viewing_options(|o| o.status_right = format.into());
        h.state
            .pane_output(PaneId(0), b"\x1b]2;#[fg=red]#{pane_id}\x07");
        h.foreground.set_directory("/#[fg=red]#{pane_id}");
        let line = line_of(&h);
        assert_eq!(text(&line.right), shown);
        let style = h.state.config.status.style;
        assert!(line.right.iter().all(|span| span.style == style));
    }
}

/// A configuration whose bar expands the user option `inner` through another
/// one.
fn bar_through_options(inner: &str) -> ServerConfig {
    let toml = format!(
        "[options]\nstatus-right = \"#{{E:@outer}}\"\n\
         [user-options]\nouter = \"#{{E:@inner}}\"\ninner = \"{inner}\"\n"
    );
    config_from(&toml)
}

#[test]
fn the_bar_reads_directories_only_when_it_reaches_the_variable() {
    let config = bar_through_options("#S");
    let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
    h.foreground.set_directory("/srv");
    assert_eq!(text(&line_of(&h).right), "a");
    assert_eq!(h.foreground.directory_lookups(), 0);
    h.state
        .apply_config(bar_through_options("#{pane_current_path}"));
    assert_eq!(text(&line_of(&h).right), "/srv");
    assert!(h.foreground.directory_lookups() > 0);
}

#[test]
fn a_failed_part_shows_its_error() {
    let (h, _rx) = Harness::viewing_config(|c| {
        c.user_options.insert("x".into(), "#{E:@x}".into());
        c.options.status_left = "#{E:@x}".into();
    });
    let line = line_of(&h);
    assert_eq!(text(&line.left), "E: expansions nested more than 8 deep");
    assert_eq!(line.left[0].style, h.state.config.status.style);
    assert_eq!(text(&line.separator), " ");
}

#[test]
fn the_parts_share_one_budget() {
    let (mut h, _rx) = Harness::viewing_config(|c| {
        c.user_options.insert("a".into(), "#{E:@b}".repeat(140));
        c.user_options.insert("b".into(), "#{E:@c}".repeat(140));
        c.user_options.insert("c".into(), String::new());
        for format in [
            &mut c.options.status_left,
            &mut c.options.window_status_format,
            &mut c.options.window_status_current_format,
        ] {
            *format = "#{E:@a}".into();
        }
        c.options.status_right = "right".into();
    });
    h.new_window(0, false);
    h.new_window(0, false);
    let line = line_of(&h);
    let one = format!("format takes more than {MAX_STEPS} steps to expand");
    assert_eq!(text(&line.left), one);
    assert_eq!(entries(&line), [one.clone(), one.clone(), one]);
    let spent = "format expansions take more steps together than their budget";
    assert_eq!(text(&line.separator), spent);
    assert_eq!(text(&line.right), spent);
}

#[test]
fn the_bar_is_off_with_status_off() {
    let (h, _rx) = Harness::viewing_options(|o| o.status = Status::Off);
    assert_eq!(h.state.status_line(SessionId(0)), None);
}

#[test]
fn a_command_marks_the_bar_stale_and_a_rename_redraws_it() {
    let (mut h, mut rx) = Harness::viewing_options(|_| {});
    h.state.render_dirty();
    drain(&mut rx);
    let rename = Command::RenameWindow {
        window: WindowId(0),
        name: "renamed".into(),
    };
    h.run(human(1), rename).unwrap();
    assert!(h.state.status.stale);
    h.state.render_dirty();
    assert!(!h.state.status.stale);
    assert_eq!(
        entries(&h.state.status.lines[&SessionId(0)].line),
        ["0:renamed*"]
    );
    let sent = drain(&mut rx);
    assert!(
        sent.iter().any(|m| matches!(m, ServerMessage::Frame(_))),
        "{sent:?}"
    );
}

#[test]
fn the_bar_reads_its_sessions_own_options() {
    let (mut h, _rx) = Harness::viewing_config(|c| {
        c.user_options.insert("x".into(), "config".into());
        c.options.status_left = "#{@x}|#{E:@x}".into();
    });
    assert_eq!(text(&line_of(&h).left), "config|config");
    let set = Command::SetOption {
        session: SessionId(0),
        name: "@x".into(),
        value: Some("#(touch x)#{pane_current_path}".into()),
    };
    h.run(human(1), set).unwrap();
    h.state.render_dirty();
    assert_eq!(
        text(&h.state.status.lines[&SessionId(0)].line.left),
        "#(touch x)#{pane_current_path}|#(touch x)#{pane_current_path}"
    );
    assert_eq!(runs(&mut h), Vec::<String>::new());
    assert_eq!(h.foreground.directory_lookups(), 0);
}

#[test]
fn an_automatic_rename_on_its_deadline_redraws_the_bar() {
    let (mut h, mut rx) = Harness::viewing_options(|_| {});
    *h.foreground.lock().unwrap() = Some("vim".into());
    h.state.pane_output(PaneId(0), b"x");
    h.state.render_dirty();
    drain(&mut rx);
    h.clock.advance(RENAME_DELAY);
    h.state.rename_due();
    h.state.render_dirty();
    assert_eq!(
        entries(&h.state.status.lines[&SessionId(0)].line),
        ["0:vim*"]
    );
    let sent = drain(&mut rx);
    assert!(
        sent.iter().any(|m| matches!(m, ServerMessage::Frame(_))),
        "{sent:?}"
    );
    h.state.pane_output(PaneId(0), b"x");
    h.state.render_dirty();
    h.clock.advance(RENAME_DELAY);
    h.state.rename_due();
    assert!(!h.state.status.stale, "the same name changes nothing");
}

#[test]
fn a_program_naming_a_hidden_window_redraws_the_bar() {
    let (mut h, _rx) = Harness::viewing_options(|o| o.allow_rename = true);
    let (_, pane) = h.new_window(0, false);
    h.state.render_dirty();
    h.state.pane_output(pane, b"\x1bkhidden\x1b\\");
    h.state.render_dirty();
    let line = entries(&h.state.status.lines[&SessionId(0)].line);
    assert!(line[1].starts_with("1:hidden"), "{line:?}");
    h.state.pane_output(pane, b"\x1bkhidden\x1b\\");
    assert!(!h.state.status.stale, "the same name changes nothing");
}

/// Whether the client whose outbox is `rx` was sent a frame since the last
/// look.
fn sent_a_frame(rx: &mut OutboxReceiver) -> bool {
    drain(rx)
        .iter()
        .any(|msg| matches!(msg, ServerMessage::Frame(_)))
}

/// Client 1 viewing window 0 of session `a`, under a bar whose entry for
/// every other window is `format`, with window 1 not on show. The bar reads a
/// directory each time it is expanded, so that a test can count the times.
/// Returns window 1's pane.
fn a_bar_over_a_window_not_shown(format: &str) -> (Harness, OutboxReceiver, PaneId) {
    let (mut h, mut rx) = Harness::viewing_options(|o| {
        o.status_interval = 0;
        o.status_right = "#{pane_current_path}".into();
        o.window_status_format = format.into();
    });
    let (_, pane) = h.new_window(0, false);
    h.state.render_dirty();
    drain(&mut rx);
    (h, rx, pane)
}

/// Has `pane` print `output`, draws, and returns whether the bar was expanded
/// again.
fn expands_after(h: &mut Harness, pane: PaneId, output: &[u8]) -> bool {
    expands_when(h, |h| h.state.pane_output(pane, output))
}

/// Has `change` happen, draws, and returns whether the bar was expanded
/// again.
fn expands_when(h: &mut Harness, change: impl FnOnce(&mut Harness)) -> bool {
    let before = h.foreground.directory_lookups();
    change(h);
    h.state.render_dirty();
    h.foreground.directory_lookups() != before
}

#[test]
fn a_title_set_in_a_window_not_shown_redraws_the_bar() {
    let (mut h, mut rx, pane) = a_bar_over_a_window_not_shown("#I:#{pane_title}");
    assert!(expands_after(&mut h, pane, b"\x1b]2;build\x07"));
    let line = entries(&h.state.status.lines[&SessionId(0)].line);
    assert_eq!(line[1], "1:build");
    assert!(sent_a_frame(&mut rx));
    for same in [
        &b"\x1b]2;build\x07"[..],
        b"\x1b]2;x\x07\x1b]2;build\x07",
        b"text",
    ] {
        assert!(!expands_after(&mut h, pane, same), "{same:?}");
        assert!(!sent_a_frame(&mut rx), "{same:?}");
    }
    assert!(expands_after(&mut h, pane, b"\x1b[?2026h\x1b]2;held\x07"));
}

#[test]
fn a_title_the_bar_does_not_show_does_not_expand_it() {
    const TITLE: &[u8] = b"\x1b]2;build\x07";
    let (mut h, _rx, pane) = a_bar_over_a_window_not_shown("#I:#W");
    assert!(
        !expands_after(&mut h, pane, TITLE),
        "no title in the format"
    );

    let (mut h, _rx, pane) = a_bar_over_a_window_not_shown("#T");
    let inactive = h.split(pane.0, Axis::LeftRight, false);
    h.create(Some("b"));
    let (_, detached) = h.new_window(1, false);
    h.state.render_dirty();
    assert!(
        !expands_after(&mut h, inactive, TITLE),
        "not the window's active pane"
    );
    assert!(
        !expands_after(&mut h, detached, TITLE),
        "no client on its session"
    );
    assert!(expands_after(&mut h, pane, TITLE));
}

/// Client 1 as [`a_bar_over_a_window_not_shown`] has it, with client 2
/// connected and silent. Returns window 1's pane, then client 2's outbox.
fn a_bar_and_an_agent_to_come(format: &str) -> (Harness, OutboxReceiver, PaneId, OutboxReceiver) {
    let (mut h, rx, pane) = a_bar_over_a_window_not_shown(format);
    let agent = h.client(2, 80, 24);
    h.state.render_dirty();
    (h, rx, pane, agent)
}

/// Has client 2 say hello as the agent `claude`, started in `pane`.
fn an_agent_comes(h: &mut Harness, pane: PaneId) {
    let name = Some("claude".to_owned());
    h.state
        .register_agent(ClientId(2), Some(pane.0), name)
        .unwrap();
}

/// Has the agent in `pane` turn to `state` a second later, with no command.
fn the_agent_turns(h: &mut Harness, pane: PaneId, state: ReportedState) {
    h.clock.advance(Duration::from_secs(1));
    let agent = h.state.pane_mut(pane).unwrap().agent.as_mut().unwrap();
    agent.report(state);
    h.state.settle_agent_states();
}

/// Has `change` happen and asserts that client 1, whose outbox is `rx`, is
/// sent a bar with `entry` for window 1.
#[track_caller]
fn assert_redrawn(
    h: &mut Harness,
    rx: &mut OutboxReceiver,
    entry: &str,
    change: impl FnOnce(&mut Harness),
) {
    assert!(expands_when(h, change), "expanded for {entry:?}");
    let line = &h.state.status.lines[&SessionId(0)].line;
    assert_eq!(entries(line)[1], entry);
    assert!(sent_a_frame(rx), "drawn for {entry:?}");
}

#[test]
fn a_change_of_state_alone_redraws_a_bar_that_names_a_variable() {
    for (format, came, works) in [
        ("#{pane_agent_state}", "unknown", "working"),
        ("#{window_agent_state}", "unknown", "working"),
        ("#{pane_agent_since}", "1700000000", "1700000001"),
    ] {
        let (mut h, mut rx, pane, _agent) = a_bar_and_an_agent_to_come(format);
        assert_redrawn(&mut h, &mut rx, came, |h| an_agent_comes(h, pane));
        assert_redrawn(&mut h, &mut rx, works, |h| {
            the_agent_turns(h, pane, ReportedState::Working);
        });
        h.state.settle_agent_states();
        assert!(!h.state.status.stale, "the same state changes nothing");
    }
}

#[test]
fn an_agent_that_leaves_is_gone_from_the_bar() {
    let (mut h, mut rx, pane, _agent) = a_bar_and_an_agent_to_come("#{pane_agent}");
    assert_redrawn(&mut h, &mut rx, "claude", |h| an_agent_comes(h, pane));
    assert_redrawn(&mut h, &mut rx, "", |h| h.state.remove_client(ClientId(2)));
}

#[test]
fn a_change_of_state_draws_nothing_for_a_bar_that_names_no_variable() {
    let (mut h, mut rx, pane, _agent) = a_bar_and_an_agent_to_come("#I:#W");
    assert!(!expands_when(&mut h, |h| an_agent_comes(h, pane)));
    assert!(!expands_when(&mut h, |h| {
        the_agent_turns(h, pane, ReportedState::Working);
    }));
    h.report(2, ReportedState::Waiting);
    h.state.render_dirty();
    assert!(!sent_a_frame(&mut rx));
}

#[test]
fn the_guides_format_colours_the_entry_of_a_window_whose_agent_waits() {
    let format = "#{?#{==:#{window_agent_state},waiting},#[bg=yellow],}\
                  #{?window_highlight_flag,#[reverse],}#I:#W#{?window_flags,#{window_flags}, }";
    let (mut h, _rx, pane, _agent) = a_bar_and_an_agent_to_come(format);
    an_agent_comes(&mut h, pane);
    let yellow = parse_style("bg=yellow").unwrap().bg;
    let marked = |h: &Harness| {
        line_of(h).windows[1]
            .iter()
            .all(|span| span.style.bg == yellow)
    };
    assert!(!marked(&h));
    the_agent_turns(&mut h, pane, ReportedState::Waiting);
    assert!(marked(&h));
}

#[test]
fn a_flagged_window_is_drawn_in_reverse_and_only_it() {
    let (mut h, _rx) = Harness::viewing_options(|_| {});
    let (_, flagged) = h.new_window(0, false);
    h.new_window(0, false);
    let highlight = Command::HighlightPane {
        pane: flagged,
        duration_ms: None,
    };
    h.run(human(1), highlight).unwrap();
    h.state.render_dirty();
    let names = names(&h);
    let frame = h.state.clients[&ClientId(1)].last_frame.as_ref().unwrap();
    let bar = &frame.cells[23 * 80..24 * 80];
    let text: String = bar.iter().map(|cell| cell.ch).collect();
    let entry = format!("1:{}^", names[1]);
    let start = text.find(&entry).unwrap();
    let end = start + entry.len();
    assert!(
        text[end..].starts_with(&format!(" 2:{} ", names[2])),
        "{text}"
    );
    let reversed: Vec<bool> = bar
        .iter()
        .map(|cell| cell.attrs.contains(Attrs::REVERSE))
        .collect();
    let expected: Vec<bool> = (0..80).map(|col| (start..end).contains(&col)).collect();
    assert_eq!(reversed, expected, "{text}");
}

#[test]
fn a_highlight_behind_the_zoomed_pane_flags_the_current_entry() {
    let (mut h, _rx) = Harness::viewing_options(|_| {});
    let hidden = h.split(0, Axis::LeftRight, false);
    h.zoom();
    let highlight = Command::HighlightPane {
        pane: hidden,
        duration_ms: None,
    };
    h.run(human(1), highlight).unwrap();
    let name = names(&h).remove(0);
    assert_eq!(entries(&line_of(&h)), [format!("0:{name}*^Z")]);
}

#[test]
fn a_detached_session_keeps_no_line() {
    let (mut h, _rx) = Harness::viewing_options(|_| {});
    h.state.render_dirty();
    assert!(h.state.status.lines.contains_key(&SessionId(0)));
    h.detach(1);
    h.state.render_dirty();
    assert!(h.state.status.lines.is_empty());
}

fn status_on() -> ServerConfig {
    ServerConfig::resolve(&Config::default(), Some("/bin/sh")).unwrap()
}

fn resolved(edit: impl FnOnce(&mut Options)) -> ServerConfig {
    let mut config = Config::default();
    edit(&mut config.options);
    ServerConfig::resolve(&config, Some("/bin/sh")).unwrap()
}

#[test]
fn panes_get_the_terminal_less_the_bar() {
    let (mut h, _rx) = Harness::viewing_options(|_| {});
    h.settle();
    assert_eq!(h.pane(0).size, Size::new(80, 23));
    assert!(
        h.requests(0)
            .contains(&PaneRequest::Resize(Size::new(80, 23)))
    );
}

#[test]
fn the_bar_is_on_the_bottom_row() {
    let (mut h, _rx) = Harness::viewing_options(|_| {});
    let row = h.frame_row(1, 23);
    assert!(row.starts_with("[a] 0:"), "{row:?}");
}

#[test]
fn a_top_bar_is_on_the_first_row() {
    let (mut h, _rx) = Harness::viewing_options(|o| o.status_position = StatusPosition::Top);
    h.state.pane_output(PaneId(0), b"x");
    let bar = h.frame_row(1, 0);
    assert!(bar.starts_with("[a] 0:"), "{bar:?}");
    assert!(h.frame_row(1, 1).starts_with('x'));
    let cursor = h.state.clients[&ClientId(1)]
        .last_frame
        .as_ref()
        .unwrap()
        .cursor;
    assert_eq!((cursor.row, cursor.col), (1, 1));
}

#[test]
fn each_client_draws_the_bar_at_its_own_bottom_row() {
    let (mut h, _rxs) = Harness::viewed_twice_configured(status_on(), Size::new(100, 30));
    assert_eq!(h.session(0).size, Size::new(80, 23));
    assert!(h.frame_row(1, 23).starts_with("[a] 0:"));
    assert!(h.frame_row(2, 29).starts_with("[a] 0:"));
    for row in 23..29 {
        let outside = h.frame_row(2, row);
        assert!(outside.chars().all(|c| c == '·'), "row {row}: {outside:?}");
    }
}

#[test]
fn the_largest_client_sizes_the_session_to_its_window_area() {
    let config = resolved(|o| o.window_size = WindowSize::Largest);
    let (mut h, _rxs) = Harness::viewed_twice_configured(config, Size::new(100, 30));
    assert_eq!(h.session(0).size, Size::new(100, 29));
    assert!(h.frame_row(1, 23).starts_with("[a] 0:"));
    assert!(h.frame_row(2, 29).starts_with("[a] 0:"));
}

#[test]
fn a_one_row_client_has_no_bar() {
    let (h, _rx) = Harness::viewing_configured(status_on(), INPUT_BACKLOG, Size::new(80, 1));
    assert_eq!(h.session(0).size, Size::new(80, 1));
    assert_eq!(h.state.status_line(SessionId(0)).map(|_| ()), Some(()));
}

#[test]
fn a_message_takes_the_bar_row() {
    let (mut h, _rx) = Harness::viewing_options(|o| o.message.kind = MessageType::Line);
    h.show_message(1, "hi");
    assert!(h.frame_row(1, 23).starts_with("hi "));
    h.clock.advance(Duration::from_secs(1));
    h.state.expire_message_lines();
    assert!(h.frame_row(1, 23).starts_with("[a] 0:"));
}

#[test]
fn a_reload_that_moves_the_bar_refits_the_panes() {
    let (mut h, _rx) = Harness::viewing_options(|_| {});
    h.state
        .apply_config(resolved(|o| o.status_position = StatusPosition::Top));
    assert!(h.frame_row(1, 0).starts_with("[a] 0:"));
    h.state.apply_config(resolved(|o| o.status = Status::Off));
    h.settle();
    assert_eq!(h.pane(0).size, Size::new(80, 24));
    assert!(!h.frame_row(1, 23).starts_with("[a]"));
}

#[test]
fn status_off_draws_as_before() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    h.frame_row(1, 0);
    let view = h.state.view(SessionId(0)).unwrap();
    let expected = compose(Size::new(80, 24), &view, &h.state.config.look);
    let frame = h.state.clients[&ClientId(1)].last_frame.clone().unwrap();
    assert_eq!(frame, expected);
}

const LEFT_PRESS: MouseKind = MouseKind::Press(Button::Left);
const LEFT_RELEASE: MouseKind = MouseKind::Release(Button::Left);
const LEFT_DRAG: MouseKind = MouseKind::Drag(Button::Left);
/// What a program says to ask for button-event tracking in SGR form.
const WANTS_MOUSE: &[u8] = b"\x1b[?1002h\x1b[?1006h";

/// Client 1 with the mouse on, the bar at `position` and two panes stacked,
/// the lower one (`%1`) active, drawn.
fn stacked(position: StatusPosition) -> Harness {
    let (mut h, _rx) = Harness::viewing_options(|o| {
        o.mouse = true;
        o.status_position = position;
    });
    h.split(0, Axis::TopBottom, true);
    h.state.render_dirty();
    h
}

fn click(h: &mut Harness, kind: MouseKind, row: u16) {
    let event = MouseEvent {
        kind,
        col: 0,
        row,
        mods: Mods::default(),
    };
    h.state.mouse(ClientId(1), event);
}

fn grab(h: &Harness) -> Option<Grab> {
    h.state.clients[&ClientId(1)].grab
}

/// The grab of a left press whose program in `pane` heard it.
fn left_on(pane: PaneId) -> Grab {
    let buttons = Buttons::default().with(Button::Left);
    Grab::Program { pane, buttons }
}

/// The row of the terminal `pane`'s first row is drawn on under a top bar.
fn drawn_top(h: &Harness, pane: u32) -> u16 {
    h.window_of(0).layout.rect_of(PaneId(pane)).unwrap().row + 1
}

#[test]
fn a_click_under_a_top_bar_hits_the_pane_drawn_there() {
    let mut h = stacked(StatusPosition::Top);
    let upper_last = drawn_top(&h, 1) - 2;
    click(&mut h, LEFT_PRESS, upper_last);
    click(&mut h, LEFT_RELEASE, upper_last);
    assert_eq!(h.focus_of(0).0, PaneId(0), "the upper pane is drawn there");
    h.state.pane_output(PaneId(1), WANTS_MOUSE);
    let lower_first = drawn_top(&h, 1);
    click(&mut h, LEFT_PRESS, lower_first);
    assert_eq!(h.focus_of(0).0, PaneId(1));
    assert_eq!(h.typed(1), [b"\x1b[<0;1;1M".to_vec()]);
}

#[test]
fn a_click_on_the_bar_does_nothing() {
    let mut h = stacked(StatusPosition::Top);
    h.state.pane_output(PaneId(0), WANTS_MOUSE);
    h.state.pane_output(PaneId(1), WANTS_MOUSE);
    let lower_first = drawn_top(&h, 1);
    click(&mut h, LEFT_PRESS, lower_first);
    h.typed(1);
    assert_eq!(grab(&h), Some(left_on(PaneId(1))));
    click(&mut h, LEFT_PRESS, 0);
    click(&mut h, MouseKind::WheelUp, 0);
    click(&mut h, MouseKind::Move, 0);
    assert_eq!(h.focus_of(0).0, PaneId(1));
    assert_eq!((h.typed(0), h.typed(1)), (Vec::new(), Vec::new()));
    assert_eq!(grab(&h), None);
}

#[test]
fn a_press_on_the_bar_ends_a_run_of_clicks_as_a_press_on_nothing_does() {
    let mut h = stacked(StatusPosition::Top);
    h.state.pane_output(PaneId(0), b"hello world");
    for _ in 0..2 {
        click(&mut h, LEFT_PRESS, 1);
        click(&mut h, LEFT_RELEASE, 1);
    }
    assert!(h.pane(0).copy.is_some(), "a double click");
    click(&mut h, LEFT_PRESS, 0);
    let newest = h.state.buffers.newest_automatic().map(|b| b.text.clone());
    assert_eq!(newest.as_deref(), Some("hello"), "the waiting copy is made");
    click(&mut h, LEFT_PRESS, 1);
    assert!(h.pane(0).copy.is_none(), "a single click, not a triple");
}

#[test]
fn a_drag_released_on_a_top_bar_ends_the_grab() {
    let mut h = stacked(StatusPosition::Top);
    h.state.pane_output(PaneId(0), WANTS_MOUSE);
    click(&mut h, LEFT_PRESS, 1);
    click(&mut h, LEFT_DRAG, 0);
    click(&mut h, LEFT_RELEASE, 0);
    assert_eq!(
        h.typed(0),
        [
            b"\x1b[<0;1;1M".to_vec(),
            b"\x1b[<32;1;1M".to_vec(),
            b"\x1b[<0;1;1m".to_vec()
        ]
    );
    assert_eq!(grab(&h), None);
}

#[test]
fn a_click_on_a_bottom_bar_does_nothing() {
    let mut h = stacked(StatusPosition::Bottom);
    h.state.pane_output(PaneId(1), WANTS_MOUSE);
    click(&mut h, LEFT_PRESS, 22);
    h.typed(1);
    click(&mut h, LEFT_DRAG, 23);
    click(&mut h, LEFT_RELEASE, 23);
    assert_eq!(
        h.typed(1),
        [b"\x1b[<32;1;11M".to_vec(), b"\x1b[<0;1;11m".to_vec()]
    );
    click(&mut h, LEFT_PRESS, 23);
    click(&mut h, MouseKind::WheelUp, 23);
    assert_eq!((h.typed(0), h.typed(1)), (Vec::new(), Vec::new()));
    assert_eq!(h.focus_of(0).0, PaneId(1));
    assert_eq!(grab(&h), None);
}

const INTERVAL: Duration = Duration::from_secs(15);

#[test]
fn attaching_arms_a_tick_at_once() {
    let (h, _rx) = Harness::viewing_options(|_| {});
    assert_eq!(h.state.status_deadline(), Some(h.state.now()));
}

#[test]
fn a_tick_at_once_is_due_while_the_clock_moves() {
    let (h, _rx) = Harness::viewing_options(|_| {});
    h.clock.step_each_read(Duration::from_millis(1));
    assert!(h.state.deadline_due());
    assert_eq!(h.state.until_deadline(), Some(Duration::ZERO));
}

/// The readings of the clock `h`'s state has queued, which are taken.
fn clock_reads(h: &mut Harness) -> Vec<WorkId> {
    h.state
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Status(StatusWork::ReadClock(read)) => Some(read),
            _ => None,
        })
        .collect()
}

#[test]
fn a_tick_reads_the_clock_and_rearms() {
    let (mut h, _rx) = Harness::viewing_options(|_| {});
    let start = h.state.now();
    h.state.status_tick();
    assert_eq!(clock_reads(&mut h).len(), 1);
    assert_eq!(h.state.status_deadline(), Some(start + INTERVAL));
    h.settle();
    assert_eq!(h.state.next_deadline(), Some(start + INTERVAL));
    h.clock.advance(Duration::from_secs(14));
    h.state.status_tick();
    assert_eq!(clock_reads(&mut h).len(), 0, "not due");
    assert_eq!(h.state.status_deadline(), Some(start + INTERVAL), "not due");
    h.clock.advance(Duration::from_secs(1));
    h.state.status_tick();
    assert_eq!(clock_reads(&mut h).len(), 1);
    assert_eq!(h.state.status_deadline(), Some(start + 2 * INTERVAL));
}

#[test]
fn a_reading_redraws_the_time() {
    let (mut h, _rx) = Harness::viewing_options(|o| o.status_right = "%H:%M".into());
    let before = h.frame_row(1, 23);
    assert!(!before.trim_end().ends_with("14:05"), "{before:?}");
    h.state.status_tick();
    let [read] = clock_reads(&mut h)[..] else {
        panic!("one reading is queued");
    };
    let time = sample_time();
    h.state.status_report(StatusReport::Clock { read, time });
    let row = h.frame_row(1, 23);
    assert!(row.trim_end().ends_with("14:05"), "{row:?}");
}

#[test]
fn a_reading_older_than_the_one_shown_is_ignored() {
    let edit = |o: &mut Options| {
        o.status_interval = 0;
        o.status_right = "%H:%M".into();
    };
    let (mut h, _rx) = Harness::viewing_options(edit);
    h.state.status_tick();
    h.state.apply_config(resolved(edit));
    h.state.status_tick();
    let [older, newer] = clock_reads(&mut h)[..] else {
        panic!("a reading is queued by each tick");
    };
    let time = LocalTime {
        minute: 6,
        ..sample_time()
    };
    h.state
        .status_report(StatusReport::Clock { read: newer, time });
    let time = sample_time();
    h.state
        .status_report(StatusReport::Clock { read: older, time });
    let row = h.frame_row(1, 23);
    assert!(row.trim_end().ends_with("14:06"), "{row:?}");
}

#[test]
fn interval_zero_ticks_once() {
    let (mut h, _rx) = Harness::viewing_options(|o| o.status_interval = 0);
    assert_eq!(h.state.status_deadline(), Some(h.state.now()));
    h.state.status_tick();
    assert_eq!(h.state.status_deadline(), None);
}

#[test]
fn no_client_no_tick() {
    let (mut h, _rx) = Harness::viewing_options(|_| {});
    h.detach(1);
    assert_eq!(h.state.status_deadline(), None);
}

#[test]
fn a_reload_ticks_again_at_once() {
    let (mut h, _rx) = Harness::viewing_options(|_| {});
    h.state.status_tick();
    h.clock.advance(Duration::from_secs(1));
    h.state.apply_config(status_on());
    assert_eq!(h.state.status_deadline(), Some(h.state.now()));
}

#[test]
fn status_off_never_ticks() {
    let (mut h, _rx) = Harness::viewing_options(|o| o.status = Status::Off);
    assert_eq!(h.state.status_deadline(), None);
    h.state.status_tick();
    assert_eq!(h.state.status_deadline(), None);
}

/// The status runs `h`'s state has queued, which are taken.
fn starts(h: &mut Harness) -> Vec<JobStart> {
    h.state
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Status(StatusWork::Run(_, start)) => Some(start),
            _ => None,
        })
        .collect()
}

/// The commands of the status runs `h`'s state has queued, which are taken.
fn runs(h: &mut Harness) -> Vec<String> {
    starts(h).into_iter().map(|start| start.command).collect()
}

/// Reports that the oldest run of `command` going on in `h` ended, having
/// printed `output`.
fn report(h: &mut Harness, command: &str, output: Option<&str>) {
    let run = h.state.status.running.iter();
    let run = run
        .filter(|(_, run)| run.job.command == command)
        .map(|(id, _)| *id);
    let report = StatusReport::Job {
        run: run.min().expect("a run of the command goes on"),
        output: output.map(str::to_owned),
    };
    h.state.status_report(report);
}

/// The commands with an output in `h`, one entry per directory.
fn printed(h: &Harness) -> Vec<&String> {
    let outputs = h.state.status.outputs.values().flatten();
    outputs
        .filter_map(|(command, output)| output.as_ref().map(|_| command))
        .collect()
}

/// `h` with `status-right` set to `right`, its first tick done and its runs
/// taken.
fn ticked(right: &str) -> Harness {
    let (mut h, _rx) = Harness::viewing_options(|o| o.status_right = right.into());
    h.state.status_tick();
    runs(&mut h);
    h
}

/// Moves `h`'s clock to its next tick and ticks.
fn next_tick(h: &mut Harness) {
    h.clock.advance(INTERVAL);
    h.state.status_tick();
}

#[test]
fn a_tick_starts_each_command_once() {
    let (mut h, _rx) = Harness::viewing_options(|o| o.status_right = "#(a)#(b)#(a)".into());
    h.state.reload.home = Some("/home/someone".into());
    h.state.status_tick();
    let started = starts(&mut h);
    let commands: Vec<&str> = started.iter().map(|s| s.command.as_str()).collect();
    assert_eq!(commands, ["a", "b"]);
    assert!(started.iter().all(|s| s.env == h.state.pane_env));
    assert!(started.iter().all(|s| s.home == h.state.reload.home));
    next_tick(&mut h);
    assert_eq!(runs(&mut h), [] as [String; 0], "both still run");
}

#[test]
fn a_report_shows_the_output_and_frees_the_command() {
    let mut h = ticked("#(a)");
    report(&mut h, "a", Some("up"));
    assert!(h.state.status.stale);
    assert_eq!(text(&line_of(&h).right), "up");
    next_tick(&mut h);
    assert_eq!(runs(&mut h), ["a"]);
}

#[test]
fn a_run_with_no_line_keeps_the_last_output() {
    let mut h = ticked("#(a)");
    report(&mut h, "a", Some("up"));
    next_tick(&mut h);
    assert_eq!(runs(&mut h), ["a"]);
    report(&mut h, "a", None);
    assert_eq!(text(&line_of(&h).right), "up");
    next_tick(&mut h);
    assert_eq!(runs(&mut h), ["a"], "a run with no line frees the command");
}

#[test]
fn a_report_for_a_command_no_longer_configured_is_ignored() {
    let mut h = ticked("#(a)");
    report(&mut h, "a", Some("up"));
    next_tick(&mut h);
    h.state
        .apply_config(resolved(|o| o.status_right = "#(b)".into()));
    assert_eq!(printed(&h), [] as [&String; 0]);
    report(&mut h, "a", Some("late"));
    assert_eq!(printed(&h), [] as [&String; 0]);
    assert!(h.state.status.running.is_empty());
}

/// `h` with its session `a` in [`CWD`] and a second one, `b`, in `/b`, whose
/// client 2 is attached.
fn attach_to_b(h: &mut Harness) -> OutboxReceiver {
    let rx = h.client(2, 80, 24);
    h.create(Some("b"));
    h.state.sessions.get_mut(&SessionId(1)).unwrap().cwd = Some("/b".into());
    h.attach(2, Some("b")).unwrap();
    rx
}

/// Attaches client 2 of `h` to a third session, `c`, in `/b`.
fn attach_to_c_in_b(h: &mut Harness) {
    h.create(Some("c"));
    h.state.sessions.get_mut(&SessionId(2)).unwrap().cwd = Some("/b".into());
    h.attach(2, Some("c")).unwrap();
}

/// Reports that the run going on in `dir` ended, having printed `output`.
fn report_in(h: &mut Harness, dir: &str, output: &str) {
    let mut running = h.state.status.running.iter();
    let (&run, _) = running
        .find(|(_, run)| run.job.dir.as_deref() == Some(Path::new(dir)))
        .expect("a run goes on there");
    let output = Some(output.to_owned());
    h.state.status_report(StatusReport::Job { run, output });
}

/// The directories of the status runs `h`'s state has queued, which are
/// taken.
fn dirs(h: &mut Harness) -> Vec<PathBuf> {
    starts(h).into_iter().filter_map(|s| s.dir).collect()
}

#[test]
fn sessions_in_different_directories_each_show_their_own_output() {
    let mut h = ticked("#(pwd)");
    let _rx = attach_to_b(&mut h);
    assert_eq!(
        dirs(&mut h),
        [Path::new("/b")],
        "without waiting for a tick"
    );
    report_in(&mut h, CWD, "in a");
    report_in(&mut h, "/b", "in b");
    let right = |h: &Harness, id| text(&h.state.status_line(SessionId(id)).unwrap().line.right);
    assert_eq!([right(&h, 0), right(&h, 1)], ["in a", "in b"]);
    next_tick(&mut h);
    assert_eq!(dirs(&mut h), [Path::new("/b"), Path::new(CWD)]);
}

#[test]
fn sessions_in_one_directory_share_a_run() {
    let mut h = ticked("#(pwd)");
    let _rx = h.client(2, 80, 24);
    h.create(Some("b"));
    h.attach(2, Some("b")).unwrap();
    assert_eq!(runs(&mut h), [] as [String; 0], "a's run goes on");
    report(&mut h, "pwd", Some("shared"));
    next_tick(&mut h);
    assert_eq!(runs(&mut h), ["pwd"]);
}

#[test]
fn a_directory_waiting_behind_sixteen_runs_is_not_passed_over() {
    let mut h = ticked(&all('c'));
    let _rx = attach_to_b(&mut h);
    for command in named('c') {
        report(&mut h, &command, None);
        next_tick(&mut h);
    }
    let started = dirs(&mut h);
    assert_eq!(started, vec![PathBuf::from("/b"); 16]);
}

#[test]
fn the_output_in_the_directory_of_a_closed_session_is_forgotten() {
    let mut h = ticked("#(pwd)");
    let _rx = attach_to_b(&mut h);
    report_in(&mut h, "/b", "in b");
    h.state.remove_session(SessionId(1));
    let kept: Vec<_> = h.state.status.outputs.keys().cloned().collect();
    assert_eq!(kept, [Some(PathBuf::from(CWD))]);
}

#[test]
fn a_run_given_up_with_its_session_is_owed_again_to_a_new_one_there() {
    let mut h = deferred_behind_sixteen(|o| o.status_interval = 0);
    let _rx = attach_to_b(&mut h);
    h.state.remove_session(SessionId(1));
    report(&mut h, "c0", None);
    assert_eq!(dirs(&mut h), [Path::new(CWD)]);
    attach_to_c_in_b(&mut h);
    end_every_run(&mut h);
    end_every_run(&mut h);
    let in_b = dirs(&mut h)
        .into_iter()
        .filter(|dir| dir == Path::new("/b"));
    assert_eq!(in_b.count(), 16);
}

#[test]
fn a_new_session_in_a_closed_ones_directory_runs_its_commands_at_once() {
    let (mut h, _rx) = Harness::viewing_options(|o| {
        o.status_right = "#(pwd)".into();
        o.status_interval = 0;
    });
    h.state.status_tick();
    let _rx_b = attach_to_b(&mut h);
    assert_eq!(dirs(&mut h), [Path::new(CWD), Path::new("/b")]);
    report_in(&mut h, "/b", "old");
    h.state.remove_session(SessionId(1));
    attach_to_c_in_b(&mut h);
    assert_eq!(dirs(&mut h), [Path::new("/b")]);
}

#[test]
fn a_command_waiting_for_its_turn_is_owed_one_run() {
    let mut h = deferred_behind_sixteen(|_| {});
    next_tick(&mut h);
    next_tick(&mut h);
    assert_eq!(h.state.status.owed.len(), 16);
}

#[test]
fn a_run_owed_in_a_directory_no_client_views_waits_for_one() {
    let mut h = deferred_behind_sixteen(|o| o.status_interval = 0);
    let _rx = attach_to_b(&mut h);
    h.detach(2);
    end_every_run(&mut h);
    assert_eq!(dirs(&mut h), vec![PathBuf::from(CWD); 16]);
    end_every_run(&mut h);
    assert_eq!(dirs(&mut h), [] as [PathBuf; 0], "no client views /b");
    h.attach(2, Some("b")).unwrap();
    assert_eq!(dirs(&mut h), vec![PathBuf::from("/b"); 16]);
}

/// A format that runs the 16 commands `{prefix}0` to `{prefix}15`.
fn all(prefix: char) -> String {
    let commands: Vec<String> = named(prefix).iter().map(|c| format!("#({c})")).collect();
    commands.concat()
}

/// `h` with the 16 runs of `c0` to `c15` going on when a reload to the
/// commands `d0` to `d15`, with the options `edit` sets, ticks and defers
/// them all.
fn deferred_behind_sixteen(edit: impl FnOnce(&mut Options)) -> Harness {
    let mut h = ticked(&all('c'));
    h.state.apply_config(resolved(|o| {
        o.status_right = all('d');
        edit(o);
    }));
    h.state.status_tick();
    assert_eq!(runs(&mut h), [] as [String; 0], "16 runs go on");
    h
}

#[test]
fn runs_a_reload_dropped_count_toward_the_limit() {
    let mut h = deferred_behind_sixteen(|_| {});
    report(&mut h, "c0", Some("late"));
    assert_eq!(printed(&h), [] as [&String; 0], "c0 is not shown any more");
    next_tick(&mut h);
    assert_eq!(runs(&mut h), ["d0"]);
}

#[test]
fn a_click_before_the_moved_bar_is_taken_hits_what_was_drawn() {
    let mouse_at = |position| {
        resolved(|o| {
            o.mouse = true;
            o.status_position = position;
        })
    };
    let mut h = Harness::configured(mouse_at(StatusPosition::Bottom), INPUT_BACKLOG);
    let (tx, mut rx) = crate::outbox::channel(8);
    h.state.add_client(ClientId(1), tx, Size::new(80, 24));
    h.create(Some("a"));
    h.attach(1, Some("a")).unwrap();
    h.split(0, Axis::TopBottom, true);
    h.state.pane_output(PaneId(1), WANTS_MOUSE);
    h.state.render_dirty();
    while rx.try_recv().is_ok() {}
    h.state.apply_config(mouse_at(StatusPosition::Top));
    h.state.render_dirty();
    assert!(h.state.clients[&ClientId(1)].tx.frame_waiting());
    let lower_first = h.window_of(0).layout.rect_of(PaneId(1)).unwrap().row;
    click(&mut h, LEFT_PRESS, lower_first);
    assert_eq!(h.typed(1), [b"\x1b[<0;1;1M".to_vec()]);
    assert_eq!(grab(&h), Some(left_on(PaneId(1))));
}

#[test]
fn a_command_the_one_tick_deferred_starts_when_a_run_ends() {
    let mut h = deferred_behind_sixteen(|o| o.status_interval = 0);
    assert_eq!(h.state.status_deadline(), None, "the one tick is done");
    report(&mut h, "c0", None);
    assert_eq!(runs(&mut h), ["d0"]);
    report(&mut h, "d0", Some("up"));
    assert_eq!(runs(&mut h), ["d1"], "d0 is not run again");
}

#[test]
fn a_reload_that_turns_the_bar_off_starts_none_of_the_deferred_commands() {
    let mut h = deferred_behind_sixteen(|_| {});
    h.state.apply_config(resolved(|o| {
        o.status_right = all('d');
        o.status = Status::Off;
    }));
    report(&mut h, "c0", None);
    assert_eq!(runs(&mut h), [] as [String; 0]);
}

#[test]
fn a_run_a_reload_dropped_holds_its_command_and_its_line_is_ignored_once_it_is_restored() {
    let mut h = ticked("#(a)");
    h.state
        .apply_config(resolved(|o| o.status_right = "#(b)".into()));
    h.state.apply_config(resolved(|o| {
        o.status_right = "#(a)".into();
        o.status_interval = 0;
    }));
    h.state.status_tick();
    assert_eq!(runs(&mut h), [] as [String; 0], "the dropped run goes on");
    report(&mut h, "a", Some("old"));
    assert_eq!(printed(&h), [] as [&String; 0], "its line is ignored");
    assert_eq!(runs(&mut h), ["a"], "the restored a starts as it ends");
}

/// The commands `{prefix}0` to `{prefix}15`, in order.
fn named(prefix: char) -> Vec<String> {
    (0..16).map(|n| format!("{prefix}{n}")).collect()
}

/// Reports that every run going on in `h` ended, printing `x`.
fn end_every_run(h: &mut Harness) {
    let mut ended: Vec<WorkId> = h.state.status.running.keys().copied().collect();
    ended.sort();
    for run in ended {
        let output = Some("x".to_owned());
        h.state.status_report(StatusReport::Job { run, output });
    }
}

#[test]
fn a_command_deferred_when_the_last_client_left_starts_when_one_attaches() {
    let mut h = deferred_behind_sixteen(|o| o.status_interval = 0);
    h.detach(1);
    end_every_run(&mut h);
    assert_eq!(runs(&mut h), [] as [String; 0], "no client is attached");
    h.attach(1, Some("a")).unwrap();
    assert_eq!(runs(&mut h), named('d'));
}

#[test]
fn a_reload_that_turns_the_bar_on_starts_the_deferred_commands_once() {
    let mut h = deferred_behind_sixteen(|o| o.status_interval = 0);
    let with = |status| {
        resolved(|o| {
            o.status_right = all('d');
            o.status_interval = 0;
            o.status = status;
        })
    };
    h.state.apply_config(with(Status::Off));
    end_every_run(&mut h);
    assert_eq!(runs(&mut h), [] as [String; 0], "the bar is off");
    h.state.apply_config(with(Status::On));
    assert_eq!(runs(&mut h), named('d'));
    h.state.status_tick();
    assert_eq!(runs(&mut h), [] as [String; 0], "none runs twice at once");
}

/// An event that can change whether a status command may start.
#[derive(Debug, Clone, Copy)]
enum Event {
    Attach,
    Detach,
    /// A reload to `a0` to `a15`, ticking once.
    ReloadA,
    /// A reload to `b0` to `b15`, ticking every second.
    ReloadB,
    /// A reload that turns the bar off, naming `b0` to `b15`.
    ReloadOff,
    /// Every run going on ends.
    RunsEnd,
    /// A second passes and the bar ticks if it is due.
    Tick,
}

const EVENTS: [Event; 7] = [
    Event::Attach,
    Event::Detach,
    Event::ReloadA,
    Event::ReloadB,
    Event::ReloadOff,
    Event::RunsEnd,
    Event::Tick,
];

/// The configuration `prefix`'s 16 commands run under, `interval` seconds
/// apart, with the bar `status`.
fn sixteen(prefix: char, interval: u32, status: Status) -> ServerConfig {
    resolved(|o| {
        o.status_right = all(prefix);
        o.status_interval = interval;
        o.status = status;
    })
}

/// Whether the bar is on and client 1 is attached.
fn shown(h: &Harness) -> bool {
    h.state.config.status.position.is_some() && h.state.clients[&ClientId(1)].attached.is_some()
}

/// The configurations the reloads apply: `ReloadA`'s, `ReloadB`'s and
/// `ReloadOff`'s.
fn reload_configs() -> [ServerConfig; 3] {
    [
        sixteen('a', 0, Status::On),
        sixteen('b', 1, Status::On),
        sixteen('b', 1, Status::Off),
    ]
}

/// Makes `event` happen to `h`, reloading from `reloads`.
fn happen(h: &mut Harness, reloads: &[ServerConfig; 3], event: Event) {
    match event {
        Event::Attach => {
            h.attach(1, Some("a")).unwrap();
        }
        Event::Detach if h.state.clients[&ClientId(1)].attached.is_some() => h.detach(1),
        Event::Detach => {}
        Event::ReloadA => h.state.apply_config(reloads[0].clone()),
        Event::ReloadB => h.state.apply_config(reloads[1].clone()),
        Event::ReloadOff => h.state.apply_config(reloads[2].clone()),
        Event::RunsEnd => end_every_run(h),
        Event::Tick => {
            h.clock.advance(Duration::from_secs(1));
            h.state.status_tick();
        }
    }
}

/// Checks what the latest event started: nothing while the bar is not
/// shown, only configured commands, never two runs of one command at once
/// and never more than [`MAX_STATUS_COMMANDS`] runs.
fn check_starts(h: &mut Harness, events: &[Event]) {
    let started = runs(h);
    assert!(shown(h) || started.is_empty(), "{events:?}: {started:?}");
    let commands = &h.state.config.status.commands;
    assert!(started.iter().all(|c| commands.contains(c)), "{events:?}");
    let running = &h.state.status.running;
    assert!(running.len() <= MAX_STATUS_COMMANDS, "{events:?}");
    let mut names: Vec<&String> = running.values().map(|run| &run.job.command).collect();
    names.sort();
    names.dedup();
    assert_eq!(
        names.len(),
        running.len(),
        "{events:?}: a command runs twice"
    );
}

/// Shows the bar, then ends runs and ticks if due, without the clock
/// moving, until no run goes on: every configured command must have run.
fn check_every_command_runs(h: &mut Harness, reloads: &[ServerConfig; 3], events: &[Event]) {
    if h.state.config.status.position.is_none() {
        happen(h, reloads, Event::ReloadB);
    }
    happen(h, reloads, Event::Attach);
    for _ in 0..8 {
        h.state.status_tick();
        check_starts(h, events);
        if h.state.status.running.is_empty() {
            break;
        }
        end_every_run(h);
        check_starts(h, events);
    }
    let missing: Vec<&String> = (h.state.config.status.commands.iter())
        .filter(|command| !printed(h).contains(command))
        .collect();
    assert_eq!(missing, [] as [&String; 0], "{events:?}");
}

#[test]
fn every_order_of_events_keeps_the_status_command_invariants() {
    let mut orders: Vec<Vec<Event>> = vec![Vec::new()];
    for _ in 0..5 {
        orders = (orders.iter())
            .flat_map(|order| {
                EVENTS.iter().map(move |event| {
                    let mut longer = order.clone();
                    longer.push(*event);
                    longer
                })
            })
            .collect();
    }
    let reloads = reload_configs();
    for events in orders {
        let start = reloads[1].clone();
        let (mut h, _rx) = Harness::viewing_configured(start, INPUT_BACKLOG, Size::new(80, 24));
        for (done, event) in events.iter().enumerate() {
            happen(&mut h, &reloads, *event);
            check_starts(&mut h, &events[..=done]);
        }
        check_every_command_runs(&mut h, &reloads, &events);
    }
}

#[test]
fn the_parts_share_their_bytes() {
    let (mut h, _rx) = Harness::viewing_config(|c| {
        for format in [
            &mut c.options.status_left,
            &mut c.options.window_status_format,
            &mut c.options.window_status_current_format,
        ] {
            *format = "#{p65535:@unset}".into();
        }
        c.options.status_right = "right".into();
    });
    h.new_window(0, false);
    h.new_window(0, false);
    let line = line_of(&h);
    assert_eq!(text(&line.left).len(), 65_535);
    assert!(entries(&line).iter().all(|entry| entry.len() == 65_535));
    assert_eq!(text(&line.separator), " ");
    assert_eq!(
        text(&line.right),
        "format expansions write more bytes together than their budget"
    );
}
