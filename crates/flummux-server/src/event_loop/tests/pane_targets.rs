//! Command lines that name the pane they act on, run against the whole
//! state.

use super::buffers::detached;
use super::scripting::split;
use super::wire::Wire;
use super::*;

/// Detached sessions `a`, whose window holds `%0`, `%3` and `%2` from left to
/// right with `%3` active, and `b`, whose window holds `%1`. Client 1 runs
/// command lines.
fn scene() -> Wire {
    let mut wire = detached(test_config(), &["a", "b"]);
    split(&mut wire.state, 0);
    split(&mut wire.state, 0);
    wire
}

/// Every pane: its window, its id, and whether it is its window's active pane.
fn listed(wire: &mut Wire) -> String {
    let format = "#{session_name}:#{window_index} #{pane_id} #{pane_active}";
    wire.command_line(1, &["list-panes", "-a", "-F", format])
}

/// What `format` says of `pane`.
fn shows(wire: &mut Wire, pane: &str, format: &str) -> String {
    let line = ["display-message", "-p", "-t", pane, format];
    wire.command_line(1, &line).trim_end().to_owned()
}

#[test]
fn select_pane_names_a_pane_without_showing_its_window() {
    let mut wire = scene();
    assert_eq!(wire.run(1, &["break-pane"], Some(2)), None);
    assert_eq!(wire.run(1, &["select-pane", "-t", "%0"], Some(1)), None);
    assert_eq!(
        listed(&mut wire),
        "a:0 %0 1\na:0 %3 0\na:1 %2 1\nb:0 %1 1\n"
    );
    assert_eq!(shows(&mut wire, "%2", "#{window_active}"), "1");
}

#[test]
fn select_pane_steps_from_the_pane_it_names() {
    let mut wire = scene();
    for (line, active) in [
        (&["selectp", "-t", "%2"][..], "%2"),
        (&["select-pane", "-R", "-t", "%0"], "%3"),
        (&["select-pane", "-l", "-t", "%0"], "%2"),
        (&["select-pane", "-t", "%2", "-L"], "%3"),
    ] {
        assert_eq!(wire.run(1, line, Some(1)), None, "{line:?}");
        assert_eq!(shows(&mut wire, "a:0", "#{pane_id}"), active, "{line:?}");
    }
}

#[test]
fn resize_pane_moves_the_border_of_the_pane_it_names() {
    let mut wire = scene();
    let width = |wire: &mut Wire| -> u16 {
        wire.state.render_dirty();
        shows(wire, "%0", "#{pane_width}").parse().unwrap()
    };
    let (before, panes) = (width(&mut wire), listed(&mut wire));
    let line = ["resize-pane", "-t", "%0", "-R", "1"];
    assert_eq!(wire.run(1, &line, Some(1)), None);
    assert_eq!(width(&mut wire), before + 1);
    assert_eq!(listed(&mut wire), panes, "nothing was selected");
}

#[test]
fn resize_pane_zooms_the_pane_or_the_windows_active_pane_it_names() {
    let mut wire = scene();
    for (target, active, zoomed) in [("%0", "%0", "1"), ("%2", "%0", "0"), ("a:0", "%0", "1")] {
        assert_eq!(wire.run(1, &["resizep", "-Z", "-t", target], Some(1)), None);
        let state = shows(&mut wire, "a:0", "#{pane_id} #{window_zoomed_flag}");
        assert_eq!(state, format!("{active} {zoomed}"), "{target}");
    }
    let resize = ["resize-pane", "-t", "%2", "-L"];
    assert_eq!(wire.run(1, &resize, Some(1)), None);
    assert_eq!(shows(&mut wire, "a:0", "#{window_zoomed_flag}"), "0");
}

#[test]
fn break_pane_moves_the_pane_it_names_to_the_current_session() {
    let mut wire = scene();
    assert_eq!(wire.run(1, &["break-pane", "-s", "%2"], Some(1)), None);
    assert_eq!(
        listed(&mut wire),
        "a:0 %0 0\na:0 %3 1\nb:0 %1 1\nb:1 %2 1\n"
    );
    assert_eq!(shows(&mut wire, "%2", "#{window_active}"), "1");
    assert_eq!(wire.run(1, &["breakp", "-d", "-s", "%0"], Some(1)), None);
    assert_eq!(
        shows(&mut wire, "%0", "#{session_name} #{window_active}"),
        "b 0"
    );
}

#[test]
fn only_a_break_that_names_its_pane_moves_a_whole_window() {
    let mut wire = scene();
    let refused = wire.run(1, &["break-pane"], Some(1));
    assert_eq!(refused.as_deref(), Some("can't break with only one pane"));
    assert_eq!(wire.run(1, &["break-pane", "-s", "%1"], Some(1)), None);
    assert_eq!(
        listed(&mut wire),
        "a:0 %0 0\na:0 %3 1\na:0 %2 0\nb:1 %1 1\n"
    );
}

#[test]
fn a_branch_names_a_pane() {
    let mut wire = scene();
    wire.run_in_every_pane("sh");
    let line = [
        "if-pane-command",
        "^sh$",
        "select-pane -t %0",
        "kill-server",
    ];
    assert_eq!(wire.run(1, &line, Some(1)), None);
    assert_eq!(shows(&mut wire, "a:0", "#{pane_id}"), "%0");
}

#[test]
fn a_target_that_names_nothing_changes_nothing() {
    let mut wire = scene();
    let before = listed(&mut wire);
    for line in [
        &["select-pane", "-t", "%99"][..],
        &["select-pane", "-t", "%99", "-L"],
        &["resize-pane", "-t", "%99", "-L"],
        &["resize-pane", "-t", "%99", "-Z"],
        &["break-pane", "-s", "%99"],
    ] {
        let error = wire.run(1, line, Some(1));
        assert_eq!(error.as_deref(), Some("can't find pane: %99"), "{line:?}");
    }
    assert_eq!(listed(&mut wire), before);
}
