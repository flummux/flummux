//! An agent's wait for a pane's output, mapped in `agent/read.rs` and held
//! in the registry of pending replies, through the wire path: what ends it,
//! what it is answered with, who may start one, and how each way the
//! registry ends it settles it. The waits' matchers run on the test's
//! thread when a test says so (`Wire::search`), and once through the real
//! event loop at the end.

use flummux_protocol::{AgentReply, AgentRequest, WaitEnd};

use super::agent::{Scene, created, reply, split};
use super::wire::Wire;
use super::*;
use crate::testing::{config_from, fixed_pid, loaded_config};

/// What a wait on a pane the agent may not read is refused with.
const NOT_YOURS: &str = "pane.read denied: agents may not read a pane they did not create \
                         unless allowed in [agents] allow";
/// What an agent started outside any pane is told when it names no target.
const NO_ORIGIN: &str = "no target pane: this agent was not started inside a pane";
/// What an agent with 32 replies waiting is told for any request but
/// `Cancel`.
const FULL: &str = "too many requests waiting for a reply, at most 32 at once: \
                    cancel one or wait for one to be answered";
/// The person's client.
const PERSON: u64 = 1;
/// The agent's client, agent 0.
const AGENT: u64 = 2;
/// Another agent's client, agent 1, started outside any pane.
const OTHER: u64 = 3;
/// The person's pane.
const P0: u32 = 0;
/// The agent's own pane.
const P1: u32 = 1;
/// A timeout long enough that no test reaches it unless it means to.
const LONG: u32 = 30_000;
/// The pane's own process.
const SHELL: u32 = fixed_pid(PaneId(P1));
/// A foreground process group other than the pane's own process, [`SHELL`].
const COMMAND: u32 = 5_000;
/// How often a wait that ends on an exit checks the foreground, in
/// milliseconds.
const CHECK_MS: u64 = 100;

/// A state run step by step with client 1, a person whose session `w`
/// holds `%0`, and client 2, agent 0, started in `%0`, which has split it to
/// make `%1`, its own. Client 3 is connected and says hello only where a
/// test needs a second agent.
struct Watch {
    wire: Wire,
}

impl Watch {
    /// Sets the scene under the `[agents]` lines `agents`, within `limits`.
    fn new(agents: &str, limits: Limits) -> Watch {
        Watch::on(Wire::with_agents(agents, INPUT_BACKLOG, 3).within(limits))
    }

    /// Sets the scene on `wire`, which connects three clients.
    fn on(mut wire: Wire) -> Watch {
        wire.request(PERSON, new_session(false));
        wire.state.start_queued_panes();
        wire.queued(PERSON);
        wire.hello(AGENT, Some(P0));
        wire.queued(AGENT);
        let mut watch = Watch { wire };
        assert_eq!(watch.split(100, P0), P1);
        watch
    }

    /// The scene with the default policy and limits.
    fn standard() -> Watch {
        Watch::new("", Limits::default())
    }

    /// Has agent 0 split `pane` as request `id`, and returns the new pane.
    fn split(&mut self, id: u64, pane: u32) -> u32 {
        self.wire.request(AGENT, split(id, Some(pane), false));
        self.wire.state.start_queued_panes();
        match self.wire.queued(AGENT).as_slice() {
            [
                ServerMessage::AgentReply {
                    result: Ok(AgentReply::PaneCreated { pane }),
                    ..
                },
            ] => *pane,
            told => panic!("a split: {told:?}"),
        }
    }

    /// Sends `msg` from agent client `n` and returns what `n` is told at
    /// once.
    fn send(&mut self, n: u64, msg: ClientMessage) -> Vec<ServerMessage> {
        self.wire.request(n, msg);
        self.wire.queued(n)
    }

    /// Sends wait `msg` from agent 0 and checks it is held, not answered.
    fn hold(&mut self, msg: ClientMessage) {
        assert_eq!(self.send(AGENT, msg), [], "the wait is held");
    }

    /// Has `pane` print `bytes`, fed in full, and lets the waits' matchers
    /// search what it printed.
    fn print(&mut self, pane: u32, bytes: &[u8]) {
        self.print_unsearched(pane, bytes);
        self.wire.search();
    }

