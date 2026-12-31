//! `new -A` and `new -P`: one request that finds a session or creates it, and
//! prints it.

use flummux_protocol::AgentRequest;

use super::wire::Wire;
use super::*;
use crate::start_dir::StartDir;
use crate::testing::{agent_socket, cannot_start, config_from};

/// Runs the command lines; the other clients are 1 to 3.
const CLI: u64 = 4;

/// Four clients beside a detached session `name` (`$0`, `%0`) that runs.
fn beside(name: &str) -> Wire {
    let mut wire = Wire::connect(line_config(), INPUT_BACKLOG, CLI);
    wire.request(1, new_detached(name));
    wire.state.start_queued_panes();
    wire.queued(1);
    wire
}

/// `new -A`, with `-s NAME` given a name and `-d` unless `attach`.
fn reusing(name: Option<&str>, attach: bool) -> NewSession {
    NewSession {
        name: name.map(Into::into),
        attach: attach.then(|| terminal(SIZE)),
        reuse: true,
        ..NewSession::default()
    }
}

fn ask(wire: &mut Wire, n: u64, asked: NewSession) {
    wire.request(n, ClientMessage::NewSession(asked));
}

/// Every session as `$N=NAME (CLIENTS)`, by name.
fn sessions(wire: &mut Wire) -> String {
    let format = "#{session_id}=#{session_name} (#{session_attached})";
    wire.command_line(CLI, &["list-sessions", "-F", format])
}

/// `new -d -s NAME -P -F FORMAT`.
fn printing(name: &str, format: &str) -> NewSession {
    NewSession {
        name: Some(name.into()),
        print: Some(format.into()),
        ..NewSession::default()
    }
}

fn printed(name: &str, output: &str) -> ServerMessage {
    ServerMessage::SessionCreated {
        name: name.into(),
        output: output.into(),
    }
}

fn error(message: &str) -> ServerMessage {
    ServerMessage::Error {
        message: message.into(),
    }
}

fn attached(name: &str) -> ServerMessage {
    ServerMessage::Attached { name: name.into() }
}

#[test]
fn an_existing_session_is_attached_to_and_its_command_ignored() {
    let mut wire = beside("work");
    let asked = NewSession {
        command: Some(vec!["false".into()]),
        ..reusing(Some("work"), true)
    };
    ask(&mut wire, 2, asked);
    assert_eq!(wire.queued(2)[0], attached("work"));
    wire.state.start_queued_panes();
    assert_eq!(wire.started(), 1, "nothing was started");
    assert_eq!(sessions(&mut wire), "$0=work (1)\n");
}

#[test]
fn finding_a_session_without_attaching_keeps_its_environment() {
    let mut wire = Wire::connect(line_config(), INPUT_BACKLOG, CLI);
    let creating = NewSession {
        environment: agent_socket("/one"),
        ..reusing(Some("work"), false)
    };
    ask(&mut wire, 1, creating);
    wire.state.start_queued_panes();
    ask(&mut wire, 2, reusing(Some("work"), false));
    assert_eq!(
        new_window_environment(&mut wire),
        Some(agent_socket("/one"))
    );

    let attaching = NewSession {
        environment: agent_socket("/two"),
        ..reusing(Some("work"), true)
    };
    ask(&mut wire, 3, attaching);
    assert_eq!(
        new_window_environment(&mut wire),
        Some(agent_socket("/two"))
    );
}

/// What the pane of a window that a command line opens starts with.
fn new_window_environment(wire: &mut Wire) -> Option<ClientEnvironment> {
    wire.request(CLI, command(&["new-window"], None));
    wire.state.start_queued_panes();
    wire.last_environment()
}

#[test]
fn a_missing_session_is_created() {
    let mut wire = beside("work");
    ask(&mut wire, 2, reusing(Some("new"), true));
    assert_eq!(wire.queued(2)[0], attached("new"));
    assert_eq!(sessions(&mut wire), "$1=new (1)\n$0=work (0)\n");
}

