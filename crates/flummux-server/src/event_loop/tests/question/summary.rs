//! The summary of several answers: what is sent from it, and how a question
//! ends while it shows.

use super::withdraw::withdrawal;
use super::*;

impl Scene {
    /// The scene under [`ALLOW`] with agent 0's request 1, a question with
    /// several answers that stays for [`LASTS`], and `keys` and Enter typed at
    /// it, so that the summary shows.
    fn summed_up(keys: &[&[u8]]) -> Scene {
        let mut s = Scene::outside(ALLOW);
        let asks = Ask {
            multiple: true,
            allow_text: true,
            timeout_ms: Some(LASTS_MS),
            ..Ask::new("a")
        };
        s.send(AGENT, 1, asks.request());
        s.press(PERSON, keys);
        s.press(PERSON, &[b"\r"]);
        s.wire.state.render_dirty();
        s.assert_shows(&["a?"]);
        s
    }
}

#[test]
fn enter_in_the_summary_sends_the_answer_as_it_was() {
    for (keys, chosen, text) in [
        (
            &[b"3" as &[u8], b"1"] as &[&[u8]],
            &[0, 2_u8] as &[u8],
            None,
        ),
        (&[b"2", b"\x1b[B\x1b[B", b" x "], &[1], Some(" x ")),
        (&[b"\x1b[A", b"x"], &[], Some("x")),
    ] {
        let mut s = Scene::summed_up(keys);
        s.press(PERSON, &[b"\r"]);
        s.assert_over(&[answered(1, chosen, text)]);
        assert_eq!(s.typed(), b"");
    }
}

/// A way for the question of request 1 to end by itself, and what the agent
/// is told.
type End = (fn(&mut Scene), Vec<(u64, Result<AgentReply, String>)>);

#[test]
fn a_question_ends_by_itself_from_its_summary_and_the_next_keys_go_nowhere() {
    let denial = "client.prompt denied: agents may not ask a person questions unless allowed in \
                  [agents] allow";
    let ways: [End; 4] = [
        (|s| s.after(LASTS), vec![ended(1, PromptEnd::Timeout)]),
        (
            |s| s.send(AGENT, 2, withdrawal("a")),
            vec![ended(1, PromptEnd::Withdrawn), done(2)],
        ),
        (
            |s| s.send(AGENT, 2, AgentRequest::Cancel { id: 1 }),
            vec![denied(1, "request cancelled"), done(2)],
        ),
        (|s| s.reload(""), vec![denied(1, denial)]),
    ];
    for (end, replies) in ways {
        let mut s = Scene::summed_up(&[b"1"]);
        end(&mut s);
        s.assert_over(&replies);
        s.input(PERSON, b"\r");
        assert_eq!(s.typed(), b"", "{replies:?}");
        s.answer(PERSON, b"x");
        assert_eq!(s.typed(), b"x");
    }
}

#[test]
fn a_summary_goes_with_its_client() {
    let mut s = Scene::summed_up(&[b"1"]);
    s.detach_person();
    s.assert_over(&[ended(1, PromptEnd::ClientGone)]);
}