    /// Has `pane` print `bytes`, fed in full, before any matcher has run.
    fn print_unsearched(&mut self, pane: u32, bytes: &[u8]) {
        self.wire.state.pane_output(PaneId(pane), bytes);
    }

    /// Has `pane` read `bytes` as one read, fed in turns, then feeds every
    /// turn as [`Watch::feed_turns`] does.
    fn read_in_turns(&mut self, pane: u32, bytes: &[u8]) {
        let next = NextRead::new().0;
        self.wire
            .state
            .pane_read(PaneId(pane), bytes.to_vec(), next);
        self.feed_turns();
    }

    /// Feeds every pane's backlog turn by turn until none is left, then lets
    /// the waits' matchers search what was fed.
    fn feed_turns(&mut self) {
        while self.wire.state.has_backlog() {
            self.wire.state.take_turn();
        }
        self.wire.search();
    }

    /// Moves the clock on `ms` milliseconds and lets the state act on what
    /// is due.
    fn due(&mut self, ms: u64) {
        self.wire.clock.advance(Duration::from_millis(ms));
        self.wire.state.handle(StateMsg::Deadline);
    }

    /// Has the person close `pane`.
    fn kill(&mut self, pane: u32) {
        self.wire.close(PERSON, pane);
    }

    /// Has every pane report `group` as its foreground process group.
    fn group(&self, group: Option<u32>) {
        self.wire.foreground.set_group(group);
    }

    /// Has `group` be the one process group that still exists, or none.
    fn alive(&self, group: Option<u32>) {
        self.wire.foreground.set_alive(group);
    }

    /// How many times any pane has been asked for its foreground group.
    fn group_lookups(&self) -> usize {
        self.wire.foreground.group_lookups()
    }

    /// The standard scene with `group` in every pane's foreground and
    /// request 1 held: a wait on `%1` until the command in its foreground
    /// exits, or `timeout_ms`.
    fn waiting_for_exit(group: u32, timeout_ms: u32) -> Watch {
        let mut w = Watch::standard();
        w.group(Some(group));
        w.hold(until_exit(1, timeout_ms));
        w
    }

    /// Has every pane report `group` as its foreground process group, and
    /// moves the clock on to the next exit check.
    fn check(&mut self, group: u32) {
        self.group(Some(group));
        self.due(CHECK_MS);
    }

    /// Asserts that agent 0 has been told nothing, because `why`.
    fn still_held(&mut self, why: &str) {
        assert_eq!(self.wire.queued(AGENT), [], "{why}");
    }

    /// Asserts that agent 0 was told `told` and nothing else, and that no
    /// reply is held any more.
    fn ends(&mut self, told: &[ServerMessage]) {
        assert_eq!(self.wire.queued(AGENT), told);
        self.wire.settled();
    }

    /// Moves the clock on to the timeout, [`LONG`], of wait 1, the last one
    /// held, and asserts that it ends the wait with no text.
    fn times_out_empty(&mut self) {
        self.due(LONG.into());
        self.ends(&[waited(1, WaitEnd::Timeout, "", false)]);
    }

    /// Asserts that agent 0 was told each of `told` once, in any order, and
    /// nothing else, and that no reply is held any more.
    fn ends_in_any_order(&mut self, told: &[ServerMessage]) {
        let queued = self.wire.queued(AGENT);
        for answer in told {
            assert!(queued.contains(answer), "{answer:?} in {queued:?}");
        }
        assert_eq!(queued.len(), told.len(), "each once: {queued:?}");
        self.wire.settled();
    }

    /// Has `pane` print `ok`, and asserts that it ends wait `id`, the last
    /// one held.
    fn ok_ends(&mut self, pane: u32, id: u64) {
        self.print(pane, b"ok");
        self.ends(&[waited(id, WaitEnd::Pattern, "ok", false)]);
    }

    /// Cancels wait `id`, as request `id + 1`, and asserts that both are
    /// answered and nothing is held any more.
    fn cancel(&mut self, id: u64) {
        let cancel = agent_request(id + 1, AgentRequest::Cancel { id });
        self.wire.request(AGENT, cancel);
        let done = reply(id + 1, Ok(AgentReply::Done));
        self.ends(&[refused(id, "request cancelled"), done]);
    }

