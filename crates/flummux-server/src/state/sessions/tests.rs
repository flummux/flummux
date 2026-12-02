use std::path::Path;

use flummux_protocol::ServerMessage;

use super::super::harness::{
    CWD, Command, Harness, PaneId, PaneRequest, WindowId, agent, human, new_session, session_name,
};
use super::*;

#[test]
fn new_session_has_window_zero_with_its_pane_active() {
    let mut h = Harness::with_session();
    let session = h.session(0);
    assert_eq!(session.windows.len(), 1);
    let window = session.active_window().unwrap();
    assert_eq!((window.id, window.index), (WindowId(0), 0));
    assert_eq!(window.active, PaneId(0));
    assert_eq!(window.last_active, None);
    assert!(!window.zoomed);
    assert_eq!(session.last_window, None);
    assert_eq!(h.pane(0).size, Size::new(80, 24));
    assert_eq!(session.cwd.as_deref(), Some(Path::new(CWD)));
    h.create(None);
    let second = h.session(1).active_window().unwrap();
    assert_eq!((second.id, second.index), (WindowId(1), 0));
}

#[test]
fn session_names_default_to_lowest_free_integer() {
    let mut h = Harness::safe();
    let first = h.create(None);
    let second = h.create(None);
    assert_eq!(session_name(&first), "0");
    assert_eq!(session_name(&second), "1");
    let Outcome::SessionCreated { session, .. } = first else {
        panic!("expected a created session");
    };
    h.state.remove_session(session);
    assert_eq!(session_name(&h.create(None)), "0");
}

#[test]
fn duplicate_and_invalid_names_are_rejected() {
    let mut h = Harness::safe();
    h.create(Some("a"));
    let again = h.run(human(0), new_session(Some("a")));
    assert!(matches!(again, Err(CommandError::DuplicateSession(n)) if n == "a"));
    for bad in [
        "a:b",
        "a.b",
        "",
        "a\x1b[2J",
        "a\nb",
        "\u{9b}",
        &"x".repeat(65),
    ] {
        let result = h.run(human(0), new_session(Some(bad)));
        assert!(matches!(result, Err(CommandError::InvalidSessionName(_))));
    }
    assert_eq!(h.spawned.lock().unwrap().len(), 1);
}

#[test]
fn attach_without_target_uses_last_used() {
    let mut h = Harness::safe();
    let _rx = h.client(1, 80, 24);
    h.create(Some("a"));
    h.create(Some("b"));
    let outcome = h.attach(1, None).unwrap();
    assert_eq!(session_name(&outcome), "b");
    h.attach(1, Some("a")).unwrap();
    h.detach(1);
    assert_eq!(session_name(&h.attach(1, None).unwrap()), "a");
}

#[test]
fn attach_without_target_falls_back_to_the_most_recently_used_survivor() {
    let mut h = Harness::safe();
    let _rx = h.client(1, 80, 24);
    let Outcome::SessionCreated { session: a, .. } = h.create(Some("a")) else {
        panic!("expected a created session");
    };
    h.create(Some("b"));
    h.create(Some("c"));
    h.attach(1, Some("b")).unwrap();
    h.attach(1, Some("a")).unwrap();
    h.detach(1);
    h.state.remove_session(a);
    // `c` has the highest id, but `b` was used more recently.
    assert_eq!(session_name(&h.attach(1, None).unwrap()), "b");
}

#[test]
fn attach_to_missing_session_errors() {
    let mut h = Harness::safe();
    let _rx = h.client(1, 80, 24);
    assert!(matches!(h.attach(1, None), Err(CommandError::NoSessions)));
    assert!(matches!(
        h.attach(1, Some("x")),
        Err(CommandError::NoSessions)
    ));
    h.create(Some("a"));
    assert!(matches!(
        h.attach(1, Some("x")),
        Err(CommandError::SessionNotFound(n)) if n == "x"
    ));
    assert!(matches!(
        h.attach(9, Some("a")),
        Err(CommandError::ClientNotFound(ClientId(9)))
    ));
}

#[test]
fn detach_sends_detached_requested() {
    let (mut h, mut rx) = Harness::viewing(16);
    h.detach(1);
    assert_eq!(
        rx.try_recv().unwrap(),
        ServerMessage::Detached {
            reason: DetachReason::Requested
        }
    );
}

#[test]
fn removing_attached_client_detaches_it() {
    let mut h = Harness::safe();
    let _a = h.client(1, 80, 24);
    let _b = h.client(2, 40, 10);
    h.create(Some("a"));
    h.attach(1, Some("a")).unwrap();
    h.attach(2, Some("a")).unwrap();
    h.requests(0);
    h.state.remove_client(ClientId(2));
    assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 24))]);
    assert!(h.state.locate(PaneId(0)).is_some());
    assert!(!h.state.is_empty());
    h.state.remove_client(ClientId(1));
    h.state.remove_client(ClientId(1));
    assert!(!h.state.is_empty());
    h.state.remove_session(SessionId(0));
    assert!(h.state.is_empty());
}

#[test]
fn dispatch_denies_agent_detach_in_safe_mode() {
    let mut h = Harness::safe();
    let _rx = h.client(1, 80, 24);
    let detach = Command::DetachClient {
        client: ClientId(1),
    };
    assert!(matches!(
        h.run(agent(7), detach),
        Err(CommandError::Denied(_))
    ));
}
