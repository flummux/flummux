//! Tests of the view of what the agents of a pane did, over `choose-tree -A`.

use flummux_protocol::ReportedState::Waiting;

use super::agents::{
    IDS, active_pane, assert_a_minute_draws_nothing, is_open, joins, listed, two_agents,
};
use super::preview::divider;
use super::*;
use crate::command::{CommandKind, CommandTarget};
use crate::event_loop::StateMsg;
use crate::floating::{ANSWER_GUARD, Renaming};
use crate::local_time::Zone;
use crate::model::AgentId;
use crate::policy::Denied;
use crate::state::harness::type_bytes_into;
use crate::state::tree::tests::mouse::{LEFT, MOUSE_ON, WHEEL_DOWN, WHEEL_UP, report};
use crate::state::{AgentEvent, AgentHistory, Effect, EntryResult};

/// The time of the harness's clock at its start, in UTC.
const TIME: &str = "2023-11-14 22:13:20";

/// Answers each queued read of the time zone with UTC.
fn zone_comes(h: &mut Harness) {
    let reads = |effect: &Effect| matches!(effect, Effect::ReadZone(_));
    for effect in h.state.take_queued(reads) {
        let Effect::ReadZone(client) = effect else {
            continue;
        };
        let zone = Zone::default();
        h.state.handle(StateMsg::ZoneRead { client, zone });
    }
}

/// Records that agent `n` split `%target`, which went as `result`.
fn split(h: &mut Harness, n: u64, target: u32, result: EntryResult) {
    let event = AgentEvent::Command {
        kind: CommandKind::SplitPane,
        target: Some(CommandTarget::Pane(PaneId(target))),
        result,
    };
    h.state.note_agent(Some(AgentId(n)), event);
}

/// [`two_agents`] under a list opened with [`IDS`], whose first line is `%2`,
/// then `keys` typed and the zone read, and the screen painted.
fn after(toml: &str, keys: &[u8]) -> (Harness, OutboxReceiver, [OutboxReceiver; 2], Painted) {
    let (mut h, mut rx, agents) = two_agents(toml);
    open(&mut h, 1, &IDS);
    h.input(1, keys);
    zone_comes(&mut h);
    let screen = paint(&mut h, &mut rx);
    (h, rx, agents, screen)
}

/// [`after`] `a`, with 30 splits by agent 0 of `%100` to `%129` recorded.
fn many() -> (Harness, OutboxReceiver, [OutboxReceiver; 2], Painted) {
    let (mut h, mut rx, agents, mut screen) = after("", b"a");
    for n in 100..130 {
        split(&mut h, 0, n, EntryResult::Allowed);
    }
    screen.take(&mut rx, &mut h);
    (h, rx, agents, screen)
}

/// The pane that the entry on the first body row of `screen` split.
fn top_of(screen: &Painted) -> String {
    let line = &body(screen)[0];
    let (_, split) = line.split_once("pane.split ").expect(line);
    split.split(':').next().unwrap().to_owned()
}

#[test]
fn a_shows_what_the_agents_of_the_selected_pane_did() {
    let (mut h, mut rx, _agents, mut screen) = after("", b"a");
    let first = [
        format!("{TIME} agent 0: agent.state: allowed"),
        format!("{TIME} agent 0: connected in %2"),
    ];
    assert_eq!(listed(&screen, 2), first);
    assert!(screen.row_text(0).contains(" agent activity in %2 "));
    assert!(screen.row_text(23).contains(" d denied only, q back "));
    split(&mut h, 0, 2, EntryResult::Allowed);
    split(&mut h, 1, 3, EntryResult::Allowed);
    let _other = joins(&mut h, 14, 2, "x\": y");
    screen.take(&mut rx, &mut h);
    let lines = listed(&screen, 4);
    assert_eq!(
        lines[0],
        format!("{TIME} agent 2 \"x\\\": y\": connected in %2")
    );
    assert_eq!(lines[1], format!("{TIME} agent 0: pane.split %2: allowed"));
    assert_eq!(lines[2..], first);
}

