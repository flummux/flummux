//! The agent policy on paste buffers: an agent may read and change the
//! buffers it wrote, and by default neither a person's nor another agent's,
//! nor add the automatic buffer a person's `prefix ]` pastes next.

use flummux_config::InputMode;

use super::super::harness::{
    Harness, INPUT_BACKLOG, Policy, agent, asked, denied_kind, drain, human,
};
use super::tests::{
    agent_pane_under, bracketed, clipboards, copied, list, names, paste, requesting_buffer_read,
    set, writing,
};
use crate::command::{Command, CommandKind, Outcome};

/// A person's session `$0` with its pane `%0`, and agent 1's own pane `%1`
/// split off it, under the default policy.
fn with_agent_pane() -> Harness {
    agent_pane_under(Policy::safe())
}

/// Lets agents run `kinds` from now on.
fn allowing(h: &mut Harness, kinds: &[CommandKind]) {
    h.state.config.policy = Policy::with_dangerous(kinds.iter().copied(), InputMode::OwnPanes);
}

fn rename(name: Option<&str>, new_name: &str) -> Command {
    Command::RenameBuffer {
        name: name.map(str::to_owned),
        new_name: new_name.to_owned(),
        pin: None,
    }
}

fn delete(name: Option<&str>) -> Command {
    Command::DeleteBuffer {
        name: name.map(str::to_owned),
        pin: None,
    }
}

/// Runs each command as agent 1 and checks that policy refuses it as its
/// paired kind.
fn assert_denied(h: &mut Harness, cases: Vec<(Command, CommandKind)>) {
    for (cmd, kind) in cases {
        let result = h.run(agent(1), cmd.clone());
        assert_eq!(denied_kind(&result), Some(kind), "{cmd:?}: {result:?}");
    }
}

/// The texts of every buffer, newest first, as a person lists them.
fn texts(h: &mut Harness) -> Vec<(String, String)> {
    list(h)
        .into_iter()
        .map(|row| (row.name, row.sample))
        .collect()
}

fn pair(name: &str, text: &str) -> (String, String) {
    (name.to_owned(), text.to_owned())
}

#[test]
fn agent_may_set_and_paste_its_own_named_buffer() {
    let mut h = with_agent_pane();
    let set_mine = h.run(agent(1), set(Some("mine"), "ls\n"));
    let expected = Outcome::BufferSet {
        name: Some("mine".into()),
        clipboard: false,
    };
    assert_eq!(set_mine.ok(), Some(expected));
    let pasted = h.run(agent(1), bracketed(1, Some("mine")));
    assert_eq!(
        pasted.ok(),
        Some(Outcome::Pasted {
            typed: true,
            output_at: Some(0)
        })
    );
    assert_eq!(h.typed(1).concat(), b"ls\r");
}

#[test]
fn agent_may_change_list_and_delete_its_own_buffers() {
    let mut h = Harness::safe();
    h.run(agent(1), set(Some("mine"), "a")).unwrap();
    h.run(agent(1), writing(Some("mine"), "b", true, None))
        .unwrap();
    h.run(agent(1), rename(Some("mine"), "kept")).unwrap();
    match h.run(agent(1), Command::ListBuffers) {
        Ok(Outcome::BuffersListed { rows }) => {
            assert_eq!(rows.len(), 1);
            assert_eq!(
                (rows[0].name.as_str(), rows[0].sample.as_str()),
                ("kept", "ab")
            );
        }
        other => panic!("not a listing: {other:?}"),
    }
    let deleted = h.run(agent(1), delete(Some("kept")));
    assert_eq!(deleted.ok(), Some(Outcome::BufferDeleted));
    assert_eq!(list(&mut h), []);
}

#[test]
fn agent_may_not_add_an_automatic_buffer() {
    let mut h = Harness::safe();
    let refused = h.run(agent(1), set(None, "rm -rf ~\n"));
    assert_eq!(
        refused.unwrap_err().to_string(),
        "buffer.write denied: agents may only change paste buffers they wrote, and must name a new one with -b, unless allowed in [agents] allow"
    );
    assert_denied(
        &mut h,
        vec![(writing(None, "x", true, None), CommandKind::BufferWrite)],
    );
    assert_eq!(list(&mut h), []);

    allowing(&mut h, &[CommandKind::BufferWrite]);
    h.run(agent(1), set(None, "x")).unwrap();
    h.state.config.policy = Policy::safe();
    h.run(agent(1), writing(None, "y", true, None)).unwrap();
    assert_eq!(texts(&mut h), [pair("buffer0", "xy")]);

    h.run(human(1), set(None, "z")).unwrap();
    assert_denied(
        &mut h,
        vec![(writing(None, "w", true, None), CommandKind::BufferWrite)],
    );
}

