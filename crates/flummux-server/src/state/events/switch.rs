//! Switching a client into a key table or to another session.

use super::State;
use crate::command::{Command, CommandError, Outcome};
use crate::model::{ClientId, SessionId};

impl State {
    /// The command that shows `session` on `client`, or `None` when the
    /// client shows it already. A choice in a tree moves its client with it;
    /// `switch-client -t` runs [`Command::show_session`] whatever the client
    /// shows.
    pub(crate) fn move_to_session(&self, client: ClientId, session: SessionId) -> Option<Command> {
        let attached = self.clients.get(&client).and_then(|entry| entry.attached);
        (attached != Some(session)).then(|| Command::show_session(client, session))
    }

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

    use crate::bindings::TableId;
    use crate::command::{CommandError, Outcome};
    use crate::floating::ANSWER_GUARD;
    use crate::floating::Renaming;
    use crate::floating::tests::{Y, float};
    use crate::model::{ClientId, SessionId};
    use crate::outbox::OutboxReceiver;
    use crate::state::harness::{Command, Harness, INPUT_BACKLOG, human};
    use crate::testing::config_from;

    /// Table `t` has `h` and Escape, which open a window; `r` repeats `h`.
    const T: &str = "[key-tables.t]\nh = \"new-window\"\nEscape = \"new-window\"\n[key-tables.r]\nh = { command = \"new-window\", repeat = true }\n";
    /// `C-b r` switches to `t`.
    const R_SWITCHES: &str = "[bindings]\nr = \"switch-client -T t\"\n";
    /// `F5`, then `b`, then `c` opens a window, through `t1` and `t2`.
    const CHAIN: &str = "[root-bindings]\nF5 = \"switch-client -T t1\"\n[key-tables.t1]\nb = \"switch-client -T t2\"\n[key-tables.t2]\nc = \"new-window\"";
    /// Table `t` has `[` and `h`, which open a window.
    const BRACKET_T: &str = "[key-tables.t]\n\"[\" = \"new-window\"\nh = \"new-window\"\n";

