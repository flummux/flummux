//! A wait from an output cursor (`after`): it reads what the pane printed
//! from the cursor on, including before the call, out of the output the
//! server keeps once an agent was handed a cursor on the pane.

use flummux_protocol::KeyInput;

use super::*;

/// `msg`, a wait request, reading from output cursor `cursor`.
fn after(msg: ClientMessage, cursor: u64) -> ClientMessage {
    match msg {
        ClientMessage::AgentRequest {
            id,
            request:
                AgentRequest::WaitPane {
                    pane,
                    pattern,
                    quiet_ms,
                    until_exit,
                    timeout_ms,
                    after: _,
                },
        } => agent_request(
            id,
            AgentRequest::WaitPane {
                pane,
                pattern,
                quiet_ms,
                until_exit,
                timeout_ms,
                after: Some(cursor),
            },
        ),
        other => panic!("not a wait: {other:?}"),
    }
}

/// Has agent 0 type `x` into `pane` as request `id`, and returns the output
/// cursor the reply gave.
fn typed(w: &mut Watch, id: u64, pane: u32) -> u64 {
    let keys = AgentRequest::SendKeys {
        pane: Some(pane),
        keys: vec![KeyInput::Text("x".into())],
    };
    match w.wire.ask(AGENT, id, keys) {
        Ok(AgentReply::Typed {
            output_at: Some(output_at),
        }) => output_at,
        told => panic!("typed: {told:?}"),
    }
}

/// Has agent 0 type into `%1`, which then prints `a` and the start of an
/// escape sequence, and returns the cursor after them, which the agent's
/// typing again gives.
fn mid_escape(w: &mut Watch) -> u64 {
    typed(w, 10, P1);
    w.print(P1, b"a\x1b[3");
    typed(w, 11, P1)
}

/// Lets the waits' matchers search, and asserts that wait 1 ended on its
/// pattern with `text`, and nothing else is held.
fn matched(w: &mut Watch, text: &str) {
    w.wire.search();
    w.ends(&[waited(1, WaitEnd::Pattern, text, false)]);
}

#[test]
fn a_match_in_output_printed_before_the_call_ends_the_wait() {
    let mut w = Watch::standard();
    let n = typed(&mut w, 10, P1);
    w.print(P1, b"ok\r\n");
    w.hold(after(wait_ok(1, P1), n));
    matched(&mut w, "ok\n");
}

#[test]
fn a_wait_from_a_cursor_reads_from_it_and_on() {
    let mut w = Watch::standard();
    w.print(P1, b"old\n");
    let n = typed(&mut w, 10, P1);
    w.print(P1, b"new\n");
    w.hold(after(wait(1, Some(P1), Some("done"), None, false, LONG), n));
    w.print(P1, b"done");
    w.ends(&[waited(1, WaitEnd::Pattern, "new\ndone", false)]);
}

#[test]
fn a_cursor_older_than_the_kept_output_starts_at_the_oldest_and_is_cut() {
    let mut w = Watch::standard();
    typed(&mut w, 10, P1);
    w.print(P1, "x".repeat(70_000).as_bytes());
    w.hold(after(wait(1, Some(P1), None, Some(500), false, LONG), 0));
    w.due(500);
    w.ends(&[waited(1, WaitEnd::Quiet, &"x".repeat(65_536), true)]);
}

#[test]
fn a_cursor_ahead_of_the_output_is_refused_at_once() {
    let mut w = Watch::standard();
    let n = typed(&mut w, 10, P1);
    let told = w.send(AGENT, after(wait_ok(1, P1), n + 1));
    assert_eq!(
        refusal(&told, 1),
        format!("after {} is ahead of %1's output, which is at {n}", n + 1)
    );
    w.ends(&[]);
}

#[test]
fn bytes_kept_before_the_cursor_only_keep_the_strippers_place() {
    let mut w = Watch::standard();
    let n = mid_escape(&mut w);
    w.print(P1, b"1mok");
    w.hold(after(wait_ok(1, P1), n));
    matched(&mut w, "ok");
}

