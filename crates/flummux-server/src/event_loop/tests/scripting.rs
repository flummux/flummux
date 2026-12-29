//! Commands from a shell: what the reads print, what they refuse, what an
//! empty server answers, and what a change prints and refuses.

use super::*;
use crate::command::{Actor, Axis, Command};
use crate::testing::{config_from, fake_state_running};

/// A state with no session and command-line client 2 connected.
fn empty_state(limits: Limits) -> State {
    probed_state(limits, Foreground::default())
}

/// Like [`empty_state`], with every pane's foreground process named, and
/// counted, by `foreground`.
fn probed_state(limits: Limits, foreground: Foreground) -> State {
    configured_state(test_config(), limits, foreground)
}

/// Like [`probed_state`], run by `config`.
pub(super) fn configured_state(
    config: ServerConfig,
    limits: Limits,
    foreground: Foreground,
) -> State {
    let (state, _spawned, _receivers, _clock) =
        fake_state_running(config, INPUT_BACKLOG, foreground);
    let mut state = state.with_limits(limits);
    let (tx, _outbox) = outbox::recording(OUTBOX);
    state.handle(connected(ClientId(2), tx));
    state
}

/// A state with `limits` holding one detached session `name`, whose pane
/// `%0` has been fed `output`.
pub(super) fn one_session(limits: Limits, name: &str, output: &[u8]) -> State {
    let mut state = empty_state(limits);
    new_session(&mut state, name);
    state.pane_output(PANE, output);
    state
}

/// The error and the output of `line`, run from a shell in `pane`.
pub(super) fn run(state: &mut State, line: &[&str], pane: Option<u32>) -> (Option<String>, String) {
    match state.command_line_request(ClientId(2), &args(line), pane) {
        Some(ServerMessage::CommandResult { error, output }) => (error, output),
        other => panic!("expected a command result, got {other:?}"),
    }
}