#[test]
fn an_entry_wraps_and_its_other_rows_are_indented() {
    let (mut h, mut rx, _agents, mut screen) = after("", b"a");
    let denied = Denied {
        kind: CommandKind::SplitPane,
        reason: "agents may not split a pane of the person's own here at all",
    };
    split(&mut h, 0, 2, EntryResult::Denied(denied));
    screen.take(&mut rx, &mut h);
    let lines = listed(&screen, 4);
    assert!(lines[0].starts_with(&format!("{TIME} agent 0: pane.split %2: denied: agents")));
    assert!(
        lines[1].starts_with("  ") && lines[1].ends_with("here at all"),
        "{lines:?}"
    );
}

#[test]
fn going_back_shows_the_list_with_the_same_line_selected() {
    for back in [&b"q"[..], b"\x07", b"\x1b"] {
        let (mut h, mut rx, _agents, _) = after("", b"ja");
        h.input(1, back);
        h.clock.advance(Duration::from_secs(1));
        h.state.act_on_due_keys();
        let screen = paint(&mut h, &mut rx);
        assert_eq!(body(&screen)[..2], ["(0) %2", "(1) %3"], "{back:?}");
        assert!(
            screen
                .row_text(23)
                .contains("Enter chooses, a activity, q quits")
        );
        assert_eq!(selected_at(&mut h), 1);
        h.input(1, b"\r");
        assert_eq!(active_pane(&h), PaneId(3));
    }
}

#[test]
fn the_preview_goes_with_the_list_and_comes_back_with_it() {
    let (mut h, mut rx, _agents) = two_agents("");
    h.state.pane_output(PaneId(2), b"hello");
    open_showing(&mut h, 1, &IDS);
    let list = paint(&mut h, &mut rx);
    assert!(divider(&list).is_some() && body(&list).contains(&"hello".to_owned()));
    h.input(1, b"a");
    zone_comes(&mut h);
    let screen = paint(&mut h, &mut rx);
    assert!(listed(&screen, 2)[1].ends_with("connected in %2"));
    assert_eq!(divider(&screen), None);
    h.input(1, b"q");
    assert_eq!(body(&paint(&mut h, &mut rx)), body(&list));
}

#[test]
fn choosing_does_nothing_in_the_view() {
    let (mut h, mut rx, _agents, screen) = after(MOUSE_ON, b"a");
    for key in [
        &b"\r"[..],
        b"0",
        b"1",
        b"\x1ba",
        b"v",
        b"<",
        b">",
        b"l",
        b"a",
    ] {
        h.input(1, key);
    }
    report(&mut h, LEFT, 5, 3);
    assert!(is_open(&h));
    assert_eq!(active_pane(&h), PaneId(0));
    assert_eq!(body(&paint(&mut h, &mut rx)), body(&screen));
}

#[test]
fn a_does_nothing_in_a_tree_or_an_empty_list() {
    let (mut h, mut rx, _agents) = two_agents("");
    let before = body(&painted(&mut h, &mut rx, &[]));
    h.input(1, b"a");
    assert_eq!(body(&paint(&mut h, &mut rx)), before);
    open(&mut h, 1, &IDS);
    for agent in [12, 13] {
        h.state.remove_client(ClientId(agent));
    }
    h.state.render_dirty();
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"a");
    let screen = paint(&mut h, &mut rx);
    assert_eq!(listed(&screen, 1), ["no agent is running in a pane"]);
}

/// Paints `screen`, a view of `%2`, and asserts that the newest of its three
/// entries is that agent 0 left.
#[track_caller]
fn assert_view_says_it_left(h: &mut Harness, rx: &mut OutboxReceiver, screen: &mut Painted) {
    screen.take(rx, h);
    let left = format!("{TIME} agent 0: disconnected");
    assert_eq!(listed(screen, 3)[0], left);
}