#[test]
fn a_cursor_at_the_end_of_the_kept_output_keeps_the_strippers_place() {
    let mut w = Watch::standard();
    let n = mid_escape(&mut w);
    assert_eq!(n, 4);
    w.hold(after(wait_ok(1, P1), n));
    w.print(P1, b"1mok");
    w.ends(&[waited(1, WaitEnd::Pattern, "ok", false)]);
}

#[test]
fn an_escape_sequence_cut_by_the_eviction_point_still_hides_its_end() {
    let mut w = Watch::standard();
    typed(&mut w, 10, P1);
    w.print(P1, b"\x1b]0;");
    w.print(P1, &vec![b'x'; 65_536]);
    let n = typed(&mut w, 11, P1);
    w.hold(after(wait_ok(1, P1), n));
    w.print(P1, b"READY\x07ok");
    matched(&mut w, "ok");
}

#[test]
fn a_cursor_inside_the_backlog_reads_from_it() {
    let one_cell = Limits {
        feed_budget: 1,
        ..Limits::default()
    };
    let mut w = Watch::new("", one_cell);
    let m = typed(&mut w, 10, P1);
    assert_eq!(m, 0);
    let read = b"a\x1b\x18b".to_vec();
    w.wire.state.pane_read(PaneId(P1), read, NextRead::new().0);
    assert!(w.wire.state.has_backlog());
    let n = typed(&mut w, 11, P1);
    assert_eq!(n, m + 4);
    w.hold(after(
        wait(1, Some(P1), Some("c"), None, false, LONG),
        n - 1,
    ));
    w.hold(after(wait(2, Some(P1), Some("c"), None, false, LONG), m));
    w.read_in_turns(P1, b"c");
    w.ends_in_any_order(&[
        waited(1, WaitEnd::Pattern, "bc", false),
        waited(2, WaitEnd::Pattern, "abc", false),
    ]);
}

#[test]
fn a_pane_no_agent_typed_into_keeps_nothing() {
    let mut w = Watch::new("allow = [\"pane.read\"]", Limits::default());
    w.print(P0, b"secret\n");
    w.hold(after(
        wait(1, Some(P0), Some("later"), None, false, LONG),
        0,
    ));
    w.print(P0, b"later");
    w.ends(&[waited(1, WaitEnd::Pattern, "later", true)]);
}

#[test]
fn quiet_counts_from_the_call_not_from_the_kept_output() {
    let mut w = Watch::standard();
    let n = typed(&mut w, 10, P1);
    w.print(P1, b"hi");
    w.hold(after(wait(1, Some(P1), None, Some(500), false, LONG), n));
    w.due(499);
    w.still_held("quiet counts from the call");
    w.due(1);
    w.ends(&[waited(1, WaitEnd::Quiet, "hi", false)]);
}

#[test]
fn a_wait_from_a_cursor_is_still_a_pane_read() {
    let mut w = Watch::standard();
    assert_eq!(
        w.send(AGENT, after(wait_ok(1, P0), 0)),
        [refused(1, NOT_YOURS)]
    );
    assert_eq!(
        w.send(AGENT, after(wait_ok(2, P0), u64::MAX)),
        [refused(2, NOT_YOURS)]
    );
    let mut w = Watch::new("allow = [\"pane.read\"]", Limits::default());
    w.hold(after(wait_ok(1, P0), 0));
}

#[test]
fn a_reload_rejudges_a_wait_from_a_cursor_as_any_wait() {
    let mut w = Watch::new("allow = [\"pane.read\"]", Limits::default());
    w.hold(after(wait_ok(1, P0), 0));
    let n = typed(&mut w, 10, P1);
    w.print(P1, b"mine\n");
    w.hold(after(wait_ok(2, P1), n));
    reload(&mut w, "");
    assert_eq!(refusal(&w.wire.queued(AGENT), 1), NOT_YOURS);
    w.print(P1, b"ok");
    w.ends(&[waited(2, WaitEnd::Pattern, "mine\nok", false)]);
}

/// Has agent 0 respawn `%1`, hanging up its process, and the new program
/// start once the old one has exited.
fn respawned(w: &mut Watch) {
    respawn(w, true);
}