#[test]
fn a_destroy_unattached_session_found_ends_when_its_client_leaves() {
    let mut wire = beside("work");
    wire.request(1, new_detached("other"));
    wire.state.start_queued_panes();
    ask(&mut wire, 2, reusing(Some("work"), true));
    assert_eq!(wire.queued(2)[0], attached("work"));
    let on = ["set-option", "-t", "work", "destroy-unattached", "on"];
    wire.command_line(CLI, &on);
    assert_eq!(sessions(&mut wire), "$1=other (0)\n$0=work (1)\n");
    let client = ClientId(2);
    wire.state.handle(StateMsg::ClientGone { client });
    assert_eq!(sessions(&mut wire), "$1=other (0)\n");
}

#[test]
fn two_requests_for_one_new_name_make_one_session() {
    let mut wire = beside("work");
    ask(&mut wire, 2, reusing(Some("x"), false));
    ask(&mut wire, 3, reusing(Some("x"), false));
    wire.state.start_queued_panes();
    for n in [2, 3] {
        let told = wire.queued(n);
        let created =
            matches!(&told[..], [ServerMessage::SessionCreated { name, .. }] if name == "x");
        assert!(created, "client {n}: {told:?}");
    }
    assert_eq!(wire.started(), 2, "work's pane and one for x");
    assert_eq!(sessions(&mut wire), "$0=work (0)\n$1=x (0)\n");
}

#[test]
fn a_name_is_matched_whole_and_never_as_a_target() {
    for name in ["wor", "$0", "=work"] {
        let mut wire = beside("work");
        ask(&mut wire, 2, reusing(Some(name), true));
        assert_eq!(wire.queued(2)[0], attached(name));
        assert!(
            sessions(&mut wire).contains(&format!("$1={name} (1)\n")),
            "{name}"
        );
        ask(&mut wire, 3, reusing(Some(name), true));
        assert_eq!(wire.queued(3)[0], attached(name), "found again");
        assert!(
            sessions(&mut wire).contains(&format!("$1={name} (2)\n")),
            "{name}"
        );
    }
}

#[test]
fn a_name_no_session_may_have_is_refused() {
    let mut wire = beside("work");
    for name in ["a:b", ""] {
        ask(&mut wire, 2, reusing(Some(name), true));
        let message = format!("invalid session name: {name:?}");
        assert_eq!(wire.queued(2), [ServerMessage::Error { message }]);
    }
    assert_eq!(sessions(&mut wire), "$0=work (0)\n");
}

#[test]
fn without_a_name_the_session_used_last_is_taken() {
    let mut wire = beside("a");
    wire.request(1, new_detached("b"));
    wire.state.start_queued_panes();
    ask(&mut wire, 2, reusing(Some("a"), false));
    ask(&mut wire, 2, reusing(None, true));
    let told = wire.queued(2);
    assert!(matches!(&told[0], ServerMessage::SessionCreated { name, .. } if name == "a"));
    assert_eq!(told[1], attached("b"), "finding a detached did not use it");
    assert_eq!(sessions(&mut wire), "$0=a (0)\n$1=b (1)\n");
}

#[test]
fn without_a_name_or_a_session_one_is_created() {
    let mut wire = Wire::connect(line_config(), INPUT_BACKLOG, CLI);
    ask(&mut wire, 1, reusing(None, true));
    assert_eq!(wire.queued(1)[0], attached("0"));
}

#[test]
fn without_reuse_an_existing_name_is_a_duplicate() {
    let mut wire = beside("work");
    wire.request(2, new_detached("work"));
    let message = "duplicate session: work".to_owned();
    assert_eq!(wire.queued(2), [ServerMessage::Error { message }]);
}

#[test]
fn a_created_session_is_printed_once_its_process_has_started() {
    let mut wire = beside("work");
    ask(
        &mut wire,
        2,
        printing("x", "#{session_id} #{pane_id} #{pane_pid}"),
    );
    assert!(wire.queued(2).is_empty(), "not before the start");
    wire.state.start_queued_panes();
    assert_eq!(wire.queued(2), [printed("x", "$1 %1 4243\n")]);
}

