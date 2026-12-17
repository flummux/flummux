//! `new -A`: attaching to a session or creating it, in one request.

use super::wire::Wire;
use super::*;

/// Runs the command lines; the other clients are 1 to 3.
const CLI: u64 = 4;

/// Four clients beside a detached session `name` (`$0`, `%0`) that runs.
fn beside(name: &str) -> Wire {
    let mut wire = Wire::connect(test_config(), INPUT_BACKLOG, CLI);
    wire.request(1, new_detached(name));
    wire.state.start_queued_panes();
    wire.queued(1);
    wire
}

/// `new -A`, with `-s NAME` given a name and `-d` unless `attach`.
fn reusing(name: Option<&str>, attach: bool) -> NewSession {
    NewSession {
        name: name.map(Into::into),
        attach,
        reuse: true,
        ..NewSession::new(SIZE)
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
fn a_missing_session_is_created() {
    let mut wire = beside("work");
    ask(&mut wire, 2, reusing(Some("new"), true));
    assert_eq!(wire.queued(2)[0], attached("new"));
    assert_eq!(sessions(&mut wire), "$1=new (1)\n$0=work (0)\n");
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
    let mut wire = Wire::connect(test_config(), INPUT_BACKLOG, CLI);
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
