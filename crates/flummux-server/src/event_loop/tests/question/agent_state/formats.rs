//! The format variables of the agent in a pane.

use super::*;

/// Every variable of an agent, for each pane.
const LISTING: [&str; 4] = [
    "list-panes",
    "-a",
    "-F",
    "#{pane_id}|#{pane_agent}|#{pane_agent_state}|#{pane_agent_since}|#{window_agent_state}",
];

impl Scene {
    /// What [`LISTING`] prints.
    fn listed(&mut self) -> String {
        self.wire.command_line(OTHER, &LISTING)
    }

    /// Has client [`SECOND_AGENT`] say hello as `name`, started in `%pane`.
    fn joins(&mut self, pane: u32, name: &str) {
        self.wire
            .request(SECOND_AGENT, agent::hello(Some(pane), Some(name)));
        self.wire.queued(SECOND_AGENT);
    }

    /// Splits `%0`, making `%1`.
    fn splits(&mut self) {
        self.input(PERSON, b"\x02%");
        self.wire.state.start_queued_panes();
    }
}

#[test]
fn a_pane_shows_its_agent_until_it_has_left() {
    let mut s = Scene::new("");
    s.splits();
    s.after(SECOND);
    s.reports(AGENT, Working);
    assert_eq!(
        s.listed(),
        "%0|test agent|working|1700000001|working\n%1||||working\n"
    );
    s.disconnect(AGENT);
    assert_eq!(s.listed(), "%0||||\n%1||||\n");
}

#[test]
fn a_listing_shows_how_long_a_state_has_lasted() {
    let mut s = Scene::working("");
    s.after(SECOND * 61);
    let age = ["list-panes", "-a", "-F", "#{t/r:pane_agent_since}"];
    assert_eq!(s.wire.command_line(OTHER, &age), "1m1s\n");
}

#[test]
fn the_label_is_that_of_the_agent_connected_longest() {
    let mut s = Scene::working("");
    s.after(SECOND);
    s.joins(0, "hook");
    assert_eq!(s.listed(), "%0|test agent|working|1700000000|working\n");
    s.disconnect(AGENT);
    assert_eq!(s.listed(), "%0|hook|working|1700000000|working\n");
}

#[test]
fn a_window_shows_the_most_urgent_state_of_its_panes() {
    let mut s = Scene::working("");
    s.splits();
    s.joins(1, "codex");
    s.reports(SECOND_AGENT, Waiting);
    let windows = ["list-windows", "-a", "-F", "#{window_agent_state}"];
    assert_eq!(s.wire.command_line(OTHER, &windows), "waiting\n");
    s.reports(SECOND_AGENT, Idle);
    assert_eq!(s.wire.command_line(OTHER, &windows), "working\n");
    s.disconnect(AGENT);
    assert_eq!(s.wire.command_line(OTHER, &windows), "idle\n");
    s.disconnect(SECOND_AGENT);
    assert_eq!(s.wire.command_line(OTHER, &windows), "\n");
}

#[test]
fn a_finished_agent_is_more_urgent_than_a_working_one() {
    let mut s = Scene::working("");
    s.splits();
    s.joins(1, "codex");
    s.reports(SECOND_AGENT, Working);
    s.person_leaves();
    s.reports(AGENT, Idle);
    let states = [
        "list-panes",
        "-a",
        "-F",
        "#{pane_agent_state} #{window_agent_state}",
    ];
    let listed = s.wire.command_line(OTHER, &states);
    assert!(
        listed.starts_with("finished finished\nworking finished\n"),
        "{listed}"
    );
}

#[test]
fn an_agents_name_is_listed_as_text() {
    let mut s = Scene::outside("");
    s.joins(0, "a\\b\x1b#[fg=red]#{pane_id}");
    let name = ["list-panes", "-a", "-F", "#{pane_agent}"];
    assert_eq!(
        s.wire.command_line(OTHER, &name),
        "a\\134b\u{FFFD}#[fg=red]#{pane_id}\n"
    );
}