#[test]
fn a_process_that_exits_before_its_start_is_reported_is_printed() {
    let mut wire = beside("work");
    ask(&mut wire, 2, printing("x", "#{session_name}:"));
    wire.state.handle(process_exit(PaneId(1)));
    assert_eq!(wire.queued(2), [printed("x", "x:\n")]);
    assert_eq!(sessions(&mut wire), "$0=work (0)\n");
}

#[test]
fn a_session_that_is_found_is_printed_at_once() {
    let mut wire = beside("work");
    let asked = NewSession {
        reuse: true,
        ..printing("work", "#{session_id} #{pane_id}")
    };
    ask(&mut wire, 2, asked);
    assert_eq!(wire.queued(2), [printed("work", "$0 %0\n")]);
}

#[test]
fn a_printed_session_reads_only_the_directory_when_its_format_shows_only_that() {
    let mut wire = beside("work");
    let foreground = wire.foreground.clone();
    foreground.set_directory("/srv");
    let counts = || (foreground.directory_lookups(), foreground.lookups());
    let (directories, commands) = counts();
    ask(&mut wire, 2, printing("x", "#{pane_current_path}"));
    wire.state.start_queued_panes();
    assert_eq!(wire.queued(2), [printed("x", "/srv\n")]);
    assert_eq!(counts(), (directories + 1, commands), "created");
    let again = NewSession {
        reuse: true,
        ..printing("x", "#{pane_current_path}")
    };
    ask(&mut wire, 2, again);
    assert_eq!(wire.queued(2), [printed("x", "/srv\n")]);
    assert_eq!(counts(), (directories + 2, commands), "found");
}

#[test]
fn a_session_that_is_found_is_printed_with_its_own_user_options() {
    let mut wire = beside("work");
    wire.command_line(CLI, &["set-option", "-t", "work", "@x", "own"]);
    let asked = NewSession {
        reuse: true,
        ..printing("work", "#{@x}")
    };
    ask(&mut wire, 2, asked);
    assert_eq!(wire.queued(2), [printed("work", "own\n")]);
}

#[test]
fn a_format_that_does_not_parse_creates_and_attaches_nothing() {
    let mut wire = beside("work");
    for (name, attach) in [("x", false), ("x", true), ("work", true)] {
        let asked = NewSession {
            attach: attach.then(|| terminal(SIZE)),
            reuse: true,
            ..printing(name, "#{nope}")
        };
        ask(&mut wire, 2, asked);
        assert_eq!(wire.queued(2), [error("unknown format variable: nope")]);
    }
    assert_eq!(sessions(&mut wire), "$0=work (0)\n");
}

/// A format that expands to more than 65,536 bytes for a session with a
/// 64-byte name, under [`long_config`].
const TOO_LONG: &str = "#{E:@long}#{E:@long}#{E:@long}";

fn long_config() -> ServerConfig {
    let long = "#S".repeat(512);
    config_from(&format!(
        "[options.message]\ntype = \"line\"\n[user-options]\nlong = \"{long}\"\n"
    ))
}

#[test]
fn a_line_that_passes_a_bound_is_an_error_and_the_session_stays() {
    let name = "n".repeat(64);
    let mut wire = Wire::connect(long_config(), INPUT_BACKLOG, CLI);
    ask(&mut wire, 1, printing(&name, TOO_LONG));
    wire.state.start_queued_panes();
    let why = "format expands to more than 65536 bytes";
    let created = format!("session {name} was created, but not printed: {why}");
    assert_eq!(wire.queued(1), [error(&created)]);
    let again = NewSession {
        reuse: true,
        ..printing(&name, TOO_LONG)
    };
    ask(&mut wire, 1, again);
    assert_eq!(wire.queued(1), [error(why)]);
    assert_eq!(sessions(&mut wire), format!("$0={name} (0)\n"));
}