#[test]
fn agent_may_not_read_or_change_a_persons_buffer() {
    let mut h = with_agent_pane();
    h.run(human(1), set(Some("p"), "secret")).unwrap();
    h.run(human(1), set(None, "copied")).unwrap();
    assert_denied(
        &mut h,
        vec![
            (paste(1, Some("p"), false), CommandKind::BufferRead),
            (paste(1, None, false), CommandKind::BufferRead),
            (set(Some("p"), "x"), CommandKind::BufferWrite),
            (
                writing(Some("p"), "x", true, None),
                CommandKind::BufferWrite,
            ),
            (delete(Some("p")), CommandKind::BufferWrite),
            (delete(None), CommandKind::BufferWrite),
            (rename(Some("p"), "q"), CommandKind::BufferWrite),
            (rename(None, "q"), CommandKind::BufferWrite),
            (Command::ListBuffers, CommandKind::BufferRead),
        ],
    );
    assert_eq!(h.typed(1), [] as [Vec<u8>; 0]);
    assert_eq!(
        texts(&mut h),
        [pair("buffer0", "copied"), pair("p", "secret")]
    );
}

#[test]
fn agent_may_list_when_it_wrote_every_buffer() {
    let mut h = Harness::safe();
    let empty = h.run(agent(1), Command::ListBuffers);
    assert_eq!(
        empty.ok(),
        Some(Outcome::BuffersListed { rows: Vec::new() })
    );
    h.run(agent(1), set(Some("mine"), "x")).unwrap();
    assert!(h.run(agent(1), Command::ListBuffers).is_ok());
    h.run(agent(2), set(Some("theirs"), "y")).unwrap();
    assert_denied(
        &mut h,
        vec![(Command::ListBuffers, CommandKind::BufferRead)],
    );
}

#[test]
fn agent_may_not_rename_onto_a_persons_buffer() {
    let mut h = Harness::safe();
    h.run(human(1), set(Some("p"), "person")).unwrap();
    h.run(agent(1), set(Some("mine"), "agent")).unwrap();
    assert_denied(
        &mut h,
        vec![(rename(Some("mine"), "p"), CommandKind::BufferWrite)],
    );
    assert_eq!(texts(&mut h), [pair("mine", "agent"), pair("p", "person")]);
    h.run(agent(1), rename(Some("mine"), "fresh")).unwrap();
    assert_eq!(names(&mut h), ["fresh", "p"]);
}

#[test]
fn agent_delete_of_a_missing_buffer_is_denied_by_policy() {
    let mut h = with_agent_pane();
    assert_denied(
        &mut h,
        vec![
            (delete(Some("nope")), CommandKind::BufferWrite),
            (delete(None), CommandKind::BufferWrite),
            (rename(Some("nope"), "q"), CommandKind::BufferWrite),
            (rename(None, "q"), CommandKind::BufferWrite),
            (paste(1, Some("nope"), false), CommandKind::BufferRead),
        ],
    );
}

#[test]
fn agent_paste_without_any_buffer_needs_only_input() {
    let mut h = with_agent_pane();
    let pasted = h.run(agent(1), paste(1, None, true));
    assert_eq!(
        pasted.ok(),
        Some(Outcome::Pasted {
            typed: false,
            output_at: Some(0)
        })
    );
    assert_eq!(h.typed(1), [] as [Vec<u8>; 0]);
    assert!(h.pane(1).output.is_kept());
}

#[test]
fn an_agents_paste_gets_no_cursor_where_reading_is_denied() {
    let mut h = with_agent_pane();
    h.state.config.policy = Policy::from_config(&flummux_config::Agents {
        deny: vec!["pane.read".into()],
        ..flummux_config::Agents::default()
    })
    .unwrap();
    assert_eq!(
        h.run(agent(1), paste(1, None, true)).ok(),
        Some(Outcome::Pasted {
            typed: false,
            output_at: None
        })
    );
    h.run(agent(1), set(Some("mine"), "x")).unwrap();
    assert_eq!(
        h.run(agent(1), paste(1, Some("mine"), false)).ok(),
        Some(Outcome::Pasted {
            typed: true,
            output_at: None
        })
    );
    assert_eq!(h.typed(1), [b"x".to_vec()]);
    assert!(!h.pane(1).output.is_kept());
}