/// Has agent 0 ask, as request 20, to respawn `%1`, with `kill` when its
/// process runs.
fn ask_respawn(w: &mut Watch, kill: bool) {
    let respawn = AgentRequest::RespawnPane {
        pane: Some(P1),
        kill,
        command: None,
        cwd: None,
    };
    w.wire.request(AGENT, agent_request(20, respawn));
}

/// Has agent 0 respawn `%1`, with `kill` when its process runs, and the
/// new program start, the old one having exited first if it ran.
fn respawn(w: &mut Watch, kill: bool) {
    ask_respawn(w, kill);
    if kill {
        w.wire.state.handle(process_exit(PaneId(P1)));
    }
    w.wire.state.start_queued_panes();
    assert_eq!(w.wire.queued(AGENT), [reply(20, Ok(AgentReply::Done))]);
}

#[test]
fn a_respawned_programs_output_is_read_afresh_after_one_that_ended_in_a_string() {
    let mut w = Watch::standard();
    let before = typed(&mut w, 10, P1);
    w.print(P1, b"old\x1b]0;");
    respawned(&mut w);
    let after_respawn = typed(&mut w, 11, P1);
    w.hold(after(wait_ok(1, P1), after_respawn));
    w.hold(after(wait_ok(2, P1), before));
    w.print(P1, b"ok");
    w.ends_in_any_order(&[
        waited(1, WaitEnd::Pattern, "ok", false),
        waited(2, WaitEnd::Pattern, "oldok", false),
    ]);
}

/// A watch whose panes stay when their program exits.
fn remaining_on_exit() -> Watch {
    let config = config_from("[options]\nstatus = \"off\"\nremain-on-exit = \"on\"\n");
    Watch::on(Wire::connect(config, INPUT_BACKLOG, 3))
}

/// Has `%1`'s new program print `ok`, and asserts that it, not the `o` and
/// `k` two programs printed either side of a respawn, ends wait 1.
fn ok_ends_not_the_join(w: &mut Watch) {
    w.wire.search();
    assert_eq!(w.wire.queued(AGENT), [], "o and k are two programs' output");
    w.print(P1, b"ok");
    w.ends(&[waited(1, WaitEnd::Pattern, "okok", false)]);
}

#[test]
fn a_wait_from_before_a_respawn_never_matches_across_it() {
    let mut w = Watch::standard();
    let before = typed(&mut w, 10, P1);
    w.print(P1, b"o");
    respawned(&mut w);
    w.print(P1, b"k");
    w.hold(after(wait_ok(1, P1), before));
    ok_ends_not_the_join(&mut w);
}

#[test]
fn a_wait_held_across_a_respawn_never_matches_across_it() {
    let mut w = remaining_on_exit();
    let before = typed(&mut w, 10, P1);
    w.print(P1, b"o");
    w.wire.state.handle(process_exit(PaneId(P1)));
    w.hold(after(wait_ok(1, P1), before));
    w.wire.search();
    respawn(&mut w, false);
    w.print(P1, b"k");
    ok_ends_not_the_join(&mut w);
}

#[test]
fn a_wait_held_across_a_respawn_reads_the_new_programs_output_afresh() {
    let mut w = remaining_on_exit();
    let before = typed(&mut w, 10, P1);
    w.print(P1, b"old\x1b]0;");
    w.wire.state.handle(process_exit(PaneId(P1)));
    w.hold(after(wait_ok(1, P1), before));
    respawn(&mut w, false);
    w.print(P1, b"ok");
    w.ends(&[waited(1, WaitEnd::Pattern, "oldok", false)]);
}