    /// Holds wait `msg`, request 1 on `%1` for `ok`, has `%1` print `ok`
    /// before its matcher runs, lets `end` end the wait, and asserts that
    /// it was answered `ended` and that the match reported after is
    /// ignored.
    fn ok_too_late(&mut self, msg: ClientMessage, end: impl FnOnce(&mut Watch), ended: WaitEnd) {
        self.hold(msg);
        self.print_unsearched(P1, b"ok");
        end(self);
        self.ends(&[waited(1, ended, "ok", false)]);
        self.wire.search();
        self.ends(&[]);
    }

    /// Holds two waits on `%1`: request 1 until it prints `ok`, request 2
    /// until it is quiet for 500 ms.
    fn two_waits(&mut self) {
        self.hold(wait_ok(1, P1));
        self.hold(wait(2, Some(P1), None, Some(500), false, LONG));
    }
}

/// Request `id`: wait on `pane` until `pattern`, `quiet_ms`, `until_exit` or
/// `timeout_ms`.
fn wait(
    id: u64,
    pane: Option<u32>,
    pattern: Option<&str>,
    quiet_ms: Option<u32>,
    until_exit: bool,
    timeout_ms: u32,
) -> ClientMessage {
    let request = AgentRequest::WaitPane {
        pane,
        pattern: pattern.map(str::to_owned),
        quiet_ms,
        until_exit,
        timeout_ms,
        after: None,
    };
    ClientMessage::AgentRequest { id, request }
}

/// Request `id`: wait on `pane` until it prints `ok`.
fn wait_ok(id: u64, pane: u32) -> ClientMessage {
    wait(id, Some(pane), Some("ok"), None, false, LONG)
}

/// Request `id`: wait on `%1` until the command in its foreground exits,
/// or `timeout_ms`.
fn until_exit(id: u64, timeout_ms: u32) -> ClientMessage {
    wait(id, Some(P1), None, None, true, timeout_ms)
}

/// What request `id` is answered when its wait ends because of `ended`,
/// with `text`, `cut` if text was left out.
fn waited(id: u64, ended: WaitEnd, text: &str, cut: bool) -> ServerMessage {
    let text = text.to_owned();
    reply(id, Ok(AgentReply::Waited { ended, text, cut }))
}

/// What request `id` is answered with when it is refused with `error`.
fn refused(id: u64, error: &str) -> ServerMessage {
    reply(id, Err(error.to_owned()))
}

/// Request `id` from an agent: `request`.
fn agent_request(id: u64, request: AgentRequest) -> ClientMessage {
    ClientMessage::AgentRequest { id, request }
}

/// The error request `id` was refused with, which must be all `told` holds.
fn refusal(told: &[ServerMessage], id: u64) -> &str {
    match told {
        [
            ServerMessage::AgentReply {
                id: replied,
                result: Err(error),
            },
        ] if *replied == id => error,
        _ => panic!("a refusal of request {id}: {told:?}"),
    }
}

#[test]
fn a_pattern_ends_the_wait_with_what_was_printed_since_the_call() {
    let mut w = Watch::standard();
    w.print(P1, b"old\n");
    w.hold(wait_ok(1, P1));
    w.print(P1, b"\x1b[32mall ok\x1b[0m\r\n");
    w.ends(&[waited(1, WaitEnd::Pattern, "all ok\n", false)]);
}

/// Feeds `reads` to `pane` one turn at a time, letting the matchers search
/// after each, and returns each message agent 0 was sent with the turn,
/// counted from 1, that sent it. With a budget of one cell, a turn feeds
/// one run of text and the escape sequences before it.
fn turn_by_turn(w: &mut Watch, pane: u32, reads: &[&[u8]]) -> Vec<(usize, ServerMessage)> {
    let mut told = Vec::new();
    let mut turn = 0;
    for read in reads {
        let next = NextRead::new().0;
        w.wire.state.pane_read(PaneId(pane), read.to_vec(), next);
        loop {
            turn += 1;
            w.wire.search();
            told.extend(w.wire.queued(AGENT).into_iter().map(|msg| (turn, msg)));
            if !w.wire.state.has_backlog() {
                break;
            }
            w.wire.state.take_turn();
        }
    }
    told
}