/// What the bottom row of client 1 says once `asked`, attaching, is answered.
fn bottom_row_after(wire: &mut Wire, asked: NewSession) -> Option<String> {
    let attach = NewSession {
        attach: Some(terminal(SIZE)),
        ..asked
    };
    ask(wire, 1, attach);
    wire.state.start_queued_panes();
    wire.shown(1).0.map(|row| row.trim_end().to_owned())
}

#[test]
fn a_created_session_is_shown_on_the_client_that_attaches() {
    let mut wire = beside("work");
    let shown = bottom_row_after(&mut wire, printing("x", "made #S #D"));
    assert_eq!(shown.as_deref(), Some("made x %1"));
}

#[test]
fn attaching_to_a_session_that_was_there_shows_no_line() {
    let mut wire = beside("work");
    let asked = NewSession {
        reuse: true,
        ..printing("work", "made #S")
    };
    assert_eq!(bottom_row_after(&mut wire, asked), None);
}

#[test]
fn a_start_warning_is_not_replaced_by_the_line() {
    let mut wire = beside("work");
    wire.state.hold_start_warnings(vec!["careful".into()]);
    let shown = bottom_row_after(&mut wire, printing("x", "made #S"));
    assert_eq!(shown.as_deref(), Some("warning: careful"));
    let next = bottom_row_after(&mut wire, printing("y", "made #S"));
    assert_eq!(next.as_deref(), Some("warning: careful"));
    assert!(sessions(&mut wire).lines().any(|row| row == "$2=y (1)"));
    wire.request(1, ClientMessage::Input(b"a".to_vec()));
    assert_eq!(wire.shown(1).0, None, "the key took the warning down");

    let next = bottom_row_after(&mut wire, printing("z", "made #S"));
    assert_eq!(next.as_deref(), Some("made z"), "the warning is shown once");
}

#[test]
fn a_line_that_passes_a_bound_still_attaches() {
    let name = "n".repeat(64);
    let mut wire = Wire::connect(long_config(), INPUT_BACKLOG, CLI);
    let asked = NewSession {
        attach: Some(terminal(Size::new(80, 24))),
        ..printing(&name, TOO_LONG)
    };
    ask(&mut wire, 1, asked);
    wire.state.start_queued_panes();
    wire.state.render_dirty();
    let told = wire.queued(1);
    assert_eq!(told[0], attached(&name));
    let says = |run: &CellRun| text(run).starts_with("format expands to more than 65536 bytes");
    let shown = told
        .iter()
        .any(|msg| matches!(msg, ServerMessage::Frame(update) if update.runs.iter().any(says)));
    assert!(shown, "{told:?}");
}

#[test]
fn a_first_pane_moved_away_before_its_start_is_not_printed_as_another_session() {
    let mut wire = beside("work");
    ask(&mut wire, 2, printing("x", "#{session_id} #{session_name}"));
    wire.command_line(CLI, &["join-pane", "-s", "%1", "-t", "%0"]);
    wire.state.start_queued_panes();
    let why = "session x was created, but not printed: %1 left it before its process started";
    assert_eq!(wire.queued(2), [error(why)]);
}

/// `new -s NAME -P -F FORMAT`, attaching.
fn attaching(name: &str, format: &str) -> NewSession {
    NewSession {
        attach: Some(terminal(SIZE)),
        ..printing(name, format)
    }
}

/// Has the start of `pane`'s process fail.
fn fail_start(wire: &mut Wire, pane: PaneId) {
    let result = Err(cannot_start());
    wire.state.handle(StateMsg::PaneStarted { pane, result });
}

