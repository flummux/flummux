//! A rename an agent asks for, through the wire: its prompt names the buffer
//! it replaces as it was when the person was asked, however that buffer's
//! name changed while the prompt waited its turn.

use super::*;

/// The `[agents]` lines that ask about `pane.kill` and `buffer.write`.
const REQUEST_KILL_AND_WRITE: &str = "request = [\"pane.kill\", \"buffer.write\"]";

/// A rename of the buffer `name` to `new_name`.
fn rename(name: &str, new_name: &str) -> AgentRequest {
    AgentRequest::RenameBuffer {
        name: Some(name.into()),
        new_name: new_name.into(),
    }
}

/// Has the person, at client [`OTHER`], run the command line `line`.
fn person_runs(s: &mut Scene, line: &[&str]) {
    assert_eq!(s.wire.command_line(OTHER, line), "", "{line:?}");
}

#[test]
fn a_queued_rename_names_the_buffer_it_replaces_after_that_buffer_was_renamed_and_back() {
    let mut s = Scene::new(REQUEST_KILL_AND_WRITE);
    s.second_agent();
    person_runs(&mut s, &["set-buffer", "-b", "a", "kept"]);
    person_runs(&mut s, &["set-buffer", "-b", "b", "lost"]);
    s.send(AGENT, 1, kill(0));
    s.send(SECOND_AGENT, 1, rename("a", "b"));
    assert_eq!(s.prompts(PERSON), [killing(0)], "the rename waits its turn");

    person_runs(&mut s, &["set-buffer", "-n", "spare", "-b", "b"]);
    s.answer(PERSON, b"n");
    let line =
        "rename-buffer \"a\": renames it to \"b\", and replaces the buffer already called \"b\"";
    assert_eq!(s.prompts(PERSON), [body(line, 1)]);

    person_runs(&mut s, &["set-buffer", "-n", "b", "-b", "spare"]);
    s.answer(PERSON, b"y");
    let renamed = AgentReply::BufferSet {
        name: Some("b".into()),
        clipboard: false,
    };
    assert_eq!(s.replies(SECOND_AGENT), [(1, Ok(renamed))]);
    assert_eq!(
        s.wire.command_line(OTHER, &["list-buffers"]),
        "b: 4 bytes: \"kept\"\n"
    );
}
