//! A client's input: decoding its keys, what they are bound to, and the
//! bottom-row message a key takes down.

use flummux_config::Table;

use crate::bindings::{Binding, Bound};
use crate::command::{CommandError, Outcome};
use crate::keys::{InputAction, Key};
use crate::model::{ClientId, Focus, Message, PaneId};
use crate::state::State;

impl State {
    /// Runs `bytes` through `client`'s prefix decoder. Empty for unknown
    /// clients.
    pub(crate) fn feed_keys(&mut self, client: ClientId, bytes: &[u8]) -> Vec<InputAction> {
        let now = self.clock.now();
        let actions = self
            .clients
            .get_mut(&client)
            .map(|entry| entry.keys.feed(bytes, now, &self.config.keys))
            .unwrap_or_default();
        self.clear_message_on_keys(client, &actions);
        actions
    }

    /// Takes `client`'s message down if the decoder just reported a key typed:
    /// the prefix, or an action that is a key or the bytes of one. Host focus
    /// reports and mouse events are not keys.
    pub(in crate::state) fn clear_message_on_keys(
        &mut self,
        client: ClientId,
        actions: &[InputAction],
    ) {
        let prefix_pressed = self
            .clients
            .get_mut(&client)
            .is_some_and(|entry| entry.keys.take_prefix_press());
        let typed = actions
            .iter()
            .any(|action| matches!(action, InputAction::Key { .. } | InputAction::Forward(_)));
        if prefix_pressed || typed {
            self.clear_message(client);
        }
    }

    /// Shows `text` on `client`'s bottom row for `display-time`, or until
    /// the client types a key when that is zero, replacing any message
    /// already there.
    pub(in crate::state) fn display_message(
        &mut self,
        client: ClientId,
        text: String,
    ) -> Result<Outcome, CommandError> {
        let expiry = self.config.display_time.map(|time| self.clock.now() + time);
        let entry = self
            .clients
            .get_mut(&client)
            .ok_or(CommandError::ClientNotFound(client))?;
        entry.message = Some(Message::new(text, entry.size.cols, expiry));
        self.redraw_message(client);
        Ok(Outcome::MessageShown)
    }

    /// Takes `client`'s message off its screen, if it has one.
    fn clear_message(&mut self, client: ClientId) {
        if let Some(entry) = self.clients.get_mut(&client)
            && entry.message.take().is_some()
        {
            self.redraw_message(client);
        }
    }

