//! What an agent types, mapped in `agent/input.rs`, through the wire path:
//! an `AgentRequest` from an agent connection, answered by the state.

use flummux_protocol::{AgentReply, AgentRequest, KeyInput};

use super::agent::split;
use super::wire::Wire;
use super::*;
use crate::testing::PaneRequest;

/// How an agent is refused typing into another's pane under the default
/// `[agents] input = "own-panes"`.
const OWN_PANES: &str = "pane.input denied: agents may only type into panes they created ([agents] input = \"own-panes\")";
/// How an agent is refused typing into another's pane under
/// `[agents] input = "confirm"` while no client is attached to ask.
const CONFIRM: &str =
    "pane.input denied: needs the user's confirmation, and no client is attached to ask";
/// How an agent is refused a call that would type nothing.
const NOTHING: &str = "nothing to type: send-keys needs at least one key or some text";
/// The most items one call may type: pins the server's bound.
const MAX_ITEMS: usize = 1024;
/// How an agent started outside any pane is refused a call without a pane.
const NO_TARGET: &str = "no target pane: this agent was not started inside a pane";

/// A state under `[agents]` lines `agents`, with input backlogs of `backlog`
/// bytes: client 1 made session `w` (`%0`, a person's pane), client 2 is
/// agent 0, started in `origin`, which split `%0` into its own `%1`, and
/// client 3 is a command line. `%1`'s first pulse has run out.
struct Desk {
    wire: Wire,
    /// The writer ends of `%0` and `%1`, held so their backlogs stay open.
    panes: [FakePane; 2],
    /// The id of the agent's next request.
    next_id: u64,
}

impl Desk {
    fn new(agents: &str, backlog: usize, origin: Option<u32>) -> Desk {
        let mut wire = Wire::with_agents(agents, backlog, 3);
        wire.request(1, new_session(false));
        wire.hello(2, origin);
        wire.request(2, split(1, Some(0), false));
        wire.state.start_queued_panes();
        let created = ServerMessage::AgentReply {
            id: 1,
            result: Ok(AgentReply::PaneCreated { pane: 1 }),
        };
        let welcome = ServerMessage::AgentWelcome { agent: 0 };
        assert_eq!(wire.queued(2), [welcome, created]);
        for _ in 0..PULSE_TICKS {
            wire.state.tick();
        }
        let panes = {
            let mut ends = wire.receivers.lock().unwrap();
            let mut end = |pane| ends.remove(&PaneId(pane)).expect("the pane started");
            [end(0), end(1)]
        };
        Desk {
            wire,
            panes,
            next_id: 2,
        }
    }

    /// Sends `SendKeys { pane, keys }` as the next request id and returns
    /// the result of its reply.
    fn send(&mut self, pane: Option<u32>, keys: Vec<KeyInput>) -> Result<AgentReply, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.wire.ask(2, id, AgentRequest::SendKeys { pane, keys })
    }

    /// The writes typed into `pane` since the last look.
    fn typed(&mut self, pane: u32) -> Vec<Vec<u8>> {
        let end = &mut self.panes[usize::try_from(pane).expect("a small pane id")];
        end.take()
            .into_iter()
            .filter_map(|request| match request {
                PaneRequest::Write(bytes) => Some(bytes),
                PaneRequest::Resize(_) => None,
            })
            .collect()
    }

    /// Feeds `bytes` to `pane` as its program's output.
    fn output(&mut self, pane: u32, bytes: &[u8]) {
        self.wire.state.pane_output(PaneId(pane), bytes);
    }

    /// Closes `pane` with `kill-pane -t %N` from client 3.
    fn kill(&mut self, pane: u32) {
        let target = format!("%{pane}");
        self.wire.command_line(3, &["kill-pane", "-t", &target]);
    }

    /// Whether a border pulses.
    fn pulsing(&self) -> bool {
        self.wire.state.is_animating()
    }
}

/// Literal text.
fn text(s: &str) -> KeyInput {
    KeyInput::Text(s.into())
}

/// A key name.
fn key(s: &str) -> KeyInput {
    KeyInput::Key(s.into())
}

/// The desk under the default policy, started in `%0`.
fn desk() -> Desk {
    Desk::new("", INPUT_BACKLOG, Some(0))
}