#[test]
fn agent_paste_into_a_persons_pane_follows_input() {
    let mut h = with_agent_pane();
    h.run(agent(1), set(Some("mine"), "x")).unwrap();
    assert_denied(
        &mut h,
        vec![(paste(0, Some("mine"), false), CommandKind::SendInput)],
    );
    assert_eq!(h.typed(0), [] as [Vec<u8>; 0]);
    h.state.config.policy = Policy::with_dangerous([], InputMode::Any);
    let pasted = h.run(agent(1), paste(0, Some("mine"), false));
    assert_eq!(
        pasted.ok(),
        Some(Outcome::Pasted {
            typed: true,
            output_at: None
        })
    );
    assert_eq!(h.typed(0).concat(), b"x");
}

#[test]
fn agent_paste_with_delete_needs_write_too() {
    let mut h = with_agent_pane();
    h.run(human(1), set(Some("p"), "x")).unwrap();
    allowing(&mut h, &[CommandKind::BufferRead]);
    assert_denied(
        &mut h,
        vec![(paste(1, Some("p"), true), CommandKind::BufferWrite)],
    );
    assert_eq!(h.typed(1), [] as [Vec<u8>; 0]);
    h.run(agent(1), paste(1, Some("p"), false)).unwrap();
    assert_eq!(h.typed(1).concat(), b"x");
    assert_eq!(names(&mut h), ["p"]);
}

#[test]
fn agent_clipboard_is_dangerous() {
    let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
    drain(&mut rx);
    let refused = h.run(agent(1), copied(Some("mine"), "x", 1));
    assert_eq!(
        refused.unwrap_err().to_string(),
        "client.clipboard denied: agents may not set the system clipboard unless allowed in [agents] allow"
    );
    assert_eq!(list(&mut h), []);
    assert_eq!(clipboards(drain(&mut rx)), [] as [&str; 0]);

    allowing(&mut h, &[CommandKind::ClientClipboard]);
    let sent = h.run(agent(1), copied(Some("mine"), "x", 1));
    let expected = Outcome::BufferSet {
        name: Some("mine".into()),
        clipboard: true,
    };
    assert_eq!(sent.ok(), Some(expected));
    assert_eq!(clipboards(drain(&mut rx)), ["x"]);
}

#[test]
fn request_rule_asks_with_the_side_kind() {
    let mut h = agent_pane_under(requesting_buffer_read());
    h.run(agent(1), set(Some("mine"), "x")).unwrap();
    let ask = asked(h.run(agent(1), paste(1, Some("mine"), true)));
    assert_eq!(ask.kinds, [CommandKind::BufferRead]);
    let line = h.state.describe(&ask.command, &ask.kinds);
    assert!(
        line.ends_with(", then deletes it, and needs buffer.read"),
        "{line}"
    );
    assert_eq!(h.typed(1), [] as [Vec<u8>; 0]);
    assert_eq!(names(&mut h), ["mine"]);
}

#[test]
fn append_by_another_agent_gives_the_buffer_to_a_person() {
    let mut h = with_agent_pane();
    h.run(agent(1), set(Some("a"), "x")).unwrap();
    allowing(&mut h, &[CommandKind::BufferWrite]);
    h.run(agent(2), writing(Some("a"), "y", true, None))
        .unwrap();
    h.state.config.policy = Policy::safe();
    assert_denied(
        &mut h,
        vec![(paste(1, Some("a"), false), CommandKind::BufferRead)],
    );
}

#[test]
fn one_agent_cannot_take_every_named_buffer() {
    let mut h = with_agent_pane();
    for n in 0..64 {
        h.run(agent(1), set(Some(&format!("a{n}")), "x")).unwrap();
    }
    let refused = h.run(agent(1), set(Some("over"), "x")).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "too many named buffers for one agent: an agent may hold at most 64; delete one with delete-buffer"
    );
    let appended = h.run(agent(1), writing(Some("over"), "x", true, None));
    assert_eq!(appended.unwrap_err().to_string(), refused.to_string());
    h.run(agent(1), set(Some("a0"), "rewritten")).unwrap();
    h.run(agent(2), set(Some("b"), "x")).unwrap();
    for n in 0..191 {
        h.run(human(1), set(Some(&format!("p{n}")), "x")).unwrap();
    }
    assert_eq!(names(&mut h).len(), 256);
}

#[test]
fn agents_that_reconnect_cannot_take_the_names_kept_for_people() {
    let mut h = with_agent_pane();
    for n in 0..192 {
        let writer = agent(n / 64 + 1);
        h.run(writer, set(Some(&format!("a{n}")), "x")).unwrap();
    }
    let refused = h.run(agent(4), set(Some("over"), "x")).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "too many named buffers written by agents: agents may hold at most 192, the other 64 are kept for people; delete one with delete-buffer"
    );
    for n in 0..64 {
        h.run(human(1), set(Some(&format!("p{n}")), "x")).unwrap();
    }
    assert_eq!(names(&mut h).len(), 256);
}
