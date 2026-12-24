//! `session_activity`, as a script that lists the sessions sees it.

use super::wire::Wire;
use super::*;

/// The listing the issue asks for.
const LISTING: [&str; 3] = [
    "list-sessions",
    "-F",
    "#{session_id} #{session_activity} #{session_name}",
];

/// Client 2 beside detached sessions `a` (`$0`, `%0`) and `b` (`$1`, `%1`),
/// and client 1, attached to nothing.
fn a_and_b() -> Wire {
    let mut wire = Wire::connect(test_config(), INPUT_BACKLOG, 2);
    wire.request(2, new_detached("a"));
    wire.request(2, new_detached("b"));
    wire.state.start_queued_panes();
    wire.queued(2);
    wire
}

#[test]
fn a_listing_says_when_each_session_was_last_used() {
    let mut wire = a_and_b();
    let minute = Duration::from_secs(60);
    let unused = "$0 1700000000 a\n$1 1700000000 b\n";
    wire.clock.advance(minute);
    assert_eq!(wire.command_line(2, &LISTING), unused);
    assert_eq!(
        wire.command_line(2, &LISTING),
        unused,
        "a listing is no use"
    );

    wire.request(1, attach_session("b", SIZE));
    let attached = "$0 1700000000 a\n$1 1700000060 b\n";
    assert_eq!(wire.command_line(2, &LISTING), attached);

    wire.clock.advance(minute);
    wire.command_line(2, &["switch-client", "-t", "a"]);
    let moved = "$0 1700000120 a\n$1 1700000060 b\n";
    assert_eq!(wire.command_line(2, &LISTING), moved);

    wire.clock.advance(minute);
    wire.command_line(2, &["switch-client", "-t", "a"]);
    let named = "$0 1700000180 a\n$1 1700000060 b\n";
    assert_eq!(
        wire.command_line(2, &LISTING),
        named,
        "a was on show already"
    );

    wire.clock.advance(minute);
    let found = NewSession {
        name: Some("b".into()),
        reuse: true,
        ..NewSession::new(SIZE)
    };
    wire.request(2, ClientMessage::NewSession(found));
    wire.queued(2);
    assert_eq!(
        wire.command_line(2, &LISTING),
        named,
        "new -A -d attaches nobody"
    );
}

#[test]
fn every_kind_of_row_has_its_sessions_activity() {
    let mut wire = a_and_b();
    let format = "#{session_activity}";
    for line in [
        &["list-windows", "-t", "a", "-F", format][..],
        &["list-panes", "-t", "a", "-F", format],
        &["display-message", "-p", "-t", "%0", format],
    ] {
        assert_eq!(wire.command_line(2, line), "1700000000\n", "{line:?}");
    }
}
