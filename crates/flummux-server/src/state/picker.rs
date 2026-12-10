//! `display-panes`: each visible pane's number over it on one client's
//! screen, until `display-panes-time` passes or the client types a key, which
//! goes to the numbers and nothing else. A single digit picks the pane with
//! that number.

use crate::bindings::TableId;
use crate::command::{Command, CommandError, Outcome, PaneTarget};
use crate::keys::{InputAction, KeyCode, Mods};
use crate::model::{ClientId, Picker};
use crate::state::State;

/// What the pane numbers on a client's screen made of an action they took.
#[derive(Debug, PartialEq)]
pub(crate) enum Pick {
    /// They closed, and nothing else comes of the action.
    Closed,
    /// They closed, and the person picked a pane by its number: this
    /// selects it.
    Pane(Command),
}

impl State {
    /// Puts the number of each pane on show over it on `client`'s screen,
    /// replacing the numbers already up, for `display-panes-time` from now,
    /// or until a key when that is zero. A client attached to nothing has no
    /// panes on show.
    ///
    /// # Errors
    ///
    /// [`CommandError::ClientNotFound`] if `client` is not connected.
    pub(in crate::state) fn display_panes(
        &mut self,
        client: ClientId,
    ) -> Result<Outcome, CommandError> {
        let window = self.focus(client).map(|focus| focus.window);
        let until = self.config.picker.time.map(|time| self.clock.now() + time);
        self.show_on_client(client, |entry| {
            entry.picker = window.map(|window| Picker { window, until });
        })
    }

    /// What `client`'s pane numbers made of `action`, if they took it, which
    /// every action but a mouse or focus report does while they show, taking
    /// them down; the rest of a paste they took is swallowed too. A single
    /// digit picks the pane of the numbered window with that number, if
    /// there is one.
    pub(crate) fn picker_takes(&mut self, client: ClientId, action: &InputAction) -> Option<Pick> {
        if matches!(action, InputAction::Mouse(_) | InputAction::Focus(_)) {
            return None;
        }
        let picker = self.picker_on_show(client)?;
        let entry = self.clients.get_mut(&client)?;
        entry.picker = None;
        if let InputAction::Paste { .. } = action {
            entry.swallow_paste = true;
        }
        self.redraw_client(client);
        let selection = self.picked(client, picker, action);
        Some(selection.map_or(Pick::Closed, Pick::Pane))
    }

    /// The `select-pane` that `action`, typed by `client` at `picker`, runs:
    /// none unless it is a single digit, the numbered window is still the one
    /// on show, and one of its panes has that number.
    fn picked(&self, client: ClientId, picker: Picker, action: &InputAction) -> Option<Command> {
        let digit = typed_digit(action)?;
        let window = self
            .focus(client)
            .map(|focus| focus.window)
            .filter(|window| *window == picker.window)?;
        let (_, shown) = self.window_in_session(window)?;
        let (_, pane) = shown
            .numbered_panes(self.config.windows.pane_base_index)
            .into_iter()
            .find(|(number, _)| *number == digit)?;
        Some(Command::SelectPane {
            window,
            origin: None,
            target: PaneTarget::Id(pane),
        })
    }

    /// Takes `client`'s pane numbers down when the read that decoded to
    /// `actions` ended on the prefix typed alone, unless a floating box on
    /// its screen takes the prefix first, and has its decoder forget the
    /// prefix, so that the key that closed the numbers does nothing else.
    /// Returns what forgetting it hands back for the pane, as
    /// [`PrefixDecoder::reset`](crate::keys::PrefixDecoder::reset) does.
    pub(in crate::state) fn picker_takes_prefix(
        &mut self,
        client: ClientId,
        actions: &[InputAction],
    ) -> Vec<InputAction> {
        let typed = actions.iter().any(InputAction::is_typed);
        let shown = self.picker_on_show(client).is_some();
        let Some(entry) = self.clients.get_mut(&client) else {
            return Vec::new();
        };
        let boxed = entry.floats.shown().is_some();
        if typed || boxed || !shown || !entry.keys.awaits_key_after_prefix() {
            return Vec::new();
        }
        entry.picker = None;
        let forgotten = entry.keys.reset();
        self.redraw_client(client);
        forgotten
    }

    /// Tells `client`'s decoder whether the next key typed is its pane
    /// numbers': they run nothing of that key, so a key typed after the
    /// prefix must not let the keys after it skip the prefix, in the same
    /// read or a later one. A floating box on the client's screen takes
    /// that key first, and then the numbers take none.
    pub(in crate::state) fn picker_takes_next_key(&mut self, client: ClientId) {
        let shown = self.picker_on_show(client).is_some();
        if let Some(entry) = self.clients.get_mut(&client) {
            let taken = shown && entry.floats.shown().is_none();
            entry.keys.set_next_key_taken(taken);
        }
    }