#[test]
fn the_line_shows_once_the_process_has_started_and_attaching_does_not_wait() {
    let mut wire = beside("work");
    ask(&mut wire, 1, attaching("x", "made #S #{pane_pid}"));
    wire.state.render_dirty();
    let told = wire.queued(1);
    assert_eq!(told[0], attached("x"), "attached before the start");
    let frames = told.iter().filter_map(|msg| match msg {
        ServerMessage::Frame(update) => Some(update),
        _ => None,
    });
    let rows: Vec<_> = frames
        .filter_map(message::bottom)
        .map(|(row, _)| row)
        .collect();
    assert!(
        !rows.is_empty() && rows.iter().all(|row| row.trim().is_empty()),
        "{rows:?}"
    );
    wire.state.start_queued_panes();
    assert_eq!(
        wire.shown(1).0.as_deref().map(str::trim_end),
        Some("made x 4243")
    );
    wire.settled();
}

#[test]
fn a_client_that_left_the_session_before_its_start_is_shown_no_line() {
    let detach = || ClientMessage::Input(b"\x02d".to_vec());
    for leave in [detach(), attach_session("work", SIZE)] {
        let mut wire = beside("work");
        ask(&mut wire, 1, attaching("x", "made #S"));
        wire.request(1, leave);
        wire.state.start_queued_panes();
        assert_eq!(wire.shown(1).0, None, "where it is now");
        wire.request(1, attach_session("x", SIZE));
        assert_eq!(wire.shown(1).0, None, "nor when it comes back");
        wire.settled();
    }
}

#[test]
fn a_client_back_on_the_session_at_its_start_is_shown_the_line() {
    let mut wire = beside("work");
    ask(&mut wire, 1, attaching("x", "made #S"));
    wire.request(1, attach_session("work", SIZE));
    wire.request(1, attach_session("x", SIZE));
    wire.state.start_queued_panes();
    assert_eq!(
        wire.shown(1).0.as_deref().map(str::trim_end),
        Some("made x")
    );
}

#[test]
fn a_first_pane_that_cannot_start_is_reported_once_and_shows_no_line() {
    let mut wire = beside("work");
    ask(&mut wire, 1, attaching("x", "made #S"));
    wire.queued(1);
    fail_start(&mut wire, PaneId(1));
    let told = wire.queued(1);
    let [
        ServerMessage::Error { message },
        ServerMessage::Detached { .. },
    ] = &told[..]
    else {
        panic!("one error, then the detach: {told:?}");
    };
    assert!(message.starts_with("%1 did not start: "), "{message}");
    wire.settled();
}

#[test]
fn a_first_pane_closed_before_its_start_shows_no_line() {
    let mut wire = beside("work");
    ask(&mut wire, 1, attaching("x", "made #S"));
    wire.queued(1);
    wire.command_line(CLI, &["kill-pane", "-t", "%1"]);
    let told = wire.queued(1);
    assert!(
        matches!(told[..], [ServerMessage::Detached { .. }]),
        "{told:?}"
    );
    wire.settled();
}

#[test]
fn a_first_pane_closed_beside_another_before_its_start_shows_nothing() {
    let mut wire = beside("work");
    ask(&mut wire, 1, attaching("x", "made #S"));
    wire.request(CLI, command(&["split-window"], Some(1)));
    wire.command_line(CLI, &["kill-pane", "-t", "%1"]);
    wire.state.start_queued_panes();
    assert_eq!(wire.shown(1).0, None);
    wire.settled();
}

/// Moves the starting `%1`, the first pane of `x`, beside `%0`, leaving a
/// new pane in `x`.
fn move_first_pane_out(wire: &mut Wire) {
    wire.request(CLI, command(&["split-window"], Some(1)));
    wire.command_line(CLI, &["join-pane", "-d", "-s", "%1", "-t", "%0"]);
}

#[test]
fn a_first_pane_moved_away_before_its_start_is_said_on_the_client() {
    let mut wire = beside("work");
    let asked = NewSession {
        attach: Some(terminal(Size::new(80, 24))),
        ..attaching("x", "made #S")
    };
    ask(&mut wire, 1, asked);
    move_first_pane_out(&mut wire);
    wire.state.start_queued_panes();
    wire.state.render_dirty();
    let why = "session x was created, but not printed: %1 left it before its process started";
    let says = |msg: &ServerMessage| matches!(msg, ServerMessage::Frame(update) if update.runs.iter().any(|run| text(run).starts_with(why)));
    let told = wire.queued(1);
    assert!(told.iter().any(says), "{told:?}");
}