    /// A read of client 1, then how many windows the session has and what
    /// the pane with the number was typed.
    type Step<'a> = (&'a [u8], usize, u32, &'a [&'a [u8]]);

    /// Client 1 viewing session `a`, run by the configuration `toml`.
    fn in_table(toml: &str) -> (Harness, OutboxReceiver) {
        Harness::viewing_configured(config_from(toml), INPUT_BACKLOG, Size::new(80, 24))
    }

    /// [`in_table`] with `head` before [`T`].
    fn in_table_after(head: &str) -> (Harness, OutboxReceiver) {
        in_table(&format!("{head}{T}"))
    }

    #[test]
    fn moving_to_a_session_is_one_attach_and_nothing_when_already_there() {
        let (mut h, _rx) = in_table("");
        h.create(Some("b"));
        let moved = |n| h.state.move_to_session(ClientId(1), SessionId(n));
        let attach = Command::show_session(ClientId(1), SessionId(1));
        assert_eq!(moved(1), Some(attach));
        assert_eq!(moved(0), None);
    }

    fn switch(h: &mut Harness, table: &str) -> Result<Outcome, CommandError> {
        let command = Command::SwitchClient {
            client: ClientId(1),
            table: table.into(),
        };
        h.run(human(1), command)
    }

    /// Asserts the session's windows and what `pane` was typed.
    fn assert_state(h: &Harness, windows: usize, pane: u32, typed: &[&[u8]]) {
        assert_eq!(h.state.sessions[&SessionId(0)].windows.len(), windows);
        let typed: Vec<Vec<u8>> = typed.iter().map(|bytes| bytes.to_vec()).collect();
        assert_eq!(h.typed(pane), typed, "typed into %{pane}");
    }

    /// Feeds the reads of `steps` as client 1, asserting after each.
    fn walk(h: &mut Harness, steps: &[Step<'_>]) {
        for &(read, windows, pane, typed) in steps {
            h.input(1, read);
            assert_state(h, windows, pane, typed);
        }
    }

    /// Lets `escape-time` pass with no input, and acts on what was held until
    /// then.
    fn pass_escape_time(h: &mut Harness) {
        h.clock.advance(Duration::from_millis(10));
        h.state.act_on_due_keys();
    }

    /// Client 1 under `head` and [`BRACKET_T`], which has typed a `[` that is
    /// held: the Escape before it ended as a key after the prefix.
    fn holding_a_bracket(head: &str) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = in_table(&format!("{head}{BRACKET_T}"));
        h.input(1, b"\x02\x1b");
        pass_escape_time(&mut h);
        h.input(1, b"[");
        assert_state(&h, 1, 0, &[]);
        (h, rx)
    }

    /// [`holding_a_bracket`] under `head`, then `change` within `escape-time`,
    /// which passes after it with no input.
    fn change_while_holding(
        head: &str,
        change: impl FnOnce(&mut Harness),
    ) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = holding_a_bracket(head);
        change(&mut h);
        pass_escape_time(&mut h);
        (h, rx)
    }

    /// Reloads the configuration, which is [`BRACKET_T`].
    fn reload(h: &mut Harness) {
        h.state.apply_config(config_from(BRACKET_T));
    }

    /// Opens a box on client 1 that `y` answers, feeds it `read` once the
    /// answer guard has passed, and asserts the box is still shown and
    /// nothing ran or was typed.
    fn assert_box_unanswered(h: &mut Harness, read: &[u8]) {
        h.state.open_float(ClientId(1), float("q", &[Y], None));
        h.clock.advance(ANSWER_GUARD);
        h.input(1, read);
        assert!(h.state.clients[&ClientId(1)].boxes.shown().is_some());
        assert_state(h, 1, 0, &[]);
    }

    /// Switches client 1 to `table`, then walks `steps` as separate presses.
    fn enter(h: &mut Harness, table: &str, steps: &[Step<'_>]) {
        assert_eq!(switch(h, table).unwrap(), Outcome::KeyTableSwitched);
        walk(h, steps);
    }

    /// Has client 1, viewing a session of its own under [`T`], [`enter`] the
    /// table `t`.
    fn enter_t(steps: &[Step<'_>]) {
        let (mut h, _rx) = in_table(T);
        enter(&mut h, "t", steps);
    }

    /// Walks the chord that `r` switches with, and the chain of three keys,
    /// each in its own session.
    fn chords(via_r: &[Step<'_>], via_chain: &[Step<'_>]) {
        let (mut h, _rx) = in_table_after(R_SWITCHES);
        walk(&mut h, via_r);
        let (mut h, _rx) = in_table(CHAIN);
        walk(&mut h, via_chain);
    }

    #[test]
    fn the_next_key_is_looked_up_in_the_table_switched_to() {
        enter_t(&[(b"h", 2, 0, &[]), (b"h", 2, 1, &[b"h"])]);
    }

    #[test]
    fn an_unbound_key_in_a_table_is_swallowed_and_ends_it() {
        enter_t(&[(b"x", 1, 0, &[]), (b"x", 1, 0, &[b"x"])]);
    }

    #[test]
    fn a_repeatable_binding_keeps_the_table_for_repeat_time() {
        let (mut h, _rx) = in_table(T);
        let steps: &[Step<'_>] = &[(b"h", 2, 0, &[]), (b"h", 3, 0, &[]), (b"x", 3, 2, &[b"x"])];
        enter(&mut h, "r", steps);

        enter(&mut h, "r", &[(b"h", 4, 2, &[])]);
        h.clock.advance(Duration::from_millis(501));
        walk(&mut h, &[(b"h", 4, 3, &[b"h"])]);
    }

    #[test]
    fn repeat_time_zero_fires_a_repeatable_binding_once() {
        let (mut h, _rx) = in_table_after("[options]\nrepeat-time = 0\n");
        enter(&mut h, "r", &[(b"h", 2, 0, &[]), (b"h", 2, 1, &[b"h"])]);
    }

    #[test]
    fn the_prefix_in_a_table_goes_to_the_prefix_table() {
        enter_t(&[(b"\x02c", 2, 0, &[])]);
    }

    #[test]
    fn a_lone_escape_in_a_table_fires_its_escape_binding() {
        let (mut h, _rx) = in_table(T);
        switch(&mut h, "t").unwrap();
        assert_eq!(h.state.feed_keys(ClientId(1), b"\x1b"), []);
        pass_escape_time(&mut h);
        assert_state(&h, 2, 0, &[]);
    }

    #[test]
    fn a_paste_in_a_table_ends_it_and_reaches_the_pane_whole() {
        let paste: &[u8] = b"\x1b[200~hi\x1b[201~";
        enter_t(&[(paste, 1, 0, &[paste]), (b"h", 1, 0, &[b"h"])]);
    }

    #[test]
    fn prefix_and_root_are_tables_too() {
        let (mut h, _rx) = in_table(T);
        enter(&mut h, "prefix", &[(b"c", 2, 0, &[])]);
        enter(&mut h, "r", &[(b"h", 3, 0, &[])]);
        enter(&mut h, "root", &[(b"h", 3, 2, &[b"h"])]);
    }

    #[test]
    fn a_reload_returns_a_client_to_the_root() {
        let (mut h, _rx) = in_table(T);
        switch(&mut h, "t").unwrap();
        h.state.apply_config(config_from(T));
        walk(&mut h, &[(b"h", 1, 0, &[b"h"])]);
    }

    #[test]
    fn a_bracket_held_through_a_reload_is_typed_after_escape_time() {
        let (h, _rx) = change_while_holding("", reload);
        assert_state(&h, 1, 0, &[b"["]);
    }

    #[test]
    fn a_bracket_held_through_a_switch_to_the_root_is_typed_after_escape_time() {
        let (mut h, _rx) = change_while_holding("", |h| drop(switch(h, "root").unwrap()));
        assert_state(&h, 1, 0, &[b"["]);
        walk(&mut h, &[(b"h", 1, 0, &[b"h"])]);
    }

    #[test]
    fn a_bracket_held_through_a_switch_is_read_in_the_table_it_was_typed_in() {
        let to_t = |h: &mut Harness| drop(switch(h, "t").unwrap());
        let (mut h, _rx) = change_while_holding("", to_t);
        assert_state(&h, 1, 0, &[b"["]);
        walk(&mut h, &[(b"h", 2, 0, &[])]);

        let bound = "[root-bindings]\n\"[\" = \"new-window\"\n";
        let (mut h, _rx) = change_while_holding(bound, to_t);
        assert_state(&h, 2, 0, &[]);
        walk(&mut h, &[(b"h", 3, 1, &[])]);
    }

    #[test]
    fn a_bracket_typed_after_an_escape_that_switched_is_read_in_the_table() {
        let head = "[bindings]\nEscape = \"switch-client -T t\"\n";
        let (mut h, _rx) = in_table(&format!("{head}{BRACKET_T}"));
        h.input(1, b"\x02\x1b");
        pass_escape_time(&mut h);
        walk(&mut h, &[(b"[", 2, 0, &[])]);
    }

    #[test]
    fn a_reload_or_a_later_switch_forgets_a_table_waiting_on_a_held_bracket() {
        let to_root = |h: &mut Harness| drop(switch(h, "root").unwrap());
        for then in [&reload as &dyn Fn(&mut Harness), &to_root] {
            let (mut h, _rx) = change_while_holding("", |h| {
                switch(h, "t").unwrap();
                then(h);
            });
            walk(&mut h, &[(b"h", 1, 0, &[b"[", b"h"])]);
        }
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
        h.input(2, b"h");
        assert_state(&h, 1, 0, &[b"h"]);
    }

    #[test]
    fn a_bound_switch_runs_across_reads() {
        chords(
            &[(b"\x02r", 1, 0, &[]), (b"h", 2, 0, &[])],
            &[
                (b"\x1b[15~", 1, 0, &[]),
                (b"b", 1, 0, &[]),
                (b"c", 2, 0, &[]),
            ],
        );
    }

    #[test]
    fn a_repeat_binding_that_switches_ends_the_repeat() {
        let switching = "u = { command = \"switch-client -T t\", repeat = true }\n";
        let (mut h, _rx) = in_table(&format!("{T}{switching}"));
        let steps: &[Step<'_>] = &[(b"u", 1, 0, &[]), (b"h", 2, 0, &[]), (b"h", 2, 1, &[b"h"])];
        enter(&mut h, "r", steps);
    }

    #[test]
    fn a_chord_in_one_read_is_decoded_in_the_table_it_switches_to() {
        chords(&[(b"\x02rh", 2, 0, &[])], &[(b"\x1b[15~bc", 2, 0, &[])]);
    }

    #[test]
    fn a_switching_key_that_does_not_switch_leaves_the_rest_at_the_root() {
        let head = "[bindings]\nr = \"if-pane-command '^nomatch$' 'switch-client -T t'\"\n";
        let (mut h, _rx) = in_table_after(head);
        walk(&mut h, &[(b"\x02rh", 1, 0, &[b"h"])]);
    }

    #[test]
    fn a_detach_before_a_switch_in_one_read_types_nothing() {
        let (mut h, _rx) = in_table_after(R_SWITCHES);
        h.input(1, b"\x02d\x02rh");
        assert!(h.state.clients[&ClientId(1)].attached.is_none());
        assert_state(&h, 1, 0, &[]);
    }

    #[test]
    fn a_paste_later_in_the_read_still_keeps_a_switching_root_key_from_answering() {
        let (mut h, _rx) = in_table_after("[root-bindings]\ny = \"switch-client -T t\"\n");
        assert_box_unanswered(&mut h, b"y\x1b[200~x\x1b[201~");
    }

    #[test]
    fn a_key_of_a_named_table_does_not_answer_a_box() {
        let (mut h, _rx) = in_table_after("[key-tables.a]\ny = \"new-window\"\n");
        switch(&mut h, "a").unwrap();
        assert_box_unanswered(&mut h, b"y");
    }

    #[test]
    fn a_key_of_a_named_table_is_not_typed_into_a_rename_prompt() {
        let (mut h, _rx) = in_table_after("[key-tables.a]\ny = \"new-window\"\n");
        switch(&mut h, "a").unwrap();
        let window = h.window_of(0).id;
        let renaming = Renaming::Window(window);
        h.state.open_rename_prompt(ClientId(1), renaming).unwrap();
        h.input(1, b"y");
        let floats = h.state.floats_on(ClientId(1));
        assert_eq!(floats[0].content().body, "sh", "the prompt is up as it was");
        assert_state(&h, 1, 0, &[]);
    }

    #[test]
    fn a_click_ends_a_table_and_motion_does_not() {
        let (mut h, _rx) = in_table_after("[options]\nmouse = true\n");
        enter(
            &mut h,
            "t",
            &[(b"\x1b[<35;5;5M", 1, 0, &[]), (b"h", 2, 0, &[])],
        );
        let click: &[u8] = b"\x1b[<0;5;5M\x1b[<0;5;5m";
        enter(&mut h, "t", &[(click, 2, 0, &[]), (b"h", 2, 1, &[b"h"])]);
    }

    /// Client 1 viewing `a` (`$0`, `%0`), with `b` (`$1`, `%1`) beside it.
    fn beside_b() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = in_table(
            "[bindings]\ng = \"switch-client -t b\"\ni = \"switchc -t '$1'\"\n\
             a = \"switch-client -t a\"\nz = \"switch-client -t zz\"\n",
        );
        h.create(Some("b"));
        (h, rx)
    }

    fn session_shown(h: &Harness) -> Option<SessionId> {
        h.state.clients[&ClientId(1)].attached
    }

    #[test]
    fn a_key_moves_its_client_to_a_session() {
        for key in [b"\x02g", b"\x02i"] {
            let (mut h, _rx) = beside_b();
            h.input(1, key);
            assert_eq!(session_shown(&h), Some(SessionId(1)), "{key:?}");
            h.input(1, b"x");
            assert_eq!(h.typed(1), [b"x".to_vec()]);
        }
    }

    #[test]
    fn a_session_that_is_shown_or_missing_moves_nothing() {
        let (mut h, _rx) = beside_b();
        h.input(1, b"\x02a");
        assert_eq!(session_shown(&h), Some(SessionId(0)));
        assert_eq!(h.shown(1), None);
        h.input(1, b"\x02z");
        assert_eq!(session_shown(&h), Some(SessionId(0)));
        assert_eq!(h.shown(1).as_deref(), Some("can't find session: zz"));
    }

    #[test]
    fn keys_after_the_move_in_one_read_go_to_the_new_panes_copy_mode() {
        let (mut h, _rx) = beside_b();
        h.input(1, b"\x02g\x02[");
        assert_eq!(
            h.state.base_table(ClientId(1), h.state.now()),
            TableId::COPY_MODE
        );
        h.input(1, b"\x02a");
        h.input(1, b"\x02gq");
        assert_eq!(session_shown(&h), Some(SessionId(1)));
        assert_eq!(
            h.state.base_table(ClientId(1), h.state.now()),
            TableId::ROOT,
            "q left it"
        );
        assert_eq!(h.typed(1), Vec::<Vec<u8>>::new());
    }
}