#[test]
fn the_view_outlives_the_agent_and_the_pane() {
    let (mut h, mut rx, _agents, mut screen) = after("", b"a");
    h.state.remove_client(ClientId(12));
    assert_view_says_it_left(&mut h, &mut rx, &mut screen);
    h.run(human(1), Command::KillPane { pane: PaneId(2) })
        .unwrap();
    assert_view_says_it_left(&mut h, &mut rx, &mut screen);
    h.input(1, b"q");
    screen.take(&mut rx, &mut h);
    assert_eq!(listed(&screen, 1), ["(0) %3"]);
    h.input(1, b"\r");
    assert_eq!(active_pane(&h), PaneId(0), "the list pauses");
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"\r");
    assert_eq!(active_pane(&h), PaneId(3));
}

#[test]
fn the_view_outlives_the_last_agent() {
    let (mut h, mut rx, _agents, mut screen) = after("", b"a");
    for agent in [12, 13] {
        h.state.remove_client(ClientId(agent));
    }
    assert_view_says_it_left(&mut h, &mut rx, &mut screen);
    h.input(1, b"q");
    screen.take(&mut rx, &mut h);
    assert_eq!(listed(&screen, 1), ["no agent is running in a pane"]);
    assert!(is_open(&h));
}

#[test]
fn output_and_time_draw_nothing_under_the_view() {
    let (mut h, mut rx) = two_sessions();
    let _agent = h.agent_in(12, 0, Waiting);
    open_showing(&mut h, 1, &["-A", "-F", "#{history_size}"]);
    h.input(1, b"a");
    zone_comes(&mut h);
    paint(&mut h, &mut rx);
    h.state
        .pane_output(PaneId(0), "line\r\n".repeat(50).as_bytes());
    assert_no_frame(&mut h, &mut rx);
    assert_a_minute_draws_nothing(&mut h, &mut rx);
}

#[test]
fn a_command_elsewhere_draws_nothing_under_the_view() {
    let (mut h, mut rx, _agents, _) = after("", b"a");
    h.run(human(2), type_bytes_into(0, b"x")).unwrap();
    assert_no_frame(&mut h, &mut rx);
}

#[test]
fn nothing_shows_until_the_zone_is_there() {
    let (mut h, mut rx, _agents) = two_agents("");
    open(&mut h, 1, &IDS);
    h.input(1, b"a");
    let mut screen = paint(&mut h, &mut rx);
    assert_eq!(listed(&screen, 0), [""; 0]);
    zone_comes(&mut h);
    screen.take(&mut rx, &mut h);
    assert!(listed(&screen, 2)[1].ends_with("connected in %2"));
}

#[test]
fn a_late_zone_does_nothing() {
    let late = |h: &mut Harness, client| {
        let zone = Zone::default();
        h.state.handle(StateMsg::ZoneRead { client, zone });
    };
    let (mut h, mut rx, _agents) = two_agents("");
    open(&mut h, 1, &IDS);
    h.input(1, b"aq");
    late(&mut h, ClientId(1));
    assert_eq!(listed(&paint(&mut h, &mut rx), 2), ["(0) %2", "(1) %3"]);
    h.input(1, b"aqq");
    late(&mut h, ClientId(1));
    assert!(!is_open(&h));
    late(&mut h, ClientId(99));
}

#[test]
fn a_prompt_shows_over_the_view() {
    let (mut h, mut rx, _agents, screen) = after("", b"a");
    let renaming = Renaming::Window(WindowId(0));
    h.state.open_rename_prompt(ClientId(1), renaming).unwrap();
    h.input(1, b"q\rq");
    assert_eq!(h.window_of(0).name, "shq");
    assert_eq!(
        body(&paint(&mut h, &mut rx)),
        body(&screen),
        "the view pauses"
    );
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"q");
    assert_eq!(body(&paint(&mut h, &mut rx))[0], "(0) %2");
}

#[test]
fn a_view_with_nothing_kept_says_so() {
    let (mut h, mut rx, _agents) = two_agents("");
    open(&mut h, 1, &IDS);
    h.state.agent_history = AgentHistory::default();
    h.input(1, b"a");
    zone_comes(&mut h);
    let screen = paint(&mut h, &mut rx);
    assert_eq!(
        listed(&screen, 1),
        ["no agent activity is kept for this pane"]
    );
}