    /// Takes down every message whose time is up.
    pub(crate) fn expire_messages(&mut self) {
        let now = self.clock.now();
        let due: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, entry)| matches!(&entry.message, Some(Message { expiry: Some(at), .. }) if *at <= now))
            .map(|(&id, _)| id)
            .collect();
        for id in due {
            self.clear_message(id);
        }
    }

    /// Has `client`'s session redrawn, so its message appears or goes.
    fn redraw_message(&mut self, client: ClientId) {
        let attached = self.clients.get(&client).and_then(|entry| entry.attached);
        if let Some(session) = attached {
            self.mark_dirty(session);
        }
    }

    /// Ends each due client's held Escape, forwards a key left part way and
    /// ends a paste that went quiet, as
    /// [`PrefixDecoder::expire`](crate::keys::PrefixDecoder::expire) does,
    /// returning the actions in client order.
    pub(crate) fn expire_keys(&mut self) -> Vec<(ClientId, Vec<InputAction>)> {
        let now = self.clock.now();
        let mut due: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, entry)| entry.keys.deadline().is_some_and(|at| at <= now))
            .map(|(&id, _)| id)
            .collect();
        due.sort_unstable();
        due.into_iter()
            .filter_map(|id| {
                let entry = self.clients.get_mut(&id)?;
                let actions = entry.keys.expire(now, &self.config.keys);
                self.clear_message_on_keys(id, &actions);
                Some((id, actions))
            })
            .collect()
    }

    /// What `key` is bound to in `table`.
    pub(crate) fn binding(&self, key: Key, table: Table) -> Option<&Bound> {
        match table {
            Table::Prefix => self.config.keys.get(&key),
            Table::Root => self.config.keys.root(&key),
        }
    }

    /// The name of the process in `pane`'s foreground, if it can be read.
    pub(crate) fn pane_command(&self, pane: PaneId) -> Option<String> {
        let loc = self.locate(pane)?;
        let window = self.sessions.get(&loc.session)?.windows.get(&loc.window)?;
        window.panes.get(&pane)?.handle.probe.as_ref()?.command()
    }

    /// The binding that runs for `binding` when a client is looking at
    /// `focus`: `binding` itself, or the branch of each `if-pane-command` that
    /// the active pane's foreground process selects. `None` when the branch
    /// taken is missing. A process whose name cannot be read matches nothing.
    pub(crate) fn resolve_binding<'a>(
        &self,
        binding: &'a Binding,
        focus: Focus,
    ) -> Option<&'a Binding> {
        let Binding::IfPaneCommand {
            pattern,
            then,
            otherwise,
        } = binding
        else {
            return Some(binding);
        };
        let matched = self
            .pane_command(focus.pane)
            .is_some_and(|name| pattern.is_match(&name));
        let branch = if matched {
            Some(then)
        } else {
            otherwise.as_ref()
        };
        self.resolve_binding(branch?, focus)
    }

    /// The byte `send-prefix` types: the first prefix key.
    pub(crate) fn prefix_byte(&self) -> u8 {
        self.config.keys.prefix()
    }

    /// The byte `send-prefix -2` types, if `prefix2` is set.
    pub(crate) fn prefix2_byte(&self) -> Option<u8> {
        self.config.keys.prefix2()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_config::Options;
    use flummux_protocol::Size;

    use super::*;
    use crate::outbox::OutboxReceiver;
    use crate::settings::ServerConfig;
    use crate::state::harness::{Command, Harness, INPUT_BACKLOG, human};

    #[test]
    fn display_message_replaces_the_one_showing_and_needs_a_known_client() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let show = |client: u64, text: &str| Command::DisplayMessage {
            client: ClientId(client),
            text: text.to_owned(),
        };
        h.run(human(1), show(1, "first")).unwrap();
        h.run(human(1), show(1, "second")).unwrap();
        let shown = h.state.clients[&ClientId(1)].message.clone();
        assert_eq!(shown.map(|m| m.text).as_deref(), Some("second"));
        let err = h.run(human(1), show(7, "x")).unwrap_err();
        assert_eq!(err.to_string(), "can't find client: client 7");
    }

    /// Shows `text` on client 1's bottom row.
    fn show_message(h: &mut Harness, text: &str) {
        let cmd = Command::DisplayMessage {
            client: ClientId(1),
            text: text.into(),
        };
        h.run(human(1), cmd).unwrap();
    }

    /// `h` with client 1 attached to a session, showing the message "hi".
    fn showing_message(mut h: Harness) -> (Harness, OutboxReceiver) {
        let rx = h.client(1, 80, 24);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        show_message(&mut h, "hi");
        (h, rx)
    }

    /// A harness with `edit` applied to its options and the message "hi" on
    /// client 1, which stays until a key because `display-time` is 0.
    fn harness_with_lasting_message(edit: impl FnOnce(&mut Options)) -> (Harness, OutboxReceiver) {
        showing_message(Harness::with_options(|o| {
            o.display_time = 0;
            edit(o);
        }))
    }

    fn has_message(h: &Harness) -> bool {
        h.state.clients[&ClientId(1)].message.is_some()
    }

    #[test]
    fn host_reports_do_not_clear_the_message_but_keys_do() {
        let (mut h, _rx) = harness_with_lasting_message(|o| {
            o.focus_events = true;
            o.mouse = true;
        });
        h.state.feed_keys(ClientId(1), b"\x1b[O\x1b[I");
        h.state.feed_keys(ClientId(1), b"\x1b[<0;5;5M\x1b[<0;5;5m");
        assert!(has_message(&h));
        h.state.feed_keys(ClientId(1), b"x");
        assert!(!has_message(&h));
    }

    /// A harness under `config_text` showing a lasting message, which has typed
    /// `first` and then `read`: nothing comes of `read`, and when the deadline
    /// passes it is forwarded as typed and the message goes.
    fn assert_deadline_clears_the_message(config_text: &str, first: &[u8], read: &[u8]) {
        let config = flummux_config::parse(config_text).unwrap();
        let resolved = ServerConfig::resolve(&config, Some("/bin/sh")).unwrap();
        let (mut h, _rx) = showing_message(Harness::configured(resolved, INPUT_BACKLOG));
        h.state.feed_keys(ClientId(1), first);
        show_message(&mut h, "hi");
        assert_eq!(h.state.feed_keys(ClientId(1), read), []);
        assert!(has_message(&h));
        h.clock.advance(Duration::from_millis(10));
        let [(_, actions)] = &h.state.expire_keys()[..] else {
            panic!("the held key was due");
        };
        assert_eq!(actions, &[InputAction::Forward(read.to_vec())]);
        assert!(!has_message(&h));
    }

    /// Options for a lasting message, with `M-h` bound at the root so that an
    /// Escape typed without the prefix is held for `escape-time`.
    const ROOT_BOUND: &str =
        "[options]\ndisplay-time = 0\n[root-bindings]\n\"M-h\" = \"select-pane -L\"";

    #[test]
    fn the_prefix_alone_clears_the_message() {
        let (mut h, _rx) = harness_with_lasting_message(|_| {});
        assert_eq!(h.state.feed_keys(ClientId(1), b"\x02"), []);
        assert!(!has_message(&h));
    }

    #[test]
    fn a_held_escape_resolved_by_the_deadline_clears_the_message() {
        assert_deadline_clears_the_message(ROOT_BOUND, b"", b"\x1b");
    }

    #[test]
    fn a_part_way_root_key_forwarded_by_the_deadline_clears_the_message() {
        assert_deadline_clears_the_message(ROOT_BOUND, b"", b"\x1b[1;");
    }

    #[test]
    fn a_repeat_window_partial_resolved_by_the_deadline_clears_the_message() {
        let options = "[options]\ndisplay-time = 0\n";
        assert_deadline_clears_the_message(options, b"\x02\x1b[1;5A", b"\x1b[");
    }

    #[test]
    fn message_is_laid_out_again_when_the_client_resizes() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        show_message(&mut h, "a long message");
        let cells = |h: &Harness| {
            h.state.clients[&ClientId(1)]
                .message
                .as_ref()
                .unwrap()
                .cells
                .len()
        };
        assert_eq!(cells(&h), 80);
        h.state
            .resize_client(ClientId(1), Size::new(5, 24))
            .unwrap();
        assert_eq!(cells(&h), 5);
    }

    #[test]
    fn display_time_zero_keeps_the_message_until_a_key() {
        let (mut h, _rx) = harness_with_lasting_message(|_| {});
        assert_eq!(h.state.next_deadline(), None);
        h.clock.advance(Duration::from_secs(3600));
        h.state.expire_messages();
        assert!(has_message(&h));
        h.state.feed_keys(ClientId(1), b"x");
        assert!(!has_message(&h));
    }
}