#[test]
fn a_pattern_split_across_reads_and_turns_matches() {
    let one_cell = Limits {
        feed_budget: 1,
        ..Limits::default()
    };
    let mut w = Watch::new("", one_cell);
    w.hold(wait(1, Some(P1), Some("BUILD OK"), None, false, LONG));
    let reads: [&[u8]; 2] = [b"B\x1b[1mUI", b"L\x1b[0mD \x1b[1mOK"];
    let told = turn_by_turn(&mut w, P1, &reads);
    let ended = waited(1, WaitEnd::Pattern, "BUILD OK", false);
    assert_eq!(told, [(5, ended)], "once, in the turn that fed the K");
    w.ends(&[]);
}

#[test]
fn quiet_counts_from_the_start_and_from_the_last_output() {
    let mut w = Watch::standard();
    w.hold(wait(1, Some(P1), None, Some(500), false, LONG));
    w.due(400);
    w.print(P1, b"x");
    w.due(400);
    assert_eq!(w.wire.queued(AGENT), [], "printed 400 ms ago");
    w.due(100);
    w.ends(&[waited(1, WaitEnd::Quiet, "x", false)]);
}

#[test]
fn a_match_reported_before_a_deadline_ends_the_wait_as_pattern() {
    let mut w = Watch::standard();
    w.hold(wait(1, Some(P1), Some("ok"), Some(500), false, 500));
    w.print_unsearched(P1, b"ok");
    w.due(499);
    w.wire.search();
    w.ends(&[waited(1, WaitEnd::Pattern, "ok", false)]);
}

#[test]
fn a_match_reported_after_another_end_is_too_late() {
    let mut w = Watch::standard();
    let quiet = wait(1, Some(P1), Some("ok"), Some(500), false, LONG);
    w.ok_too_late(quiet, |w| w.due(500), WaitEnd::Quiet);
    let timeout = wait(1, Some(P1), Some("ok"), None, false, 1_000);
    w.ok_too_late(timeout, |w| w.due(1_000), WaitEnd::Timeout);
    w.ok_too_late(wait_ok(1, P1), |w| w.kill(P1), WaitEnd::PaneClosed);
}

#[test]
fn a_search_in_flight_when_its_wait_ends_cannot_end_a_wait_reusing_its_id() {
    let mut w = Watch::standard();
    w.hold(wait_ok(1, P1));
    w.print_unsearched(P1, b"ok");
    let mut matchers = w.wire.state.take_matchers();
    let in_flight = matchers[0].try_next().expect("the text is queued");
    w.cancel(1);
    w.hold(wait(1, Some(P1), Some("later"), None, false, LONG));
    let report = matchers[0].search(in_flight).expect("it matched");
    w.wire.state.handle(StateMsg::WaitSearched(report));
    assert_eq!(w.wire.queued(AGENT), [], "the new wait is held");
    w.print(P1, b"later");
    w.ends(&[waited(1, WaitEnd::Pattern, "later", false)]);
}

/// Has `%1` print four lines, each its own read, before any matcher runs:
/// the fourth finds the matcher's queue with one slot left, so the wait's
/// feed is behind.
fn fall_behind(w: &mut Watch) {
    for line in [b"a\n", b"b\n", b"c\n", b"d\n"] {
        w.print_unsearched(P1, line);
    }
}

#[test]
fn a_matcher_that_fell_behind_searches_the_kept_text_once_it_catches_up() {
    let mut w = Watch::standard();
    w.hold(wait_ok(1, P1));
    fall_behind(&mut w);
    w.print_unsearched(P1, b"ok");
    w.wire.search();
    w.ends(&[waited(1, WaitEnd::Pattern, "a\nb\nc\nd\nok", false)]);
}

#[test]
fn text_that_left_the_kept_text_while_the_matcher_was_behind_is_not_searched() {
    let mut w = Watch::standard();
    w.hold(wait(1, Some(P1), Some("ok"), None, false, 2_000));
    fall_behind(&mut w);
    w.print_unsearched(P1, b"ok");
    w.print_unsearched(P1, "x".repeat(70_000).as_bytes());
    w.wire.search();
    assert_eq!(w.wire.queued(AGENT), [], "the ok was never searched");
    w.due(2_000);
    let kept = "x".repeat(65_536);
    w.ends(&[waited(1, WaitEnd::Timeout, &kept, true)]);
}