#[test]
fn an_agent_can_open_the_list_but_never_the_view() {
    let (mut h, mut rx, _agents) =
        two_agents("[agents]\nallow = [\"client.message\"]\ninput = \"any\"\n");
    let agent = h.state.agent_actor(ClientId(12)).unwrap();
    let list = |h: &mut Harness| {
        let args = ["choose-tree", "-A", "-N", "-F", "#{pane_id}"].map(str::to_owned);
        let Ok(Binding::ChooseTree(options)) = parse_args(&args) else {
            panic!("a choose-tree");
        };
        let client = ClientId(1);
        h.run(agent, Command::ChooseTree { client, options })
            .unwrap();
    };
    list(&mut h);
    for pane in 0..4 {
        h.run(agent, type_bytes_into(pane, b"a")).unwrap();
    }
    assert_eq!(body(&paint(&mut h, &mut rx))[0], "(0) %2", "still the list");
    h.input(1, b"a");
    zone_comes(&mut h);
    let title = |screen: Painted| screen.row_text(0);
    assert!(title(paint(&mut h, &mut rx)).contains("agent activity in %2"));
    list(&mut h);
    assert!(
        title(paint(&mut h, &mut rx)).contains("choose-tree"),
        "a new list replaces it"
    );
}

#[test]
fn keys_typed_behind_a_reach_the_view() {
    let (mut h, mut rx, _agents, mut screen) = many();
    h.input(1, b"q");
    h.input(1, b"ajj");
    zone_comes(&mut h);
    screen.take(&mut rx, &mut h);
    assert_eq!(top_of(&screen), "%127");
    h.input(1, b"q");
    h.input(1, b"aq\r");
    assert!(!is_open(&h));
    assert_eq!(active_pane(&h), PaneId(2), "Enter chose from the list");
}

#[test]
fn what_is_read_stays_when_entries_come_and_go() {
    let (mut h, mut rx, _agents, mut screen) = many();
    assert_eq!(top_of(&screen), "%129");
    h.input(1, b"jj");
    split(&mut h, 0, 200, EntryResult::Allowed);
    screen.take(&mut rx, &mut h);
    assert_eq!(top_of(&screen), "%127");
    h.input(1, b"g");
    split(&mut h, 0, 201, EntryResult::Allowed);
    screen.take(&mut rx, &mut h);
    assert_eq!(top_of(&screen), "%201");
}

#[test]
fn the_wheel_scrolls_the_view() {
    let (mut h, mut rx, _agents) = two_agents(MOUSE_ON);
    open(&mut h, 1, &IDS);
    h.input(1, b"a");
    for n in 100..130 {
        split(&mut h, 0, n, EntryResult::Allowed);
    }
    zone_comes(&mut h);
    report(&mut h, WHEEL_DOWN, 5, 5);
    assert_eq!(top_of(&paint(&mut h, &mut rx)), "%128");
    report(&mut h, WHEEL_UP, 5, 5);
    assert_eq!(top_of(&paint(&mut h, &mut rx)), "%129");
    h.input(1, b"q");
    assert_eq!(selected_at(&mut h), 0, "the list did not move");
}

#[test]
fn the_last_line_counts_what_was_dropped() {
    let (mut h, mut rx, _agents, _) = after("", b"a");
    for n in 0..210 {
        split(&mut h, 0, n, EntryResult::Allowed);
    }
    h.input(1, b"G");
    let lines = body(&paint(&mut h, &mut rx));
    assert_eq!(lines[21], "older entries dropped: 12 (all agents)");
    assert_eq!(
        lines[20],
        format!("{TIME} agent 0: pane.split %10: allowed")
    );
}

#[test]
fn a_resize_keeps_the_entry_on_the_first_row() {
    let (mut h, mut rx, _agents, _) = many();
    h.input(1, b"jjj");
    for cols in [40, 100] {
        h.resize(1, Size::new(cols, 24)).unwrap();
        let screen = paint(&mut h, &mut rx);
        assert!(body(&screen)[0].starts_with(TIME), "{cols}");
        assert!(body(&screen)[..2].concat().contains("%126"), "{cols}");
    }
}