/// A [`remaining_on_exit`] watch whose `%1` has read `okay`, of which only
/// the first turn, up to the `k`, is fed, with `msg`, a wait on `%1` as
/// request 1, held from the cursor of the `k`.
fn waiting_in_the_backlog(msg: ClientMessage) -> Watch {
    let mut w = remaining_on_exit();
    w.wire = w.wire.within(Limits {
        feed_budget: 1,
        ..Limits::default()
    });
    w.group(Some(COMMAND));
    let start = typed(&mut w, 10, P1);
    let read = b"o\x1b[mk\x1b[may".to_vec();
    w.wire.state.pane_read(PaneId(P1), read, NextRead::new().0);
    assert!(w.wire.state.has_backlog(), "fed one step per turn");
    w.hold(after(msg, start + 4));
    w
}

/// [`waiting_in_the_backlog`] until the command in the foreground exits.
fn waiting_for_exit_in_the_backlog() -> Watch {
    waiting_in_the_backlog(until_exit(1, LONG))
}

#[test]
fn an_exit_check_before_a_dead_panes_last_read_is_fed_does_not_end_the_wait() {
    let mut w = waiting_for_exit_in_the_backlog();
    w.wire.state.handle(process_exit(PaneId(P1)));
    w.due(CHECK_MS);
    w.still_held("the pane's last read is not fed yet");
    w.feed_turns();
    w.ends(&[waited(1, WaitEnd::Exited, "kay", false)]);
}

#[test]
fn a_timeout_still_ends_an_exit_wait_before_a_dead_panes_last_read_is_fed() {
    let mut w = waiting_for_exit_in_the_backlog();
    w.wire.state.handle(process_exit(PaneId(P1)));
    w.times_out_empty();
}

#[test]
fn an_exit_check_while_a_kill_respawn_waits_does_not_end_the_wait() {
    let mut w = waiting_for_exit_in_the_backlog();
    ask_respawn(&mut w, true);
    w.due(CHECK_MS);
    w.still_held("the old process has not exited yet");
    w.wire.state.handle(process_exit(PaneId(P1)));
    w.wire.state.start_queued_panes();
    w.ends_in_any_order(&[
        waited(1, WaitEnd::Exited, "", true),
        reply(20, Ok(AgentReply::Done)),
    ]);
}

#[test]
fn an_exit_found_before_a_kill_respawn_ends_the_wait_while_the_respawn_waits() {
    let mut w = waiting_for_exit_in_the_backlog();
    w.check(FIXED_PID);
    ask_respawn(&mut w, true);
    w.due(CHECK_MS);
    w.still_held("the output read when the exit was found is not fed yet");
    w.feed_turns();
    w.due(CHECK_MS);
    let ended = [waited(1, WaitEnd::Exited, "kay", false)];
    assert_eq!(w.wire.queued(AGENT), ended, "the old process still runs");
    w.wire.state.handle(process_exit(PaneId(P1)));
    w.wire.state.start_queued_panes();
    w.ends(&[reply(20, Ok(AgentReply::Done))]);
}

#[test]
fn a_command_that_exits_before_the_output_read_is_fed_ends_the_wait_after_it() {
    let mut w = waiting_for_exit_in_the_backlog();
    w.check(FIXED_PID);
    w.still_held("the wait's start is read and not fed yet");
    w.feed_turns();
    w.due(CHECK_MS);
    w.ends(&[waited(1, WaitEnd::Exited, "kay", false)]);
}

#[test]
fn output_read_after_a_commands_exit_is_found_does_not_hold_the_wait() {
    let mut w = waiting_for_exit_in_the_backlog();
    w.check(FIXED_PID);
    w.feed_turns();
    let more = b"b\x1b[mc".to_vec();
    w.wire.state.pane_read(PaneId(P1), more, NextRead::new().0);
    assert!(w.wire.state.has_backlog(), "another program prints on");
    w.due(CHECK_MS);
    w.ends(&[waited(1, WaitEnd::Exited, "kayb", false)]);
}

#[test]
fn quiet_counts_only_once_the_output_read_is_fed() {
    let mut w = waiting_in_the_backlog(wait(1, Some(P1), None, Some(500), false, LONG));
    w.due(500);
    w.still_held("the wait's start is read and not fed yet");
    w.feed_turns();
    w.due(499);
    w.still_held("quiet counts from the last output");
    w.due(1);
    w.ends(&[waited(1, WaitEnd::Quiet, "kay", false)]);
}