/// The standard scene fed one cell a turn, with a read of `%1`'s output,
/// `x`, a cancel of an escape sequence and `ok`, read before wait 1 for
/// `ok` is held and left in the backlog behind its first turn.
fn waiting_behind_a_read() -> Watch {
    let one_cell = Limits {
        feed_budget: 1,
        ..Limits::default()
    };
    let mut w = Watch::new("", one_cell);
    let next = NextRead::new().0;
    let read = b"x\x1b\x18ok".to_vec();
    w.wire.state.pane_read(PaneId(P1), read, next);
    assert!(w.wire.state.has_backlog(), "the read takes three turns");
    w.hold(wait_ok(1, P1));
    w
}

#[test]
fn output_read_before_the_call_is_not_what_a_wait_sees() {
    let mut w = waiting_behind_a_read();
    w.feed_turns();
    w.still_held("the ok was printed before the call");
    w.times_out_empty();
}

#[test]
fn output_read_after_the_call_behind_a_backlog_is_seen() {
    let mut w = waiting_behind_a_read();
    w.read_in_turns(P1, b"\x1b[1mok");
    w.ends(&[waited(1, WaitEnd::Pattern, "ok", false)]);
}

#[tokio::test]
async fn a_matcher_started_in_a_turn_of_a_batch_runs_at_once() {
    let mut w = waiting_behind_a_read();
    w.wire
        .state
        .pane_read(PaneId(P1), b"ok".to_vec(), NextRead::new().0);
    let (tx, mut rx) = mpsc::channel(INBOX);
    let started = w.wire.clock.now();
    drain_queued(&mut w.wire.state, &mut rx, &outlet_to(&tx), started);
    let report = timeout(GUARD, rx.recv()).await;
    let report = report.expect("reported in time").expect("inbox open");
    w.wire.state.handle(report);
    w.ends(&[waited(1, WaitEnd::Pattern, "ok", false)]);
}

#[tokio::test]
async fn a_wait_is_answered_through_the_event_loop() {
    let mut s = Scene::new(Some(P0)).await;
    assert_eq!(s.ask(split(5, None, false)).await, created(5, P1));
    let _pane = s.rig.pane(PaneId(P1)).await;
    s.rig.request(AGENT, wait_ok(6, P1)).await;
    s.rig.output_to(PaneId(P1), b"all ok").await;
    let ended = waited(6, WaitEnd::Pattern, "all ok", false);
    assert_eq!(recv(&mut s.agent).await, ended);
}

#[test]
fn a_timeout_is_an_answer_with_the_text() {
    let mut w = Watch::standard();
    w.hold(wait(1, Some(P1), Some("never"), None, false, 2_000));
    w.print(P1, b"part");
    w.due(1_999);
    assert_eq!(w.wire.queued(AGENT), [], "a millisecond early");
    w.due(1);
    w.ends(&[waited(1, WaitEnd::Timeout, "part", false)]);
}

#[test]
fn quiet_and_timeout_due_together_end_as_quiet() {
    let mut w = Watch::standard();
    w.hold(wait(1, Some(P1), None, Some(1_000), false, 1_000));
    w.due(1_000);
    w.ends(&[waited(1, WaitEnd::Quiet, "", false)]);
}

#[test]
fn output_past_64_kib_keeps_the_latest_and_sets_cut() {
    let mut w = Watch::standard();
    w.hold(wait_ok(1, P1));
    w.print(P1, "x".repeat(70_000).as_bytes());
    w.print(P1, b"ok");
    let told = w.wire.queued(AGENT);
    let [
        ServerMessage::AgentReply {
            id: 1,
            result:
                Ok(AgentReply::Waited {
                    ended: WaitEnd::Pattern,
                    text,
                    cut: true,
                }),
        },
    ] = told.as_slice()
    else {
        panic!("a cut answer: {told:?}");
    };
    assert_eq!(text.len(), 65_536);
    assert!(text.ends_with("xok"));
    w.ends(&[]);
}