#[test]
fn a_taken_down_start_warning_is_not_followed_by_the_line() {
    let mut wire = beside("work");
    wire.state.hold_start_warnings(vec!["careful".into()]);
    ask(&mut wire, 1, attaching("x", "made #S"));
    assert_eq!(
        wire.shown(1).0.as_deref().map(str::trim_end),
        Some("warning: careful")
    );
    wire.request(1, ClientMessage::Input(b"a".to_vec()));
    assert_eq!(wire.shown(1).0, None, "the key took it down");
    wire.state.start_queued_panes();
    assert_eq!(wire.shown(1).0, None);
    wire.settled();
}

/// Clients 1 to 3 ask for session `x` in turn, before its process has
/// started: `new -d -s x`, then `new -A -d -s x` without and with `-P`.
fn three_ask_for_x() -> Wire {
    let mut wire = beside("work");
    ask(&mut wire, 1, printing("x", "#{pane_pid}"));
    ask(&mut wire, 2, reusing(Some("x"), false));
    let found = NewSession {
        reuse: true,
        ..printing("x", "#{session_id} #{pane_pid}")
    };
    ask(&mut wire, 3, found);
    for n in 1..=3 {
        assert_eq!(wire.queued(n), [], "client {n} waits for the start");
    }
    wire
}

#[test]
fn a_session_still_starting_is_answered_for_once_it_has_started() {
    let mut wire = three_ask_for_x();
    wire.state.start_queued_panes();
    assert_eq!(wire.queued(1), [printed("x", "4243\n")]);
    assert_eq!(wire.queued(2), [created("x")]);
    assert_eq!(wire.queued(3), [printed("x", "$1 4243\n")]);
    wire.settled();
}

#[test]
fn a_session_that_cannot_start_fails_for_everyone_who_asked_for_it() {
    let mut wire = three_ask_for_x();
    fail_start(&mut wire, PaneId(1));
    let creator = wire.queued(1);
    let failed = matches!(&creator[..], [ServerMessage::Error { message }] if message.starts_with("%1 did not start: "));
    assert!(failed, "{creator:?}");
    assert_eq!(wire.queued(2), creator);
    assert_eq!(wire.queued(3), creator);
    wire.settled();
}

#[test]
fn a_session_closed_before_its_start_fails_for_everyone_who_asked_for_it() {
    let mut wire = three_ask_for_x();
    wire.command_line(CLI, &["kill-pane", "-t", "%1"]);
    for n in 1..=3 {
        let why = "%1 was closed before its process started";
        assert_eq!(wire.queued(n), [error(why)], "client {n}");
    }
    wire.settled();
}

#[test]
fn a_client_that_stops_waiting_leaves_the_others_waiting() {
    let mut wire = three_ask_for_x();
    let client = ClientId(2);
    wire.state.handle(StateMsg::ClientGone { client });
    wire.state.start_queued_panes();
    assert_eq!(wire.queued(1), [printed("x", "4243\n")]);
    assert_eq!(wire.queued(3), [printed("x", "$1 4243\n")]);
    wire.settled();
}

#[test]
fn a_session_whose_only_pane_was_moved_away_is_not_found_at_its_start() {
    let mut wire = three_ask_for_x();
    wire.command_line(CLI, &["join-pane", "-d", "-s", "%1", "-t", "%0"]);
    wire.state.start_queued_panes();
    for n in [2, 3] {
        assert_eq!(
            wire.queued(n),
            [error("can't find session: x")],
            "client {n}"
        );
    }
    let why = "session x was created, but not printed: %1 left it before its process started";
    assert_eq!(wire.queued(1), [error(why)]);
    wire.settled();
}

