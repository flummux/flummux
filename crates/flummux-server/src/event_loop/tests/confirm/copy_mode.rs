//! A box over a pane in copy mode: the box takes the person's keys before
//! the copy-mode table does, so its answer and its dismissal are read as
//! they are everywhere else, and copy mode is left as it was.

use super::*;
use crate::bindings::TableId;

/// Each `mode-keys` with the table copy mode reads keys from under it.
const MODE_KEYS: [(&str, TableId); 2] =
    [("emacs", TableId::COPY_MODE), ("vi", TableId::COPY_MODE_VI)];

/// The scene under [`REQUEST_KILL`] and `mode-keys = keys`, with the
/// person's `%0` in copy mode and agent 0's request 1, to kill `%0`, asked.
fn asking_over_copy_mode(keys: &str, table: TableId) -> Scene {
    let toml = format!("[options]\nmode-keys = \"{keys}\"\n[agents]\n{REQUEST_KILL}\n");
    let mut s = Scene::configured(&toml);
    s.input(PERSON, b"\x02[");
    assert_eq!(s.base_table(), table, "{keys}: in copy mode");
    s.send(AGENT, 1, kill(0));
    assert_eq!(s.prompts(PERSON), [killing(0)], "{keys}");
    s
}

impl Scene {
    /// The table the person's keys are read from between keys.
    fn base_table(&self) -> TableId {
        self.wire.state.base_table(ClientId(PERSON))
    }
}

#[test]
fn y_over_copy_mode_runs_the_command() {
    for (keys, table) in MODE_KEYS {
        let mut s = asking_over_copy_mode(keys, table);
        s.answer(PERSON, b"y");
        s.assert_settled(done(1), false);
    }
}

#[test]
fn n_and_escape_over_copy_mode_deny_and_leave_copy_mode_as_it_was() {
    let ways: [fn(&mut Scene); 2] = [|s| s.answer(PERSON, b"n"), |s| s.escape(PERSON)];
    for (keys, table) in MODE_KEYS {
        for deny in ways {
            let mut s = asking_over_copy_mode(keys, table);
            deny(&mut s);
            s.assert_settled(denied(1, REFUSED), true);
            assert_eq!(s.base_table(), table, "{keys}: still in copy mode");
        }
    }
}

#[test]
fn a_key_closes_a_message_box_over_copy_mode() {
    for (keys, table) in MODE_KEYS {
        let toml = format!(
            "[options]\nmode-keys = \"{keys}\"\ndisplay-time = 0\n[agents]\nallow = \
             [\"client.message\"]\n"
        );
        let mut s = Scene::configured(&toml);
        s.input(PERSON, b"\x02[");
        let message = AgentRequest::DisplayMessage {
            session: Some(0),
            text: "a message too wide for one row ".repeat(4),
        };
        s.send(AGENT, 1, message);
        assert_eq!(s.wire.state.floats_on(ClientId(PERSON)).len(), 1, "{keys}");
        s.input(PERSON, b"x");
        assert_eq!(s.wire.state.floats_on(ClientId(PERSON)).len(), 0, "{keys}");
        assert_eq!(s.base_table(), table, "{keys}: still in copy mode");
    }
}