#[test]
fn the_pane_closing_answers_pane_closed_with_the_text_so_far() {
    let mut w = Watch::standard();
    w.hold(wait_ok(1, P1));
    w.print(P1, b"so far");
    w.kill(P1);
    w.ends(&[waited(1, WaitEnd::PaneClosed, "so far", false)]);

    let exits = w.split(101, P0);
    w.hold(wait_ok(2, exits));
    w.print(exits, b"bye");
    let pane = PaneId(exits);
    w.wire.state.handle(process_exit(pane));
    w.ends(&[waited(2, WaitEnd::PaneClosed, "bye", false)]);
}

#[test]
fn the_bridge_leaving_drops_its_waits_and_sends_nothing() {
    let mut w = Watch::standard();
    w.two_waits();
    let client = ClientId(AGENT);
    w.wire.state.handle(StateMsg::ClientGone { client });
    w.wire.settled();
    w.print(P1, b"ok");
    w.due(u64::from(LONG));
    assert_eq!(w.wire.queued(PERSON), []);
    w.ends(&[]);
}

#[test]
fn a_cancel_answers_request_cancelled() {
    let mut w = Watch::standard();
    w.hold(wait_ok(1, P1));
    w.cancel(1);
    w.print(P1, b"ok");
    assert_eq!(w.wire.queued(AGENT), [], "nothing after the cancel");
}

#[test]
fn two_waits_on_one_pane_are_both_answered() {
    let mut w = Watch::standard();
    w.hold(wait_ok(1, P1));
    w.hold(wait_ok(2, P1));
    w.print(P1, b"ok");
    w.ends_in_any_order(&[
        waited(1, WaitEnd::Pattern, "ok", false),
        waited(2, WaitEnd::Pattern, "ok", false),
    ]);
}

#[test]
fn thirty_two_waits_are_held_and_the_next_request_is_refused() {
    let mut w = Watch::standard();
    for id in 0..32 {
        w.hold(wait_ok(id, P1));
    }
    assert_eq!(w.send(AGENT, wait_ok(32, P1)), [refused(32, FULL)]);
    w.print(P1, b"ok");
    let answered: Vec<_> = (0..32)
        .map(|id| waited(id, WaitEnd::Pattern, "ok", false))
        .collect();
    w.ends(&answered);
    let listed = w.wire.ask(AGENT, 33, AgentRequest::ListSessions);
    assert!(
        matches!(listed, Ok(AgentReply::Sessions { .. })),
        "{listed:?}"
    );
}

#[test]
fn server_shutdown_answers_every_wait_server_exited() {
    let mut w = Watch::standard();
    w.two_waits();
    w.print(P1, b"text");
    w.wire.state.handle(StateMsg::Shutdown);
    w.ends(&[refused(1, "server exited"), refused(2, "server exited")]);
}

#[test]
fn a_wait_is_allowed_on_own_panes_denied_on_others_and_allowed_when_listed() {
    let mut w = Watch::standard();
    w.hold(wait_ok(1, P1));
    let closed = w.split(101, P1);
    w.kill(closed);
    for (id, pane) in [(2, P0), (3, 99), (4, closed)] {
        let told = w.send(AGENT, wait_ok(id, pane));
        assert_eq!(told, [refused(id, NOT_YOURS)], "%{pane}");
    }
    w.ok_ends(P1, 1);

    let mut w = Watch::new("allow = [\"pane.read\"]", Limits::default());
    w.hold(wait_ok(1, P0));
    w.ok_ends(P0, 1);

    let mut w = Watch::new("deny = [\"pane.read\"]", Limits::default());
    let told = w.send(AGENT, wait_ok(1, P1));
    let denied = refusal(&told, 1);
    assert!(denied.starts_with("pane.read denied: "), "{denied}");
    w.ends(&[]);
}

#[test]
fn a_missing_target_is_the_agents_own_pane() {
    let mut w = Watch::standard();
    let mine = wait(1, None, Some("ok"), None, false, LONG);
    assert_eq!(
        w.send(AGENT, mine),
        [refused(1, NOT_YOURS)],
        "%0 is the person's"
    );
    w.wire.hello(OTHER, None);
    w.wire.queued(OTHER);
    let nowhere = wait(1, None, Some("ok"), None, false, LONG);
    assert_eq!(w.send(OTHER, nowhere), [refused(1, NO_ORIGIN)]);
    w.ends(&[]);
}