    /// `client`'s pane numbers, if they are up over the window on show.
    /// Numbers of a window that is no longer on show draw nothing, so they
    /// are taken down instead.
    fn picker_on_show(&mut self, client: ClientId) -> Option<Picker> {
        let on_show = self.focus(client).map(|focus| focus.window);
        let entry = self.clients.get_mut(&client)?;
        let picker = entry.picker?;
        if Some(picker.window) == on_show {
            return Some(picker);
        }
        entry.picker = None;
        None
    }

    /// Takes down every client's pane numbers whose time is up.
    pub(crate) fn expire_pickers(&mut self) {
        let now = self.clock.now();
        for client in self.clients_due(now, |entry| entry.picker?.until) {
            if let Some(entry) = self.clients.get_mut(&client) {
                entry.picker = None;
            }
            self.redraw_client(client);
        }
    }
}

/// The digit `action` typed: one ASCII digit forwarded alone, or a digit
/// key bound at the root and typed with no modifier.
fn typed_digit(action: &InputAction) -> Option<u32> {
    match action {
        InputAction::Forward(bytes) => match bytes.as_slice() {
            [byte] => char::from(*byte).to_digit(10),
            _ => None,
        },
        InputAction::Key { key, table }
            if *table == TableId::ROOT && key.mods == Mods::default() =>
        {
            match key.code {
                KeyCode::Char(c) => c.to_digit(10),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_config::InputMode;
    use flummux_protocol::Size;

    use crate::clock::Clock;
    use crate::command::{Axis, CommandKind, Outcome};
    use crate::floating::tests::float;
    use crate::keys::InputAction;
    use crate::model::ClientId;
    use crate::outbox::OutboxReceiver;
    use crate::state::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, PaneId, Policy, agent, denied_kind, human,
    };
    use crate::testing::config_from;

    /// Client 1 viewing session `a`, split into `%0` (active) and `%1` side
    /// by side, under the configuration `toml` with the status bar off, with
    /// the pane numbers up.
    fn numbered(toml: &str) -> (Harness, OutboxReceiver) {
        let mut config = config_from(toml);
        config.status.position = None;
        let (mut h, rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
        h.split(0, Axis::LeftRight, false);
        h.settle();
        show_numbers(&mut h);
        (h, rx)
    }

    /// Runs `display-panes` for client 1, as client 1's person.
    fn show_numbers(h: &mut Harness) {
        let shown = h.run(
            human(1),
            Command::DisplayPanes {
                client: ClientId(1),
            },
        );
        assert_eq!(shown.ok(), Some(Outcome::MessageShown));
    }

    fn numbers_up(h: &Harness) -> bool {
        h.state.clients[&ClientId(1)].picker.is_some()
    }

    fn active(h: &Harness) -> PaneId {
        h.window_of(0).active
    }

    fn windows(h: &Harness) -> usize {
        h.session(0).windows.len()
    }

    /// Acts on `actions` as client 1's input.
    fn act(h: &mut Harness, actions: Vec<InputAction>) {
        drop(h.state.act_on(ClientId(1), actions));
    }

    /// Types `bytes` as client 1 and acts on what they decode to.
    fn press(h: &mut Harness, bytes: &[u8]) {
        let actions = h.state.feed_keys(ClientId(1), bytes);
        act(h, actions);
    }

    fn forward(bytes: &[u8]) -> Vec<InputAction> {
        vec![InputAction::Forward(bytes.to_vec())]
    }

    /// Asserts that the numbers are gone, that `pane` is the active pane and
    /// that nothing reached either pane.
    fn assert_closed_on(h: &mut Harness, pane: PaneId) {
        assert!(!numbers_up(h));
        assert_eq!(active(h), pane);
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
        assert_eq!(h.typed(1), Vec::<Vec<u8>>::new());
    }

    /// Asserts that the numbers are gone without picking a pane, and that
    /// nothing reached either pane.
    fn assert_closed_without_picking(h: &mut Harness) {
        assert_closed_on(h, P0);
    }

    #[test]
    fn a_digit_picks_the_pane_with_that_number() {
        let (mut h, _rx) = numbered("[options]\npane-base-index = 1\n");
        act(&mut h, forward(b"2"));
        assert_closed_on(&mut h, P1);
    }

    #[test]
    fn any_other_key_closes_and_does_nothing_else() {
        for read in [&b"x"[..], b"9", b"\x1b[A"] {
            let (mut h, _rx) = numbered("");
            press(&mut h, read);
            assert_closed_without_picking(&mut h);
        }
        let (mut h, _rx) = numbered("");
        press(&mut h, b"\x02c");
        assert_closed_without_picking(&mut h);
        assert_eq!(windows(&h), 1, "the bound key only closed the numbers");
    }

    #[test]
    fn a_run_of_digits_or_a_paste_closes_without_picking() {
        let paste = |bytes: &[u8], starts| InputAction::Paste {
            bytes: bytes.to_vec(),
            starts,
        };
        let reads = [
            vec![forward(b"12")],
            vec![vec![paste(b"\x1b[200~1\x1b[201~", true)]],
            vec![
                vec![paste(b"\x1b[200~1", true)],
                vec![paste(b"\x1b[201~", false)],
            ],
        ];
        for read in reads {
            let (mut h, _rx) = numbered("");
            for actions in read {
                act(&mut h, actions);
            }
            assert_closed_without_picking(&mut h);
        }
    }

    #[test]
    fn the_prefix_alone_closes_the_numbers_and_is_forgotten() {
        let (mut h, _rx) = numbered("");
        press(&mut h, b"\x02");
        assert!(!numbers_up(&h));
        press(&mut h, b"c");
        assert_eq!(h.typed(0), [b"c".to_vec()]);
        assert_eq!(windows(&h), 1);
    }

    fn width_of_p0(h: &Harness) -> Option<u16> {
        h.window_of(0).layout.rect_of(P0).map(|rect| rect.cols)
    }

    #[test]
    fn a_repeatable_key_the_numbers_take_lets_no_key_skip_the_prefix() {
        let ctrl_right = b"\x1b[1;5C";
        let taken = [b"\x02", &ctrl_right[..]].concat();
        let reads = [
            vec![taken.clone(), ctrl_right.to_vec()],
            vec![[&taken[..], ctrl_right].concat()],
        ];
        for read in reads {
            let (mut h, _rx) = numbered("");
            let width = width_of_p0(&h);
            for bytes in &read {
                press(&mut h, bytes);
            }
            assert!(!numbers_up(&h));
            assert_eq!(active(&h), P0);
            assert_eq!(h.typed(0), [ctrl_right.to_vec()], "{read:?}");
            assert_eq!(width_of_p0(&h), width, "{read:?}");
        }
    }

    #[test]
    fn a_repeatable_key_the_numbers_take_at_its_deadline_lets_no_key_skip_the_prefix() {
        let bound = "[bindings]\n\"Escape\" = { command = \"resize-pane -R\", repeat = true }\n";
        let (mut h, _rx) = numbered(bound);
        let width = width_of_p0(&h);
        press(&mut h, b"\x02\x1b");
        assert!(numbers_up(&h), "the Escape waits for its deadline");
        h.clock.advance(Duration::from_secs(1));
        h.state.act_on_due_keys();
        assert_closed_without_picking(&mut h);
        press(&mut h, b"\x1b[1;5C");
        assert_eq!(h.typed(0), [b"\x1b[1;5C".to_vec()]);
        assert_eq!(width_of_p0(&h), width);
    }

    #[test]
    fn mouse_and_focus_reports_pass() {
        let (mut h, _rx) = numbered("[options]\nmouse = true\nfocus-events = true\n");
        press(&mut h, b"\x1b[I");
        press(&mut h, b"\x1b[<0;5;5M\x1b[<0;5;5m");
        assert!(numbers_up(&h));
    }

    #[test]
    fn a_floating_box_takes_keys_first() {
        let (mut h, _rx) = numbered("");
        h.state.open_float(ClientId(1), float("q", &[], None));
        let box_up = |h: &Harness| h.state.clients[&ClientId(1)].floats.shown().is_some();
        press(&mut h, b"\x02");
        assert!(box_up(&h) && numbers_up(&h), "the box swallowed the prefix");
        press(&mut h, b"c");
        assert!(!box_up(&h) && numbers_up(&h), "the key closed the box");
        assert_eq!(windows(&h), 1);
        press(&mut h, b"x");
        assert_closed_without_picking(&mut h);
    }

    #[test]
    fn the_numbers_go_after_display_panes_time() {
        let (mut h, _rx) = numbered("");
        let shown_at = h.clock.now();
        let until = Some(shown_at + Duration::from_millis(1000));
        assert_eq!(h.state.next_deadline(), until);
        h.clock.advance(Duration::from_millis(999));
        h.state.expire_pickers();
        assert!(numbers_up(&h));
        h.clock.advance(Duration::from_millis(1));
        h.state.expire_pickers();
        assert!(!numbers_up(&h));

        show_numbers(&mut h);
        h.clock.advance(Duration::from_millis(500));
        show_numbers(&mut h);
        h.clock.advance(Duration::from_millis(999));
        h.state.expire_pickers();
        assert!(
            numbers_up(&h),
            "the second display-panes replaced the first"
        );

        let (mut h, _rx) = numbered("[options]\ndisplay-panes-time = 0\n");
        assert_eq!(h.state.next_deadline(), None);
        h.clock.advance(Duration::from_secs(3600));
        h.state.expire_pickers();
        assert!(numbers_up(&h));
    }

    #[test]
    fn numbers_of_a_window_no_longer_on_show_take_no_key() {
        let (mut h, _rx) = numbered("[options]\ndisplay-panes-time = 0\n");
        let (_, pane) = h.new_window(0, true);
        press(&mut h, b"x");
        assert!(!numbers_up(&h));
        assert_eq!(h.typed(pane.0), [b"x".to_vec()]);

        let (mut h, _rx) = numbered("[options]\ndisplay-panes-time = 0\n");
        h.new_window(0, true);
        press(&mut h, b"\x02");
        press(&mut h, b"c");
        assert_eq!(windows(&h), 3, "the prefix was kept for the next key");
    }

    #[test]
    fn attach_and_detach_take_the_numbers_down() {
        let (mut h, _rx) = numbered("");
        h.attach(1, Some("a")).unwrap();
        assert!(!numbers_up(&h));
        show_numbers(&mut h);
        h.detach(1);
        assert!(!numbers_up(&h));
    }

    #[test]
    fn agent_display_panes_denied_by_default_allowed_when_listed() {
        let numbers = Command::DisplayPanes {
            client: ClientId(1),
        };
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let denied = h.run(agent(7), numbers.clone());
        assert_eq!(denied_kind(&denied), Some(CommandKind::DisplayMessage));
        assert!(!numbers_up(&h));

        let policy = Policy::with_dangerous([CommandKind::DisplayMessage], InputMode::OwnPanes);
        let (mut h, _rx) = Harness::viewing_under(policy, INPUT_BACKLOG, Size::new(80, 24));
        assert_eq!(h.run(agent(7), numbers).ok(), Some(Outcome::MessageShown));
        assert!(numbers_up(&h));
    }

    /// Client 1 viewing `%0` and the active `%1` side by side under the
    /// `[options]` line `options` with the bar off, `%1` in copy mode entered
    /// with `prefix [`, and the pane numbers up, opened with `prefix q`.
    fn numbered_over_copy_mode(options: &str) -> Harness {
        let mut config = config_from(&format!("[options]\n{options}\n"));
        config.status.position = None;
        let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
        h.split(0, Axis::LeftRight, false);
        h.human_selects(1);
        h.settle();
        h.input(1, b"\x02[");
        assert!(in_copy_mode(&h, 1));
        h.input(1, b"\x02q");
        assert!(numbers_up(&h));
        h
    }

    fn in_copy_mode(h: &Harness, pane: u32) -> bool {
        h.pane(pane).copy.is_some()
    }

    #[test]
    fn a_digit_picks_a_pane_while_the_active_one_is_in_copy_mode() {
        for keys in ["vi", "emacs"] {
            let mut h = numbered_over_copy_mode(&format!("mode-keys = \"{keys}\""));
            h.input(1, b"0");
            assert!(!numbers_up(&h), "{keys}");
            assert_eq!(active(&h), P0, "{keys}");
            assert!(in_copy_mode(&h, 1), "{keys}");
            assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
            assert_eq!(h.typed(1), Vec::<Vec<u8>>::new());
        }
    }

    #[test]
    fn the_key_that_closes_the_numbers_does_nothing_in_copy_mode() {
        for (keys, closing) in [("vi", b"q"), ("emacs", b"x")] {
            let mut h = numbered_over_copy_mode(&format!("mode-keys = \"{keys}\""));
            let cursor = h.pane(1).copy.as_ref().unwrap().cursor();
            h.input(1, closing);
            assert!(!numbers_up(&h), "{keys}");
            assert!(
                in_copy_mode(&h, 1),
                "the key only took the numbers down ({keys})"
            );
            assert_eq!(h.pane(1).copy.as_ref().unwrap().cursor(), cursor, "{keys}");
            assert_eq!(active(&h), P1, "{keys}");
            assert_eq!(h.typed(1), Vec::<Vec<u8>>::new(), "{keys}");
            h.input(1, b"q");
            assert!(!in_copy_mode(&h, 1), "copy mode reads keys again ({keys})");
        }
    }
}
