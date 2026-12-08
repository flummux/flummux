//! Switching a client into a key table.

use super::State;
use crate::command::{CommandError, Outcome};
use crate::model::ClientId;

impl State {
    /// Makes the next key `client` types be looked up in the key table named
    /// `table`, ending any repeat window. A paste in progress is not cut
    /// short.
    ///
    /// # Errors
    ///
    /// [`CommandError::KeyTableNotFound`] when the configuration has no
    /// table of that name, [`CommandError::ClientNotFound`] when no client
    /// has that id.
    pub(in crate::state) fn switch_client(
        &mut self,
        client: ClientId,
        table: &str,
    ) -> Result<Outcome, CommandError> {
        let id = self
            .config
            .keys
            .table_named(table)
            .ok_or_else(|| CommandError::KeyTableNotFound(table.to_owned()))?;
        let entry = self
            .clients
            .get_mut(&client)
            .ok_or(CommandError::ClientNotFound(client))?;
        entry.keys.switch_table(id);
        Ok(Outcome::KeyTableSwitched)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_protocol::Size;

    use crate::command::{CommandError, Outcome};
    use crate::floating::ANSWER_GUARD;
    use crate::floating::tests::{Y, float};
    use crate::model::{ClientId, SessionId};
    use crate::outbox::OutboxReceiver;
    use crate::state::harness::{Command, Harness, INPUT_BACKLOG, human};
    use crate::testing::config_from;

    /// Table `t` has `h` and Escape, which open a window; `r` repeats `h`.
    const T: &str = "[key-tables.t]\nh = \"new-window\"\nEscape = \"new-window\"\n[key-tables.r]\nh = { command = \"new-window\", repeat = true }\n";

    /// Client 1 viewing session `a`, run by the configuration `toml`.
    fn in_table(toml: &str) -> (Harness, OutboxReceiver) {
        Harness::viewing_configured(config_from(toml), INPUT_BACKLOG, Size::new(80, 24))
    }

    fn switch(h: &mut Harness, table: &str) -> Result<Outcome, CommandError> {
        let command = Command::SwitchClient {
            client: ClientId(1),
            table: table.into(),
        };
        h.run(human(1), command)
    }

    fn windows(h: &Harness) -> usize {
        h.state.sessions[&SessionId(0)].windows.len()
    }

    #[test]
    fn the_next_key_is_looked_up_in_the_table_switched_to() {
        let (mut h, _rx) = in_table(T);
        assert_eq!(switch(&mut h, "t").unwrap(), Outcome::KeyTableSwitched);
        h.press(1, b"h");
        assert_eq!(windows(&h), 2);
        h.press(1, b"h");
        assert_eq!(windows(&h), 2);
        assert_eq!(h.typed(1), [b"h".to_vec()]);
    }

    #[test]
    fn an_unbound_key_in_a_table_is_swallowed_and_ends_it() {
        let (mut h, _rx) = in_table(T);
        switch(&mut h, "t").unwrap();
        h.press(1, b"x");
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
        assert_eq!(windows(&h), 1);
        h.press(1, b"x");
        assert_eq!(h.typed(0), [b"x".to_vec()]);
    }

    #[test]
    fn a_repeatable_binding_keeps_the_table_for_repeat_time() {
        let (mut h, _rx) = in_table(T);
        switch(&mut h, "r").unwrap();
        h.press(1, b"h");
        h.press(1, b"h");
        assert_eq!(windows(&h), 3);
        h.press(1, b"x");
        assert_eq!(h.typed(2), [b"x".to_vec()]);
        assert_eq!(windows(&h), 3);

        switch(&mut h, "r").unwrap();
        h.press(1, b"h");
        h.clock.advance(Duration::from_millis(501));
        h.press(1, b"h");
        assert_eq!(windows(&h), 4);
        assert_eq!(h.typed(3), [b"h".to_vec()]);
    }

    #[test]
    fn repeat_time_zero_fires_a_repeatable_binding_once() {
        let (mut h, _rx) = in_table(&format!("[options]\nrepeat-time = 0\n{T}"));
        switch(&mut h, "r").unwrap();
        h.press(1, b"h");
        h.press(1, b"h");
        assert_eq!(windows(&h), 2);
        assert_eq!(h.typed(1), [b"h".to_vec()]);
    }

    #[test]
    fn the_prefix_in_a_table_goes_to_the_prefix_table() {
        let (mut h, _rx) = in_table(T);
        switch(&mut h, "t").unwrap();
        h.press(1, b"\x02c");
        assert_eq!(windows(&h), 2);
    }

    #[test]
    fn a_lone_escape_in_a_table_fires_its_escape_binding() {
        let (mut h, _rx) = in_table(T);
        switch(&mut h, "t").unwrap();
        assert_eq!(h.state.feed_keys(ClientId(1), b"\x1b"), []);
        h.clock.advance(Duration::from_millis(10));
        for (client, actions) in h.state.expire_keys() {
            h.state.act_on(client, actions).unwrap();
        }
        assert_eq!(windows(&h), 2);
    }

    #[test]
    fn a_paste_in_a_table_ends_it_and_reaches_the_pane_whole() {
        let (mut h, _rx) = in_table(T);
        switch(&mut h, "t").unwrap();
        h.press(1, b"\x1b[200~hi\x1b[201~");
        assert_eq!(h.typed(0), [b"\x1b[200~hi\x1b[201~".to_vec()]);
        h.press(1, b"h");
        assert_eq!(h.typed(0), [b"h".to_vec()]);
        assert_eq!(windows(&h), 1);
    }

    #[test]
    fn prefix_and_root_are_tables_too() {
        let (mut h, _rx) = in_table(T);
        switch(&mut h, "prefix").unwrap();
        h.press(1, b"c");
        assert_eq!(windows(&h), 2);
        switch(&mut h, "r").unwrap();
        h.press(1, b"h");
        assert_eq!(windows(&h), 3);
        switch(&mut h, "root").unwrap();
        h.press(1, b"h");
        assert_eq!(h.typed(2), [b"h".to_vec()]);
        assert_eq!(windows(&h), 3);
    }

    #[test]
    fn a_reload_returns_a_client_to_the_root() {
        let (mut h, _rx) = in_table(T);
        switch(&mut h, "t").unwrap();
        h.state.apply_config(config_from(T));
        h.press(1, b"h");
        assert_eq!(h.typed(0), [b"h".to_vec()]);
        assert_eq!(windows(&h), 1);
    }

    #[test]
    fn an_unknown_table_or_client_is_an_error() {
        let (mut h, _rx) = in_table(T);
        let err = switch(&mut h, "nope").unwrap_err();
        assert_eq!(err.to_string(), "can't find key table: nope");
        let command = Command::SwitchClient {
            client: ClientId(7),
            table: "t".into(),
        };
        let err = h.run(human(1), command).unwrap_err();
        assert_eq!(err.to_string(), "can't find client: client 7");
    }

    #[test]
    fn switching_one_client_leaves_another_alone() {
        let (mut h, _rxs) = Harness::viewed_twice_configured(config_from(T), Size::new(80, 24));
        switch(&mut h, "t").unwrap();
        h.press(2, b"h");
        assert_eq!(h.typed(0), [b"h".to_vec()]);
        assert_eq!(windows(&h), 1);
    }

    #[test]
    fn a_bound_switch_runs_across_reads() {
        let (mut h, _rx) = in_table(&format!("[bindings]\nr = \"switch-client -T t\"\n{T}"));
        h.press(1, b"\x02r");
        h.press(1, b"h");
        assert_eq!(windows(&h), 2);

        let chain = "[root-bindings]\nF5 = \"switch-client -T t1\"\n[key-tables.t1]\nb = \"switch-client -T t2\"\n[key-tables.t2]\nc = \"new-window\"";
        let (mut h, _rx) = in_table(chain);
        h.press(1, b"\x1b[15~");
        h.press(1, b"b");
        h.press(1, b"c");
        assert_eq!(windows(&h), 2);
    }

    #[test]
    fn a_repeat_binding_that_switches_ends_the_repeat() {
        let toml = format!("{T}u = {{ command = \"switch-client -T t\", repeat = true }}\n");
        let (mut h, _rx) = in_table(&toml);
        switch(&mut h, "r").unwrap();
        h.press(1, b"u");
        h.press(1, b"h");
        assert_eq!(windows(&h), 2, "h ran in t");
        h.press(1, b"h");
        assert_eq!(h.typed(1), [b"h".to_vec()]);
        assert_eq!(windows(&h), 2);
    }

    #[test]
    fn a_chord_in_one_read_is_decoded_in_the_table_it_switches_to() {
        let (mut h, _rx) = in_table(&format!("[bindings]\nr = \"switch-client -T t\"\n{T}"));
        h.input(1, b"\x02rh");
        assert_eq!(windows(&h), 2);
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());

        let chain = "[root-bindings]\nF5 = \"switch-client -T t1\"\n[key-tables.t1]\nb = \"switch-client -T t2\"\n[key-tables.t2]\nc = \"new-window\"";
        let (mut h, _rx) = in_table(chain);
        h.input(1, b"\x1b[15~bc");
        assert_eq!(windows(&h), 2);
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn a_switching_key_that_does_not_switch_leaves_the_rest_at_the_root() {
        let toml =
            format!("[bindings]\nr = \"if-pane-command '^nomatch$' 'switch-client -T t'\"\n{T}");
        let (mut h, _rx) = in_table(&toml);
        h.input(1, b"\x02rh");
        assert_eq!(h.typed(0), [b"h".to_vec()]);
        assert_eq!(windows(&h), 1);
    }

    #[test]
    fn a_detach_before_a_switch_in_one_read_types_nothing() {
        let (mut h, _rx) = in_table(&format!("[bindings]\nr = \"switch-client -T t\"\n{T}"));
        h.input(1, b"\x02d\x02rh");
        assert!(h.state.clients[&ClientId(1)].attached.is_none());
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn a_paste_later_in_the_read_still_keeps_a_switching_root_key_from_answering() {
        let (mut h, _rx) = in_table(&format!("[root-bindings]\ny = \"switch-client -T t\"\n{T}"));
        h.state.open_float(ClientId(1), float("q", &[Y], None));
        h.clock.advance(ANSWER_GUARD);
        h.input(1, b"y\x1b[200~x\x1b[201~");
        assert!(h.state.clients[&ClientId(1)].floats.shown().is_some());
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn a_click_ends_a_table_and_motion_does_not() {
        let (mut h, _rx) = in_table(&format!("[options]\nmouse = true\n{T}"));
        switch(&mut h, "t").unwrap();
        h.press(1, b"\x1b[<35;5;5M");
        h.press(1, b"h");
        assert_eq!(windows(&h), 2);

        switch(&mut h, "t").unwrap();
        h.press(1, b"\x1b[<0;5;5M\x1b[<0;5;5m");
        h.press(1, b"h");
        assert_eq!(h.typed(1), [b"h".to_vec()]);
        assert_eq!(windows(&h), 2);
    }
}