#[test]
fn bad_bounds_and_patterns_are_refused_at_once() {
    let mut w = Watch::standard();
    let long = "a".repeat(1_025);
    let cases = [
        (
            wait(1, Some(P1), Some("ok"), None, false, 0),
            "timeout must be 1 to 600000 ms, not 0",
        ),
        (
            wait(2, Some(P1), None, Some(600_001), false, LONG),
            "quiet must be 1 to 600000 ms, not 600001",
        ),
        (
            wait(3, Some(P1), Some(&long), None, false, LONG),
            "pattern too long: 1025 bytes, at most 1024",
        ),
    ];
    for (id, (msg, error)) in (1..).zip(cases) {
        assert_eq!(w.send(AGENT, msg), [refused(id, error)]);
    }
    let told = w.send(AGENT, wait(4, Some(P1), Some("("), None, false, LONG));
    let invalid = refusal(&told, 4);
    assert!(invalid.starts_with("invalid pattern: "), "{invalid}");
    w.ends(&[]);
}

#[test]
fn a_wait_does_not_hold_the_reader() {
    let mut w = Watch::standard();
    w.hold(wait_ok(1, P1));
    let listed = w.wire.ask(AGENT, 2, AgentRequest::ListSessions);
    assert!(
        matches!(listed, Ok(AgentReply::Sessions { .. })),
        "{listed:?}"
    );
    w.ok_ends(P1, 1);
}

/// What request 1 is answered when the command it waited on exits.
fn exited() -> ServerMessage {
    waited(1, WaitEnd::Exited, "", false)
}

#[test]
fn until_exit_ends_when_the_command_at_the_call_leaves_the_foreground() {
    let mut w = Watch::waiting_for_exit(COMMAND, LONG);
    w.check(COMMAND);
    w.still_held("the command still runs");
    w.check(SHELL);
    w.ends(&[exited()]);
}

#[test]
fn the_exit_check_runs_on_the_clock_not_per_output() {
    let mut w = Watch::waiting_for_exit(COMMAND, LONG);
    let n = w.group_lookups();
    for _ in 0..100 {
        w.print(P1, b"chunk\n");
    }
    assert_eq!(w.group_lookups(), n, "no lookup per output");
    w.check(COMMAND);
    assert_eq!(w.group_lookups(), n + 1, "one lookup per check");
    w.still_held("the command still runs");
}

/// Runs a wait begun at the shell through `groups`, the foreground group at
/// each exit check in turn, and asserts that it is held until the last one,
/// which ends it.
fn shell_wait_ends_at_the_last(groups: &[Option<u32>]) {
    let mut w = Watch::waiting_for_exit(SHELL, LONG);
    let (last, earlier) = groups.split_last().expect("a group to end on");
    for group in earlier {
        w.group(*group);
        w.due(CHECK_MS);
        w.still_held("the command it waits for has not left");
    }
    w.group(*last);
    w.due(CHECK_MS);
    w.ends(&[exited()]);
}

#[test]
fn a_wait_begun_at_the_shell_waits_for_the_next_command() {
    shell_wait_ends_at_the_last(&[Some(SHELL), Some(COMMAND), Some(SHELL)]);
}

#[test]
fn an_unreadable_foreground_is_ignored_before_the_next_command_starts() {
    shell_wait_ends_at_the_last(&[None, Some(COMMAND), Some(SHELL)]);
}

#[test]
fn a_different_command_replacing_the_one_watched_ends_the_wait() {
    shell_wait_ends_at_the_last(&[Some(COMMAND), Some(COMMAND + 1)]);
}

#[test]
fn a_stall_costs_one_exit_check_not_a_burst_of_catch_up_checks() {
    let mut w = Watch::waiting_for_exit(COMMAND, LONG);
    let n = w.group_lookups();
    w.due(5 * CHECK_MS);
    w.due(0);
    assert_eq!(w.group_lookups(), n + 1, "one check for the whole stall");
    w.due(CHECK_MS);
    assert_eq!(w.group_lookups(), n + 2, "the next is a check later");
}

#[test]
fn an_unreadable_foreground_ends_a_wait_on_a_command() {
    let mut w = Watch::waiting_for_exit(COMMAND, LONG);
    w.group(None);
    w.due(CHECK_MS);
    w.ends(&[exited()]);
}

