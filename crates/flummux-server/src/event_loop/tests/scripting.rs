//! The read commands from a shell: what they print, what they refuse, and
//! what an empty server answers.

use super::*;
use crate::command::{Actor, Axis, Command};

/// A state with no session and command-line client 2 connected.
fn empty_state(limits: Limits) -> State {
    let (state, _spawned, _receivers, _clock) = fake_state(test_config(), INPUT_BACKLOG);
    let mut state = state.with_limits(limits);
    let (tx, _outbox) = outbox::recording(OUTBOX);
    state.handle(StateMsg::ClientConnected {
        client: ClientId(2),
        tx,
    });
    state
}

/// A state with `limits` holding one detached session `name`, whose pane
/// `%0` has been fed `output`.
fn one_session(limits: Limits, name: &str, output: &[u8]) -> State {
    let mut state = empty_state(limits);
    state.handle(StateMsg::ClientRequest {
        client: ClientId(2),
        msg: new_detached(name),
    });
    state.start_queued_panes();
    state.pane_output(PANE, output);
    state
}

/// The error and the output of `line`, run from a shell in `pane`.
fn run(state: &mut State, line: &[&str], pane: Option<u32>) -> (Option<String>, String) {
    match state.command_line_request(ClientId(2), &args(line), pane) {
        Some(ServerMessage::CommandResult { error, output }) => (error, output),
        other => panic!("expected a command result, got {other:?}"),
    }
}

/// The output of `line`, which must succeed.
fn printed(state: &mut State, line: &[&str], pane: Option<u32>) -> String {
    let (error, output) = run(state, line, pane);
    assert_eq!(error, None, "{line:?}");
    output
}

#[tokio::test]
async fn the_output_of_a_listing_reaches_the_command_result() {
    let rig = Rig::start();
    let _viewer = rig.create(1).await;
    let mut cli = rig.connect_with(2, command(&["list-sessions"], None)).await;
    assert_eq!(
        recv(&mut cli).await,
        ServerMessage::CommandResult {
            error: None,
            output: "w: 1 windows (1 attached)\n".into(),
        }
    );
}

#[test]
fn a_script_reads_what_it_names() {
    let mut state = one_session(Limits::default(), "w", b"hello\r\n");
    let split = Command::SplitPane {
        pane: PANE,
        axis: Axis::LeftRight,
        command: None,
        cwd: None,
        focus: true,
    };
    let human = Actor::Human {
        client: ClientId(2),
    };
    state.dispatch(&human, split).expect("the pane splits");
    state.start_queued_panes();
    state.pane_output(PaneId(1), b"world");
    let panes = [
        "list-panes",
        "-F",
        "#{pane_id} #{pane_index} #{pane_active}",
    ];
    assert_eq!(printed(&mut state, &panes, None), "%0 0 0\n%1 1 1\n");
    let windows = ["list-windows", "-F", "#{window_index} #{window_panes}"];
    assert_eq!(printed(&mut state, &windows, None), "0 2\n");
    assert_eq!(printed(&mut state, &["has-session", "-t", "w"], None), "");
    let missing = run(&mut state, &["has-session", "-t", "nope"], None);
    assert_eq!(
        missing,
        (Some("can't find session: nope".into()), String::new())
    );
    let height = printed(&mut state, &["list-panes", "-F", "#{pane_height}"], None);
    let rows: usize = height.lines().next().unwrap().parse().unwrap();
    let first = printed(&mut state, &["capture-pane", "-p", "-t", "%0"], None);
    assert!(first.starts_with("hello\n"), "{first:?}");
    assert_eq!(first.lines().count(), rows, "{first:?}");
    let own = printed(&mut state, &["capture-pane", "-p"], Some(0));
    assert!(own.starts_with("hello\n"), "{own:?}");
    assert_eq!(own.lines().count(), rows, "{own:?}");
    let active = printed(&mut state, &["capture-pane", "-p"], None);
    assert!(active.starts_with("world\n"), "{active:?}");
    assert_eq!(active.lines().count(), rows, "{active:?}");
}

#[test]
fn an_empty_server_lists_nothing_and_refuses_the_rest() {
    let mut state = empty_state(Limits::default());
    for line in [
        &["list-sessions"][..],
        &["list-windows", "-a"],
        &["list-panes", "-a"],
        &["ls", "-F", "#{session_name}"],
    ] {
        assert_eq!(
            run(&mut state, line, None),
            (None, String::new()),
            "{line:?}"
        );
    }
    let refused = (Some("no sessions".to_owned()), String::new());
    for line in [
        &["list-windows"][..],
        &["list-panes"],
        &["capture-pane", "-p"],
        &["has-session", "-t", "x"],
    ] {
        assert_eq!(run(&mut state, line, None), refused, "{line:?}");
    }
}

#[test]
fn a_list_of_everything_ignores_a_pane_that_is_gone() {
    let mut state = one_session(Limits::default(), "w", b"");
    let listed = printed(&mut state, &["list-sessions"], Some(9));
    assert_eq!(listed, "w: 1 windows (0 attached)\n");
    let gone = run(&mut state, &["list-windows"], Some(9));
    assert_eq!(gone, (Some("can't find pane: %9".into()), String::new()));
}

#[test]
fn reads_past_their_limits_fail_and_print_nothing() {
    let small = Limits {
        output_bytes: 10,
        ..Limits::default()
    };
    let mut state = one_session(small, "a-long-name", b"hello world\r\n");
    let listing = run(&mut state, &["list-sessions"], None);
    let too_long = "listing too large: more than 10 bytes of text; use a shorter -F";
    assert_eq!(listing, (Some(too_long.into()), String::new()));
    let (error, output) = run(&mut state, &["list-panes", "-a"], None);
    let error = error.unwrap_or_default();
    assert!(
        error.ends_with("; list less with -t, or use a shorter -F"),
        "{error}"
    );
    assert_eq!(output, "");
    let capture = run(&mut state, &["capture-pane", "-p"], None);
    let too_much =
        "capture too large: more than 10 bytes of text; choose fewer lines with -S and -E";
    assert_eq!(capture, (Some(too_much.into()), String::new()));
    let few_cells = Limits {
        capture_cells: 1,
        ..Limits::default()
    };
    let mut state = one_session(few_cells, "a", b"hello world\r\n");
    let (error, output) = run(&mut state, &["capture-pane", "-p"], None);
    let error = error.unwrap_or_default();
    assert!(error.starts_with("capture too large: "), "{error}");
    assert!(
        error.ends_with("choose fewer lines with -S and -E"),
        "{error}"
    );
    assert_eq!(output, "");
}