/// The output of `line`, which must succeed.
pub(super) fn printed(state: &mut State, line: &[&str], pane: Option<u32>) -> String {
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
    split(&mut state, 0);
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
fn a_branch_prints_what_it_reads() {
    let mut state = one_session(Limits::default(), "w", b"");
    for (branch, expected) in [
        ("display-message -p -t %0 '#{pane_id}'", "%0\n"),
        ("list-panes -a -F '#{pane_id}'", "%0\n"),
        ("list-windows -a -F '#{session_name}'", "w\n"),
    ] {
        let line = ["if-pane-command", "^nomatch$", "kill-server", branch];
        assert_eq!(printed(&mut state, &line, None), expected, "{branch}");
    }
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

#[test]
fn join_pane_from_a_shell_moves_a_pane_and_folds_a_session() {
    let mut state = one_session(Limits::default(), "w", b"");
    new_session(&mut state, "x");
    let join = ["join-pane", "-h", "-s", "x:", "-t", "%0"];
    assert_eq!(printed(&mut state, &join, None), "");
    let ids = ["list-panes", "-a", "-F", "#{session_name} #{pane_id}"];
    assert_eq!(printed(&mut state, &ids, None), "w %0\nw %1\n");
    let same = run(&mut state, &["join-pane"], Some(0));
    assert_eq!(
        same,
        (
            Some("source and target panes must be different".into()),
            String::new()
        )
    );
    let again = ["move-pane", "-d", "-s", "%1", "-t", "%0"];
    assert_eq!(run(&mut state, &again, Some(0)), (None, String::new()));
}

/// Creates the detached session `name` and starts its pane.
pub(super) fn new_session(state: &mut State, name: &str) {
    state.handle(StateMsg::ClientRequest {
        client: ClientId(2),
        msg: new_detached(name),
    });
    state.start_queued_panes();
}

/// Splits `pane`, as the person, and starts the new pane.
pub(super) fn split(state: &mut State, pane: u32) {
    let split = Command::SplitPane {
        pane: PaneId(pane),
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
}

#[test]
fn user_options_reach_formats_and_follow_a_reload() {
    let config = config_from("[user-options]\nx = \"1\"");
    let mut state = configured_state(config, Limits::default(), Foreground::default());
    new_session(&mut state, "w");
    new_session(&mut state, "v");
    let line = ["list-sessions", "-F", "#{@x}"];
    assert_eq!(printed(&mut state, &line, None), "1\n1\n");
    state.apply_config(config_from("[user-options]\nx = \"2\""));
    assert_eq!(printed(&mut state, &line, None), "2\n2\n");
}

#[test]
fn display_p_prints_the_expansion() {
    let mut state = one_session(Limits::default(), "w", b"");
    split(&mut state, 0);
    let line = ["display-message", "-p", "#S:#I.#P #{pane_id}"];
    assert_eq!(printed(&mut state, &line, Some(1)), "w:0.1 %1\n");
    let line = ["display-message", "-p", "-t", "%0", "#S:#I.#P #{pane_id}"];
    assert_eq!(printed(&mut state, &line, Some(1)), "w:0.0 %0\n");
    let missing = run(&mut state, &["display", "-p", "-t", "%9", "x"], None);
    assert_eq!(missing, (Some("can't find pane: %9".into()), String::new()));
    let line = ["display", "-p", "#{?pane_active,a,b}#[bold]"];
    assert_eq!(printed(&mut state, &line, Some(1)), "a#[bold]\n");
    assert_eq!(printed(&mut state, &line, Some(0)), "b#[bold]\n");
}

#[test]
fn display_p_past_the_limit_advises_a_shorter_format() {
    let small = Limits {
        output_bytes: 10,
        ..Limits::default()
    };
    let mut state = one_session(small, "w", b"");
    let printed = run(
        &mut state,
        &["display-message", "-p", "more than ten bytes"],
        None,
    );
    let too_large = "listing too large: more than 10 bytes of text; use a shorter format";
    assert_eq!(printed, (Some(too_large.into()), String::new()));
}

#[test]
fn display_p_ignores_how_a_message_is_shown_but_refuses_a_bad_value() {
    let mut state = one_session(Limits::default(), "w", b"");
    let line = ["display", "-p", "-T", "line", "-P", "top", "-d", "0", "#S"];
    assert_eq!(printed(&mut state, &line, None), "w\n");
    let (error, output) = run(&mut state, &["display", "-p", "-T", "bar", "#S"], None);
    assert!(error.is_some_and(|error| error.contains("bar")));
    assert_eq!(output, "");
}

#[test]
fn display_p_probes_only_what_it_shows() {
    let foreground = Foreground::default();
    *foreground.lock().unwrap() = Some("a\nb".into());
    let mut state = probed_state(Limits::default(), foreground.clone());
    new_session(&mut state, "w");
    split(&mut state, 0);
    printed(&mut state, &["display-message", "-p", "#{pane_id}"], None);
    assert_eq!(foreground.lookups(), 0);
    let line = ["display-message", "-p", "#{pane_current_command}"];
    assert_eq!(printed(&mut state, &line, None), "a\\012b\n");
    assert_eq!(foreground.lookups(), 1, "only the pane it prints");
    foreground.set_directory("/a\nb");
    let line = ["display-message", "-p", "#{pane_current_path}"];
    assert_eq!(printed(&mut state, &line, None), "/a\\012b\n");
    assert_eq!(foreground.directory_lookups(), 1, "only the pane it prints");
    assert_eq!(foreground.lookups(), 1, "the command is not shown");
}

#[test]
fn a_listing_probes_only_what_its_format_shows() {
    let foreground = Foreground::default();
    *foreground.lock().unwrap() = Some("vim".into());
    foreground.set_directory("/srv");
    let counts = || (foreground.lookups(), foreground.directory_lookups());
    let mut state = probed_state(Limits::default(), foreground.clone());
    new_session(&mut state, "w");
    split(&mut state, 0);
    for line in [
        &["list-panes"][..],
        &["list-panes", "-s"],
        &["list-panes", "-a"],
        &["list-panes", "-a", "-F", "#{pane_id} #{pane_pid}"],
    ] {
        printed(&mut state, line, None);
        assert_eq!(counts(), (0, 0), "{line:?}");
    }
    let command = "#{pane_id} #{pane_current_command}";
    let all = printed(&mut state, &["list-panes", "-a", "-F", command], None);
    assert_eq!(all, "%0 vim\n%1 vim\n");
    assert_eq!(counts(), (2, 0), "one lookup per pane");
    let path = "#{pane_id} #{pane_current_path}";
    let all = printed(&mut state, &["list-panes", "-a", "-F", path], None);
    assert_eq!(all, "%0 /srv\n%1 /srv\n");
    assert_eq!(counts(), (2, 2), "one lookup per pane");
    let window = printed(&mut state, &["list-panes", "-F", path], None);
    assert_eq!(window, all);
    assert_eq!(counts(), (2, 4), "one lookup per pane");
}

#[test]
fn the_directory_is_a_variable_of_a_pane() {
    let mut state = one_session(Limits::default(), "w", b"");
    let line = ["list-sessions", "-F", "#{pane_current_path}"];
    let (error, output) = run(&mut state, &line, None);
    let refused = "format variable pane_current_path is not available in list-sessions";
    assert!(
        error
            .as_deref()
            .is_some_and(|error| error.contains(refused)),
        "{error:?}"
    );
    assert_eq!(output, "");
}

#[test]
fn a_listing_of_more_rows_than_its_bound_fails_before_any_lookup() {
    let foreground = Foreground::default();
    let two_rows = Limits {
        listing_rows: 2,
        ..Limits::default()
    };
    let mut state = probed_state(two_rows, foreground.clone());
    new_session(&mut state, "a");
    split(&mut state, 0);
    new_session(&mut state, "b");
    let command = ["-F", "#{pane_current_command}"];
    let at_bound = run(
        &mut state,
        &["list-panes", "-t", "a", command[0], command[1]],
        None,
    );
    assert_eq!(at_bound, (None, "\n\n".into()));
    assert_eq!(foreground.lookups(), 2);
    let too_long = "listing too long: more than 2 rows; list less with -t";
    let past = run(
        &mut state,
        &["list-panes", "-a", command[0], command[1]],
        None,
    );
    assert_eq!(past, (Some(too_long.into()), String::new()));
    assert_eq!(foreground.lookups(), 2, "no lookup for a refused listing");
    assert_eq!(
        printed(
            &mut state,
            &["list-sessions", "-F", "#{session_name}"],
            None
        ),
        "a\nb\n"
    );
    assert_eq!(
        printed(
            &mut state,
            &["list-windows", "-a", "-F", "#{window_id}"],
            None
        ),
        "@0\n@1\n"
    );
    new_session(&mut state, "c");
    let sessions = run(&mut state, &["list-sessions"], None);
    let no_narrowing = "listing too long: more than 2 rows";
    assert_eq!(sessions, (Some(no_narrowing.into()), String::new()));
    let windows = run(&mut state, &["list-windows", "-a"], None);
    assert_eq!(windows, (Some(too_long.into()), String::new()));
}

#[tokio::test]
async fn every_reply_to_a_command_settles_it() {
    let (rig, _viewer) = Rig::with_viewer().await;
    let mut cli = rig.connect_real(2, OUTBOX).await;
    rig.request(2, command(&["list-sessions"], None)).await;
    assert_eq!(result(&mut cli).await, None);
    assert_eq!(cli.answers_settled(), 1, "an immediate result");
    rig.request(2, command(&["split-window"], Some(0))).await;
    assert_eq!(result(&mut cli).await, None);
    assert_eq!(
        cli.answers_settled(),
        2,
        "a result owed until the pane starts"
    );
    rig.request(2, command(&["list-agent-activity"], None))
        .await;
    assert_eq!(result(&mut cli).await, None);
    assert_eq!(
        cli.answers_settled(),
        3,
        "a listing written off the state task"
    );
    let mut agent = rig.connect_real(3, OUTBOX).await;
    rig.request(3, agent::hello(None, None)).await;
    assert!(matches!(
        recv(&mut agent).await,
        ServerMessage::AgentWelcome { .. }
    ));
    rig.request(3, command(&["list-sessions"], None)).await;
    assert!(matches!(
        recv(&mut agent).await,
        ServerMessage::Error { .. }
    ));
    assert_eq!(agent.answers_settled(), 1, "an agent's refusal");
}