#[test]
fn a_command_that_leaves_the_foreground_alive_is_still_waited_for() {
    let mut w = Watch::waiting_for_exit(COMMAND, LONG);
    w.alive(Some(COMMAND));
    w.check(SHELL);
    w.still_held("the command was suspended, not ended");
    w.group(None);
    w.due(CHECK_MS);
    w.still_held("the foreground is unreadable but the command lives");
    w.alive(None);
    w.check(SHELL);
    w.ends(&[exited()]);
}

#[test]
fn a_suspended_next_command_is_still_waited_for() {
    let mut w = Watch::waiting_for_exit(SHELL, LONG);
    w.check(COMMAND);
    w.still_held("the next command runs");
    w.alive(Some(COMMAND));
    w.check(SHELL);
    w.still_held("the next command was suspended, not ended");
    w.alive(None);
    w.check(SHELL);
    w.ends(&[exited()]);
}

#[test]
fn a_command_missed_between_checks_leaves_the_timeout() {
    let mut w = Watch::waiting_for_exit(SHELL, 300);
    w.due(300);
    w.ends(&[waited(1, WaitEnd::Timeout, "", false)]);
}

#[test]
fn exit_and_timeout_due_together_end_as_exited() {
    let mut w = Watch::waiting_for_exit(COMMAND, 100);
    w.check(SHELL);
    w.ends(&[exited()]);
}

#[test]
fn an_unreadable_foreground_is_refused_at_the_call() {
    let mut w = Watch::standard();
    w.group(None);
    let told = w.send(AGENT, until_exit(1, LONG));
    let refusal = refused(1, "can't tell what runs in %1's foreground");
    assert_eq!(told, [refusal]);
    w.ends(&[]);
}

#[test]
fn the_pane_closing_ends_an_exit_wait_as_pane_closed() {
    let mut w = Watch::waiting_for_exit(COMMAND, LONG);
    w.print(P1, b"so far");
    w.kill(P1);
    w.ends(&[waited(1, WaitEnd::PaneClosed, "so far", false)]);
}

/// The scene with `pane.read` allowed, wait 1 on `%0` and wait 2 on `%1`,
/// both for `ok`, and each pane having printed a line.
fn reading_both() -> Watch {
    let mut w = Watch::new("allow = [\"pane.read\"]", Limits::default());
    w.hold(wait_ok(1, P0));
    w.hold(wait_ok(2, P1));
    w.print(P0, b"secret\n");
    w.print(P1, b"mine\n");
    assert_eq!(w.wire.queued(AGENT), []);
    w
}

/// Has the state reload `agents`' `[agents]` table.
fn reload(w: &mut Watch, agents: &str) {
    let config = config_from(&format!("[agents]\n{agents}"));
    w.wire.state.handle(StateMsg::ConfigLoaded {
        seq: 0,
        result: Box::new(Ok(loaded_config(config))),
    });
}

#[test]
fn a_reload_that_drops_pane_read_ends_waits_on_others_panes() {
    let mut w = reading_both();
    reload(&mut w, "");
    let told = w.wire.queued(AGENT);
    let denied = refusal(&told, 1).to_owned();
    assert_eq!(denied, NOT_YOURS);
    assert!(!denied.contains("secret"), "{denied}");
    let new = w.send(AGENT, wait_ok(3, P0));
    assert_eq!(refusal(&new, 3), denied, "a new wait is told the same");
    w.print(P1, b"ok");
    w.ends(&[waited(2, WaitEnd::Pattern, "mine\nok", false)]);
}

#[test]
fn a_reload_that_keeps_pane_read_keeps_every_wait() {
    let mut w = reading_both();
    reload(&mut w, "allow = [\"pane.read\"]\n");
    assert_eq!(w.wire.queued(AGENT), []);
    w.print(P0, b"ok");
    assert_eq!(
        w.wire.queued(AGENT),
        [waited(1, WaitEnd::Pattern, "secret\nok", false)]
    );
    w.print(P1, b"ok");
    w.ends(&[waited(2, WaitEnd::Pattern, "mine\nok", false)]);
}

mod after;
mod dead;