#[test]
fn text_and_keys_are_typed_in_order_as_one_write() {
    let mut d = desk();
    let keys = vec![
        text("Enter"),
        text("C-c"),
        key("C-c"),
        key("Enter"),
        text("ls -la"),
        key("Up"),
    ];
    assert_eq!(
        d.send(Some(1), keys),
        Ok(AgentReply::Typed { output_at: Some(0) })
    );
    assert_eq!(d.typed(1), [b"EnterC-c\x03\rls -la\x1b[A".to_vec()]);
}

#[test]
fn the_reply_carries_the_cursor_when_the_keys_were_queued() {
    let mut d = desk();
    d.output(1, b"$ ");
    assert_eq!(
        d.send(Some(1), vec![text("ls")]),
        Ok(AgentReply::Typed { output_at: Some(2) })
    );
    d.output(1, b"ls\r\n");
    assert_eq!(
        d.send(Some(1), vec![text("ls")]),
        Ok(AgentReply::Typed { output_at: Some(6) })
    );
}

#[test]
fn control_bytes_and_escapes_are_typed_as_given_whatever_the_modes() {
    let mut d = desk();
    d.output(1, b"\x1b[?2004h\x1b[?1h"); // bracketed paste and application cursor keys
    let raw = "\x03\x1b[201~\x1b]0;title\x07\x00\u{9b}";
    assert_eq!(
        d.send(Some(1), vec![text(raw), key("Up")]),
        Ok(AgentReply::Typed {
            output_at: Some(13)
        })
    );
    let mut want = raw.as_bytes().to_vec();
    want.extend(b"\x1bOA"); // no paste brackets; the key follows the pane's modes
    assert_eq!(d.typed(1), [want]);
}

#[test]
fn an_unknown_key_is_named_and_nothing_is_typed() {
    let mut d = desk();
    let err = d.send(Some(1), vec![text("ls"), key("Nope")]).unwrap_err();
    assert_eq!(
        err,
        "unknown key \"Nope\": name keys as send-keys does, like \"Enter\", \"C-c\" or \"Up\""
    );
    let err = d
        .send(Some(1), vec![key(&"x".repeat(100_000))])
        .unwrap_err();
    assert!(
        err.contains(&format!("\"{}…\"", "x".repeat(32))) && err.len() < 200,
        "{err}"
    );
    assert_eq!(d.typed(1), [] as [Vec<u8>; 0]);
}

#[test]
fn empty_input_is_refused_and_does_not_pulse() {
    let mut d = Desk::new("input = \"any\"", INPUT_BACKLOG, Some(0));
    for keys in [vec![], vec![text(""), text("")]] {
        assert_eq!(d.send(Some(0), keys), Err(NOTHING.into()));
    }
    assert_eq!(d.typed(0), [] as [Vec<u8>; 0]);
    assert!(!d.pulsing());
}

#[test]
fn typing_pulses_the_pane() {
    let mut d = Desk::new("input = \"any\"", INPUT_BACKLOG, Some(0));
    assert!(!d.pulsing());
    assert_eq!(
        d.send(Some(0), vec![text("x")]),
        Ok(AgentReply::Typed { output_at: None })
    );
    assert!(d.pulsing());
}

#[test]
fn too_many_items_are_refused() {
    let mut d = desk();
    let items = |n| vec![text("x"); n];
    assert_eq!(
        d.send(Some(1), items(MAX_ITEMS + 1)),
        Err(format!(
            "too many items to type at once: 1025, send-keys takes at most {MAX_ITEMS}"
        ))
    );
    assert_eq!(d.typed(1), [] as [Vec<u8>; 0]);
    assert_eq!(
        d.send(Some(1), items(MAX_ITEMS)),
        Ok(AgentReply::Typed { output_at: Some(0) })
    );
    assert_eq!(d.typed(1), [vec![b'x'; MAX_ITEMS]]);
}

#[test]
fn more_than_a_pane_holds_is_too_long() {
    let mut d = Desk::new("", 8, Some(0));
    assert_eq!(
        d.send(Some(1), vec![text("123456789")]),
        Err("too much to type at once: 9 bytes, a pane's input holds at most 8".into())
    );
    assert_eq!(d.typed(1), [] as [Vec<u8>; 0]);
    let fits = vec![text("1234567"), key("Enter")];
    assert_eq!(
        d.send(Some(1), fits),
        Ok(AgentReply::Typed { output_at: Some(0) })
    );
}