#[test]
fn a_session_renamed_before_its_start_is_answered_for_by_its_new_name() {
    let mut wire = three_ask_for_x();
    wire.command_line(CLI, &["rename-session", "-t", "x", "y"]);
    wire.state.start_queued_panes();
    assert_eq!(wire.queued(2), [created("y")]);
    assert_eq!(wire.queued(3), [printed("y", "$1 4243\n")]);
    wire.settled();
}

#[test]
fn a_session_that_is_found_is_printed_for_its_active_pane() {
    let mut wire = beside("work");
    ask(&mut wire, 1, printing("x", "#{pane_id}"));
    let found = NewSession {
        reuse: true,
        ..printing("x", "#{pane_id}")
    };
    ask(&mut wire, 2, found);
    wire.request(CLI, command(&["split-window"], Some(1)));
    wire.state.start_queued_panes();
    assert_eq!(wire.queued(1), [printed("x", "%1\n")], "its first pane");
    assert_eq!(wire.queued(2), [printed("x", "%2\n")], "its active pane");
    wire.settled();
}

#[test]
fn a_session_an_attached_client_created_is_waited_for_too() {
    let mut wire = beside("work");
    let creating = NewSession {
        name: Some("x".into()),
        attach: Some(terminal(SIZE)),
        ..NewSession::default()
    };
    ask(&mut wire, 1, creating);
    ask(&mut wire, 2, reusing(Some("x"), false));
    assert_eq!(wire.queued(2), [], "waits though nobody is owed the start");
    wire.state.start_queued_panes();
    assert_eq!(wire.queued(2), [created("x")]);
}

/// Asserts that client 2's `new -A -d -s NAME` is answered at once.
fn found_at_once(wire: &mut Wire, name: &str, when: &str) {
    ask(wire, 2, reusing(Some(name), false));
    assert_eq!(wire.queued(2), [created(name)], "{when}");
}

#[test]
fn a_session_whose_first_start_is_over_is_answered_for_at_once() {
    let config = "[options]\nstatus = \"off\"\nremain-on-exit = \"on\"\n";
    let mut wire = Wire::connect(config_from(config), INPUT_BACKLOG, CLI);
    wire.request(1, new_detached("x"));
    wire.state.handle(process_exit(PaneId(0)));
    found_at_once(&mut wire, "x", "dead before its start was reported");
    wire.state.start_queued_panes();
    wire.request(CLI, command(&["respawn-pane", "-t", "%0"], None));
    found_at_once(&mut wire, "x", "a dead first pane starting again");
    wire.state.start_queued_panes();
    wire.request(CLI, command(&["respawn-pane", "-k", "-t", "%0"], None));
    found_at_once(&mut wire, "x", "a respawn waiting for the old process");
}

#[test]
fn a_start_that_is_not_the_first_panes_is_not_waited_for() {
    let mut wire = beside("work");
    wire.request(CLI, command(&["split-window"], Some(0)));
    found_at_once(&mut wire, "work", "a split is starting");

    let mut wire = beside("work");
    wire.request(1, new_detached("x"));
    move_first_pane_out(&mut wire);
    found_at_once(&mut wire, "x", "its first pane is in another session");
}

#[test]
fn a_clients_directory_is_remembered_and_an_agents_is_named() {
    let work = || Some("/work".into());
    let mut wire = Wire::connect(test_config(), INPUT_BACKLOG, 2);
    let asked = NewSession {
        cwd: work(),
        ..NewSession::default()
    };
    ask(&mut wire, 1, asked);
    wire.state.start_queued_panes();
    wire.hello(2, None);
    wire.queued(2);
    for (id, cwd) in [(1, work()), (2, None)] {
        let agents = AgentRequest::NewSession {
            name: None,
            command: None,
            cwd,
        };
        assert!(wire.ask(2, id, agents).is_ok());
    }
    let expected = [
        StartDir::Remembered(work()),
        StartDir::Named("/work".into()),
        StartDir::Remembered(None),
    ];
    assert_eq!(wire.start_dirs(), expected);
}
