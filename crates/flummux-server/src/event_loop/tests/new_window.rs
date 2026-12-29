//! `new-window` command lines that say where the window goes, what it runs
//! and whether it is selected, run against the whole state.

use super::buffers::detached;
use super::wire::Wire;
use super::*;
use crate::start_dir::StartDir;
use crate::testing::config_from;

/// Detached sessions `a` (`%0`), `work` (`%1`) and `7` (`%2`), each of one
/// window. Client 1 runs command lines.
fn scene() -> Wire {
    detached(test_config(), &["a", "work", "7"])
}

/// Has client 1 run `line` in `%0`, starts the pane it makes, and returns
/// its error, if any.
fn run(wire: &mut Wire, line: &[&str]) -> Option<String> {
    wire.request(1, command(line, Some(0)));
    wire.state.start_queued_panes();
    match wire.queued(1).as_slice() {
        [ServerMessage::CommandResult { error, .. }] => error.clone(),
        told => panic!("{line:?}: {told:?}"),
    }
}

/// [`run`] of `new-window` with `args`.
fn open(wire: &mut Wire, args: &[&str]) -> Option<String> {
    let line: Vec<&str> = ["new-window"].iter().chain(args).copied().collect();
    run(wire, &line)
}

/// Every window: its session and index, its pane, and `*` if it is the one
/// its session shows.
fn listed(wire: &mut Wire) -> String {
    let format = "#{session_name}:#{window_index}#{?window_active,*,} #{pane_id}";
    let listed = wire.command_line(1, &["list-panes", "-a", "-F", format]);
    listed.lines().collect::<Vec<_>>().join(", ")
}

#[test]
fn a_window_opens_where_its_target_says() {
    for (target, expected) in [
        ("work", "7:0* %2, a:0* %0, work:0 %1, work:1* %3"),
        ("work:", "7:0* %2, a:0* %0, work:0 %1, work:1* %3"),
        ("$1:5", "7:0* %2, a:0* %0, work:0 %1, work:5* %3"),
        (":3", "7:0* %2, a:0 %0, a:3* %3, work:0* %1"),
        ("=3", "7:0* %2, a:0 %0, a:3* %3, work:0* %1"),
        (":", "7:0* %2, a:0 %0, a:1* %3, work:0* %1"),
        ("7", "7:0* %2, a:0 %0, a:7* %3, work:0* %1"),
        ("7:", "7:0 %2, 7:1* %3, a:0* %0, work:0* %1"),
    ] {
        let mut wire = scene();
        assert_eq!(open(&mut wire, &["-t", target]), None, "{target}");
        assert_eq!(listed(&mut wire), expected, "{target}");
    }
}

#[test]
fn a_window_opened_with_d_is_not_selected() {
    let mut wire = scene();
    assert_eq!(open(&mut wire, &["-d", "htop"]), None);
    assert_eq!(open(&mut wire, &["-d", "-t", "work", "less", "-R"]), None);
    let expected = "7:0* %2, a:0* %0, a:1 %3, work:0* %1, work:1 %4";
    assert_eq!(listed(&mut wire), expected);
    let argv = wire.start_argvs();
    assert_eq!(argv[3], ["/bin/sh", "-c", "htop"]);
    assert_eq!(argv[4], ["less", "-R"]);
}

#[test]
fn a_place_that_is_taken_or_does_not_exist_opens_nothing() {
    let mut wire = scene();
    let before = listed(&mut wire);
    for (target, why) in [
        ("work:0", "create window failed: index 0 in use"),
        ("0", "create window failed: index 0 in use"),
        ("@1", "create window failed: index 0 in use"),
        ("nope", "can't find session: nope"),
        ("nope:3", "can't find session: nope"),
        ("$9", "can't find session: $9"),
        ("@9", "can't find window: @9"),
        ("work:x", "invalid window index in target \"work:x\""),
    ] {
        let error = open(&mut wire, &["-t", target]);
        assert_eq!(error.as_deref(), Some(why), "{target}");
    }
    assert_eq!(listed(&mut wire), before);
    assert_eq!(wire.started(), 3);
}

#[test]
fn a_start_directory_is_that_of_the_session_the_window_opens_in() {
    let mut wire = scene();
    let dir = "/srv/#{session_name}/#{pane_id}";
    assert_eq!(open(&mut wire, &["-c", dir, "-t", "work"]), None);
    assert_eq!(open(&mut wire, &["-c", dir]), None);
    let dirs = wire.start_dirs();
    assert_eq!(dirs[3], StartDir::Named("/srv/work/%1".into()));
    assert_eq!(dirs[4], StartDir::Named("/srv/a/%0".into()));
}

#[test]
fn a_key_opens_a_window_elsewhere_and_its_client_stays() {
    let config = "[options]\nstatus = \"off\"\n[bindings]\ng = \"new-window -t work htop\"\n";
    let mut wire = detached(config_from(config), &["a", "work"]);
    wire.attach(2, "a");
    wire.request(2, ClientMessage::Input(b"\x02g".to_vec()));
    assert_eq!(listed(&mut wire), "a:0* %0, work:0 %1, work:1* %2");
    let shown = wire.state.focus(ClientId(2)).map(|focus| focus.pane);
    assert_eq!(shown, Some(PaneId(0)));
}

#[test]
fn a_branch_of_if_pane_command_opens_a_window_elsewhere() {
    let mut wire = scene();
    let branch = "new-window -d -t work htop";
    let line = ["if-pane-command", "^nomatch$", "kill-server", branch];
    assert_eq!(run(&mut wire, &line), None);
    let expected = "7:0* %2, a:0* %0, work:0* %1, work:1 %3";
    assert_eq!(listed(&mut wire), expected);
}

#[test]
fn an_index_is_taken_from_the_moment_it_is_asked_for() {
    let mut wire = scene();
    let line = ["new-window", "-t", ":5"];
    wire.request(1, command(&line, Some(0)));
    let second = wire.run(1, &line, Some(0));
    let why = "create window failed: index 5 in use";
    assert_eq!(second.as_deref(), Some(why));
}

#[test]
fn the_highest_index_leaves_the_lowest_free_one_for_the_next_window() {
    let mut wire = scene();
    assert_eq!(open(&mut wire, &["-t", ":4294967295"]), None);
    assert_eq!(open(&mut wire, &[]), None);
    let expected = "7:0* %2, a:0 %0, a:1* %4, a:4294967295 %3, work:0* %1";
    assert_eq!(listed(&mut wire), expected);
    let past = open(&mut wire, &["-t", ":4294967296"]);
    let why = "invalid window index in target \":4294967296\"";
    assert_eq!(past.as_deref(), Some(why));
}