#[test]
fn a_full_backlog_is_busy_and_nothing_is_written() {
    let mut d = Desk::new("", 8, Some(0));
    assert_eq!(
        d.send(Some(1), vec![text("12345")]),
        Ok(AgentReply::Typed { output_at: Some(0) })
    );
    assert_eq!(
        d.send(Some(1), vec![text("67"), text("89")]),
        Err("pane %1 is busy".into())
    );
    // Exactly at the bound.
    assert_eq!(
        d.send(Some(1), vec![text("678")]),
        Ok(AgentReply::Typed { output_at: Some(0) })
    );
    assert_eq!(d.typed(1), [b"12345".to_vec(), b"678".to_vec()]);
}

#[test]
fn own_panes_types_into_the_agents_pane_and_refuses_any_other() {
    let mut d = desk();
    assert_eq!(
        d.send(Some(1), vec![text("a")]),
        Ok(AgentReply::Typed { output_at: Some(0) })
    );
    // A person's, the origin `%0`, and one that never was.
    for pane in [Some(0), None, Some(99)] {
        assert_eq!(
            d.send(pane, vec![text("a")]),
            Err(OWN_PANES.into()),
            "{pane:?}"
        );
    }
    assert_eq!(d.typed(0), [] as [Vec<u8>; 0]);
}

#[test]
fn any_types_into_every_pane() {
    let mut d = Desk::new("input = \"any\"", INPUT_BACKLOG, Some(0));
    assert_eq!(
        d.send(Some(0), vec![text("a")]),
        Ok(AgentReply::Typed { output_at: None })
    );
    assert_eq!(d.typed(0), [b"a".to_vec()]);
    assert_eq!(
        d.send(Some(99), vec![text("a")]),
        Err("can't find pane: %99".into())
    );
}

#[test]
fn the_cursor_is_returned_only_where_the_agent_may_read_the_pane() {
    let rows = [
        ("", 1, Some(0)),
        ("deny = [\"pane.read\"]", 1, None),
        ("request = [\"pane.read\"]", 1, None),
        ("input = \"any\"", 0, None),
        ("input = \"any\"\nallow = [\"pane.read\"]", 0, Some(0)),
    ];
    for (agents, pane, output_at) in rows {
        let mut d = Desk::new(agents, INPUT_BACKLOG, Some(0));
        assert_eq!(
            d.send(Some(pane), vec![text("a")]),
            Ok(AgentReply::Typed { output_at }),
            "{agents}"
        );
        assert_eq!(d.typed(pane), [b"a".to_vec()], "{agents}");
    }
}

#[test]
fn confirm_with_no_client_to_ask_types_into_own_panes_and_refuses_others() {
    let mut d = Desk::new("input = \"confirm\"", INPUT_BACKLOG, Some(0));
    assert_eq!(
        d.send(Some(1), vec![text("a")]),
        Ok(AgentReply::Typed { output_at: Some(0) })
    );
    assert_eq!(d.send(Some(0), vec![text("a")]), Err(CONFIRM.into()));
    assert_eq!(d.typed(0), [] as [Vec<u8>; 0]);
}

#[test]
fn a_closed_pane_reads_like_one_that_never_was() {
    for (agents, refusal) in [("", OWN_PANES), ("input = \"any\"", "can't find pane: %1")] {
        let mut d = Desk::new(agents, INPUT_BACKLOG, Some(0));
        d.kill(1);
        assert_eq!(
            d.send(Some(1), vec![text("a")]),
            Err(refusal.into()),
            "{agents}"
        );
    }
}

#[test]
fn without_an_origin_pane_a_missing_target_names_the_reason() {
    for origin in [None, Some(99)] {
        let mut d = Desk::new("input = \"any\"", INPUT_BACKLOG, origin);
        assert_eq!(
            d.send(None, vec![text("a")]),
            Err(NO_TARGET.into()),
            "{origin:?}"
        );
        assert_eq!((d.typed(0), d.typed(1)), (vec![], vec![]));
    }
}