#[test]
fn a_view_that_a_resize_brings_to_the_newest_entry_follows() {
    let (mut h, mut rx, _agents, _) = many();
    h.input(1, b"j");
    for (rows, top) in [(50, "%129"), (24, "%129")] {
        h.resize(1, Size::new(80, rows)).unwrap();
        assert_eq!(top_of(&paint(&mut h, &mut rx)), top, "{rows}");
    }
    split(&mut h, 0, 200, EntryResult::Allowed);
    assert_eq!(top_of(&paint(&mut h, &mut rx)), "%200");
}

#[test]
fn the_smallest_screen_scrolls_to_the_end() {
    let (mut h, mut rx, _agents, _) = after("", b"a");
    h.resize(1, Size::new(12, 3)).unwrap();
    assert_eq!(body(&paint(&mut h, &mut rx)), ["2023-1"]);
    h.input(1, b"G");
    assert_eq!(body(&paint(&mut h, &mut rx)), ["  %2"]);
    h.resize(1, Size::new(11, 3)).unwrap();
    assert!(!is_open(&h));
}

#[test]
fn d_shows_only_what_was_denied_or_refused_and_keeps_the_place() {
    let (mut h, mut rx, _agents, mut screen) = after("", b"ad");
    assert_eq!(listed(&screen, 1), ["nothing was denied or refused"]);
    assert!(
        screen
            .row_text(0)
            .contains(" agent activity in %2, denied only ")
    );
    assert!(screen.row_text(23).contains(" d everything, q back "));
    for n in 100..160 {
        let refused = n % 2 == 0;
        let result = if refused {
            EntryResult::Refused
        } else {
            EntryResult::Allowed
        };
        split(&mut h, 0, n, result);
    }
    screen.take(&mut rx, &mut h);
    assert_eq!(top_of(&screen), "%158");
    assert!(
        body(&screen)
            .iter()
            .all(|line| line.ends_with("refused by the user"))
    );
    h.input(1, b"djjjj");
    screen.take(&mut rx, &mut h);
    assert_eq!(top_of(&screen), "%155");
    h.input(1, b"d");
    screen.take(&mut rx, &mut h);
    assert_eq!(top_of(&screen), "%154", "the next older one that is shown");
    h.input(1, b"d");
    screen.take(&mut rx, &mut h);
    assert_eq!(top_of(&screen), "%155");
}

/// [`after`] `a`, with 30 refused splits by agent 0 of `%100` to `%129`
/// recorded, then allowed ones of `%130` and `%131`, `keys` typed and a
/// refused split of `%200` recorded.
fn refused_after(keys: &[u8]) -> (Harness, OutboxReceiver, [OutboxReceiver; 2], Painted) {
    let (mut h, mut rx, agents, mut screen) = after("", b"a");
    for n in 100..132 {
        let refused = n < 130;
        let result = if refused {
            EntryResult::Refused
        } else {
            EntryResult::Allowed
        };
        split(&mut h, 0, n, result);
    }
    screen.take(&mut rx, &mut h);
    h.input(1, keys);
    screen.take(&mut rx, &mut h);
    split(&mut h, 0, 200, EntryResult::Refused);
    screen.take(&mut rx, &mut h);
    (h, rx, agents, screen)
}

#[test]
fn a_new_denial_shows_when_d_left_the_newest_one_on_the_first_row() {
    for keys in [&b"jd"[..], b"jdk"] {
        let (mut h, mut rx, _agents, mut screen) = refused_after(keys);
        assert_eq!(top_of(&screen), "%200", "{keys:?}");
        h.input(1, b"d");
        screen.take(&mut rx, &mut h);
        assert_eq!(top_of(&screen), "%130", "a second d brings it back");
    }
}

#[test]
fn a_second_d_does_not_undo_scrolling() {
    for (keys, top) in [(&b"jdjd"[..], "%128"), (b"jdgd", "%200")] {
        let (_h, _rx, _agents, screen) = refused_after(keys);
        assert_eq!(top_of(&screen), top, "{keys:?}");
    }
}
