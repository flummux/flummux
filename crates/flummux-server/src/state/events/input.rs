//! A client's input: decoding its keys one action at a time under what takes
//! them, what they are bound to, the message a key takes down,
//! and the keys a floating box takes before anything else sees them: any
//! key, or the key after the prefix, closes a box that only shows, and a box
//! that asks swallows every key but its answer.

use std::time::{Duration, Instant};

use flummux_protocol::TermModes;

use crate::bindings::{Binding, Bound, TableId};
use crate::command::{CommandError, DisplayText, InSession, Outcome, PaneFields, Shown};
use crate::floating::{Content, Ending, Float, Opener, ReadSoFar, Take};
use crate::format::{Context, Span};
use crate::keys::{Decoded, InputAction, Key, Taker};
use crate::model::{ClientEntry, ClientId, Focus, Life, Message, PaneId};
use crate::render::{MESSAGE_STYLE, text_width};
use crate::state::State;

/// The title of a box holding a message too wide for the message row.
const MESSAGE_TITLE: &str = "Message";
/// The footer of a box holding a message too wide for the message row.
const MESSAGE_FOOTER: &str = "any key closes";

impl State {
    /// Decodes all of `bytes` as `client`'s input, one
    /// [`State::decode_step`] after another, as if each key ran and changed
    /// nothing but the repeat window it opens.
    #[cfg(test)]
    pub(crate) fn feed_keys(&mut self, client: ClientId, bytes: &[u8]) -> Vec<InputAction> {
        let now = self.now();
        let mut read = ReadSoFar::new(false, now);
        let mut actions = Vec::new();
        let mut used = 0;
        loop {
            let step = self.decode_step(client, &bytes[used..], now, &mut read);
            if let Some(entry) = self.clients.get_mut(&client) {
                entry.keys.keys_ran(&step.actions, now, &self.config.keys);
            }
            actions.extend(step.actions);
            used += step.used;
            if step.done {
                return actions;
            }
        }
    }

    /// Whether a read of `bytes` from `client` holds a bracketed paste: the
    /// client is inside one or the read holds a start bracket.
    pub(crate) fn read_holds_paste(&self, client: ClientId, bytes: &[u8]) -> bool {
        self.clients
            .get(&client)
            .is_some_and(|entry| entry.keys.holds_paste(bytes))
    }

    /// Decodes the next action of `bytes`, the rest of a read of `client`'s
    /// that arrived at `now`, as
    /// [`PrefixDecoder::decode_next`](crate::keys::PrefixDecoder::decode_next)
    /// does; the caller acts on it, then decodes the next. The base table
    /// and what is on the client's screen are those of this moment, so each
    /// action is decoded under what the one before it left.
    ///
    /// The client is marked the one used most recently if its decoder says
    /// it was used, as
    /// [`PrefixDecoder::take_use`](crate::keys::PrefixDecoder::take_use)
    /// does, but its session is not fitted to it here:
    /// [`State::client_input`] does that once the whole read has been acted
    /// on. The first step of `read` that types takes down the client's
    /// message; no later one does, so a message the read itself shows stays.
    /// An unknown client gets no actions and its read is done.
    pub(crate) fn decode_step(
        &mut self,
        client: ClientId,
        bytes: &[u8],
        now: Instant,
        read: &mut ReadSoFar,
    ) -> Decoded {
        let base = self.base_table(client);
        let taker = self.taker(client);
        let Some(entry) = self.clients.get_mut(&client) else {
            return Decoded {
                actions: Vec::new(),
                used: bytes.len(),
                typed_at: now,
                done: true,
            };
        };
        entry.keys.set_base(base);
        entry.keys.set_taker(taker);
        let step = entry.keys.decode_next(bytes, now, &self.config.keys);
        if entry.keys.take_use() {
            self.mark_used(client);
        }
        let typed = self.took_typing(client, &step.actions);
        if typed && !read.message_cleared {
            read.message_cleared = true;
            self.clear_message(client);
        }
        step
    }

    /// What takes the next key `client` types: the box on its screen, else
    /// the pane numbers, else its focused pane, which that key closes if the
    /// pane is dead and was kept until one is typed.
    fn taker(&mut self, client: ClientId) -> Taker {
        let boxed = self
            .clients
            .get(&client)
            .and_then(|entry| entry.floats.taker());
        if let Some(taker) = boxed {
            return taker;
        }
        if let Some(picker) = self.picker_on_show(client) {
            return Taker::Numbers { nth: picker.nth };
        }
        let closes = self
            .focus(client)
            .and_then(|focus| self.pane(focus.pane))
            .is_some_and(|pane| matches!(&pane.life, Life::Dead(dead) if dead.closes_on_key));
        if closes {
            Taker::ClosingPane
        } else {
            Taker::Pane
        }
    }

    /// Notes that `client` has `key`, decoded for `table`, run now, as
    /// [`PrefixDecoder::key_ran`](crate::keys::PrefixDecoder::key_ran) does.
    pub(crate) fn key_ran(&mut self, client: ClientId, key: &Key, table: TableId) {
        let now = self.now();
        if let Some(entry) = self.clients.get_mut(&client) {
            entry.keys.key_ran(key, table, now, &self.config.keys);
        }
    }

    /// Takes `client`'s message down if the decoder just reported a key typed:
    /// the prefix, or an action that is a key, the bytes of one or a paste.
    /// Host focus reports and mouse events are not keys.
    pub(in crate::state) fn clear_message_on_keys(
        &mut self,
        client: ClientId,
        actions: &[InputAction],
    ) {
        if self.took_typing(client, actions) {
            self.clear_message(client);
        }
    }

    /// Whether `client` typed something in the input that decoded to
    /// `actions`, which [`State::clear_message_on_keys`] says what counts as.
    /// Forgets that the prefix was pressed, so it counts once.
    fn took_typing(&mut self, client: ClientId, actions: &[InputAction]) -> bool {
        let prefix_pressed = self
            .clients
            .get_mut(&client)
            .is_some_and(|entry| entry.keys.take_prefix_press());
        let typed = actions
            .iter()
            .any(|action| !matches!(action, InputAction::Mouse(_) | InputAction::Focus(_)));
        prefix_pressed || typed
    }

    /// Whether a box on `client`'s screen took `action`, ending the box if it
    /// should. A key of a `read` that held a paste never answers or closes a
    /// box, which swallows it: pasted text can hold its own end and start
    /// brackets around a `y`. Typed bytes that the read follows with part of
    /// a key do not answer one either: they were not typed alone. A key that
    /// ends a box does nothing else; the keys after it act on what is there
    /// then, a prefix the decoder holds after it among them.
    pub(crate) fn float_takes(
        &mut self,
        client: ClientId,
        action: &InputAction,
        read: ReadSoFar,
    ) -> bool {
        let modes = self
            .focus(client)
            .and_then(|focus| self.pane_modes(focus.pane))
            .unwrap_or_default();
        let typed = if read.pasted {
            None
        } else {
            self.type_into_float(client, action, modes)
        };
        let Some(take) = typed.or_else(|| self.judge_float(client, action, modes, read)) else {
            return false;
        };
        match take {
            Take::Pass => false,
            Take::Swallow => true,
            Take::End(ending) => {
                self.end_shown_float(client, ending);
                let taker = self.taker(client);
                if let Some(entry) = self.clients.get_mut(&client) {
                    entry.keys.hand_on(taker);
                }
                true
            }
        }
    }

    /// What the box on `client`'s screen does with `action` by its keys, for
    /// a box that is not typed into. `None` when no box is up. A key of
    /// `read` is judged typed when `read` arrived, however long the keys
    /// before it took, so a box that a key of the read uncovered is never
    /// answered by the rest of it. A key in a read that held a paste is
    /// swallowed, and so are typed bytes that would answer if the decoder,
    /// which has just decoded them, holds part of another key that came
    /// after them.
    fn judge_float(
        &self,
        client: ClientId,
        action: &InputAction,
        modes: TermModes,
        read: ReadSoFar,
    ) -> Option<Take> {
        let entry = self.clients.get(&client)?;
        let shown = entry.floats.shown()?;
        let runs_on = matches!(action, InputAction::Forward(_)) && entry.keys.is_inside_key();
        Some(match shown.takes(action, modes, read.at) {
            Take::Pass => Take::Pass,
            _ if read.pasted => Take::Swallow,
            Take::End(Ending::Answered(_)) if runs_on => Take::Swallow,
            take => take,
        })
    }

    /// Types `action` into the box on `client`'s screen if it takes a line of
    /// text, and has the client redrawn when the box swallowed it. `None`
    /// when no such box is up.
    fn type_into_float(
        &mut self,
        client: ClientId,
        action: &InputAction,
        modes: TermModes,
    ) -> Option<Take> {
        let (floats, screen, position) = self.floats_and_place(client)?;
        let take = floats.type_into(action, modes, screen, position)?;
        if take == Take::Swallow {
            self.redraw_client(client);
        }
        Some(take)
    }

    /// Whether bytes of `client`'s paste are swallowed: all of a paste that
    /// began, at the bytes that hold its start bracket (`starts`), while a
    /// box or the pane numbers were on the client's screen, even once they
    /// have gone; none of one that began without them, even once they are
    /// up. A paste never answers or closes a box, and one that begins at the
    /// numbers takes them down.
    pub(crate) fn paste_swallowed(&mut self, client: ClientId, starts: bool) -> bool {
        if starts {
            let taker = self.taker(client);
            if let Taker::Numbers { .. } = taker {
                self.close_picker(client);
            }
            if let Some(entry) = self.clients.get_mut(&client) {
                entry.swallow_paste = taker.covers_pane();
            }
        }
        self.clients
            .get(&client)
            .is_some_and(|entry| entry.swallow_paste)
    }

    /// Shows the message `text` to `client`, as [`State::display_message`]
    /// does: a plain text as it is written, a format expanded against its
    /// pane, with its styles on the row.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneNotFound`] if a format's pane has gone,
    /// [`CommandError::Format`] if its expansion passes a bound, and
    /// [`CommandError::ClientNotFound`] if `client` has gone.
    pub(in crate::state) fn show_message(
        &mut self,
        client: ClientId,
        text: &DisplayText,
    ) -> Result<Outcome, CommandError> {
        let spans = match text.shown() {
            Shown::Plain(text) => plain(text.clone()),
            Shown::Format { format, pane } => {
                let row = self.pane_row(*pane, PaneFields::written_by(Some(format)))?;
                let ctx = Context {
                    row: &row,
                    user: self.user_values(row.session_id()),
                };
                format.expand_styled(&ctx, MESSAGE_STYLE)?
            }
        };
        self.display_spans(client, spans, self.config.message.lasts)
    }

    /// Shows `text` to `client`: on its message row, as
    /// [`State::show_on_row`] does, when the text fits the row or the client
    /// is attached to nothing; otherwise in a box over its panes, which lasts
    /// `display-time` from when it is shown, or until a key when that is
    /// zero.
    pub(crate) fn display_message(
        &mut self,
        client: ClientId,
        text: String,
    ) -> Result<Outcome, CommandError> {
        self.display_spans(client, plain(text), self.config.message.lasts)
    }

    /// Shows `spans` to `client`, as [`State::display_message`] shows a
    /// text: the box shows their text without its styles. The message lasts
    /// `lasts` from when it is shown, or until a key when that is `None`.
    pub(in crate::state) fn display_spans(
        &mut self,
        client: ClientId,
        spans: Vec<Span>,
        lasts: Option<Duration>,
    ) -> Result<Outcome, CommandError> {
        let text: String = spans.iter().map(|span| span.text.as_str()).collect();
        let too_wide = self.clients.get(&client).is_some_and(|entry| {
            entry.attached.is_some() && text_width(&text) > usize::from(entry.size.cols)
        });
        if !too_wide {
            return self.show_spans_on_row(client, spans, lasts);
        }
        self.clear_message(client);
        let float = Float {
            content: Content::new(MESSAGE_TITLE, &text, Some(MESSAGE_FOOTER)),
            keys: Vec::new(),
            lasts,
            opener: Opener::Message,
            entry: None,
            tree: None,
        };
        self.open_float(client, float);
        Ok(Outcome::MessageShown)
    }

    /// Shows `text` on `client`'s message row for `display-time`, or until
    /// the client types a key when that is zero, replacing any message
    /// already there.
    pub(in crate::state) fn show_on_row(
        &mut self,
        client: ClientId,
        text: String,
    ) -> Result<Outcome, CommandError> {
        self.show_spans_on_row(client, plain(text), self.config.message.lasts)
    }

    /// Shows `spans` on `client`'s message row, as [`State::show_on_row`]
    /// shows a text, but for `lasts` from now, or until a key when that is
    /// `None`.
    pub(in crate::state) fn show_spans_on_row(
        &mut self,
        client: ClientId,
        spans: Vec<Span>,
        lasts: Option<Duration>,
    ) -> Result<Outcome, CommandError> {
        let expiry = lasts.map(|time| self.clock.now() + time);
        self.show_on_client(client, |entry| {
            entry.message = Some(Message::new(spans, entry.size.cols, expiry));
        })
    }

    /// Changes what `client` shows over its panes with `show`, and has its
    /// session redrawn.
    ///
    /// # Errors
    ///
    /// [`CommandError::ClientNotFound`] if `client` is not connected.
    pub(in crate::state) fn show_on_client(
        &mut self,
        client: ClientId,
        show: impl FnOnce(&mut ClientEntry),
    ) -> Result<Outcome, CommandError> {
        let entry = self
            .clients
            .get_mut(&client)
            .ok_or(CommandError::ClientNotFound(client))?;
        show(entry);
        self.redraw_client(client);
        Ok(Outcome::MessageShown)
    }

    /// Takes `client`'s message off its screen, if it has one.
    fn clear_message(&mut self, client: ClientId) {
        if let Some(entry) = self.clients.get_mut(&client)
            && entry.message.take().is_some()
        {
            self.redraw_client(client);
        }
    }

    /// Takes down every message whose time is up.
    pub(crate) fn expire_messages(&mut self) {
        let now = self.clock.now();
        let due = self.clients_due(now, |entry| entry.message.as_ref()?.expiry);
        for id in due {
            self.clear_message(id);
        }
    }

    /// Has `client`'s session redrawn, so what is drawn over its panes
    /// alone, its message or its floating box, appears or goes.
    pub(in crate::state) fn redraw_client(&mut self, client: ClientId) {
        let attached = self.clients.get(&client).and_then(|entry| entry.attached);
        if let Some(session) = attached {
            self.mark_dirty(session);
        }
    }

    /// What `key` is bound to in `table`.
    pub(crate) fn binding(&self, key: Key, table: TableId) -> Option<&Bound> {
        self.config.keys.get(table, &key)
    }

    /// The name of the process in `pane`'s foreground, if it can be read.
    pub(crate) fn pane_command(&self, pane: PaneId) -> Option<String> {
        self.probe(pane)?.command()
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

/// `text` as a message in the row's own style.
pub(in crate::state) fn plain(text: String) -> Vec<Span> {
    vec![Span {
        style: MESSAGE_STYLE,
        text,
    }]
}

#[cfg(test)]
mod read_tests;

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_config::Options;
    use flummux_protocol::Size;

    use super::*;
    use crate::floating::tests::{ESCAPE, N, Y, float};
    use crate::floating::{ANSWER_GUARD, LineEntry, Shown};
    use crate::model::SessionId;
    use crate::outbox::OutboxReceiver;
    use crate::settings::ServerConfig;
    use crate::state::harness::{Command, Harness, INPUT_BACKLOG, human, row_message};
    use crate::testing::config_from;

    /// Opens a box taking a line of text, which starts as `prefill`, on
    /// client 1.
    fn open_line_box(h: &mut Harness, prefill: &str) {
        let entry = LineEntry::new(prefill, 64);
        let float = Float::taking_line("Rename", None, entry, Opener::Message);
        h.state.open_float(ClientId(1), float);
    }

    /// Client 1 viewing a session with root `F6` bound to `command`.
    fn f6_runs(command: &str) -> (Harness, OutboxReceiver) {
        let config = config_from(&format!("[root-bindings]\nF6 = \"{command}\"\n"));
        Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24))
    }

    #[test]
    fn a_key_after_one_that_failed_in_its_read_leaves_the_failure_on_screen() {
        for (command, failure) in [
            ("send-keys -X cancel", "pane %0 is not in copy mode"),
            ("select-window -t @9", "can't find window: @9"),
        ] {
            let (mut h, _rx) = f6_runs(command);
            h.input(1, b"\x1b[17~x");
            assert_eq!(row_message(&h).as_deref(), Some(failure));
            assert_eq!(h.typed(0), [b"x".to_vec()], "the key after it still acts");
            h.input(1, b"y");
            assert_eq!(row_message(&h), None, "a key of the next read clears it");
        }
    }

    #[test]
    fn a_key_takes_down_the_message_shown_before_its_read_but_not_one_of_the_read() {
        let (mut h, _rx) = f6_runs("display-message new");
        h.show_message(1, "old");
        h.input(1, b"a\x1b[17~b");
        assert_eq!(row_message(&h).as_deref(), Some("new"));
    }

    #[test]
    fn the_last_failure_of_a_read_is_the_one_shown() {
        let (mut h, _rx) = f6_runs("send-keys -X cancel");
        h.input(1, b"\x1b[17~\x029");
        assert_eq!(row_message(&h).as_deref(), Some("can't find window: 9"));
    }

    /// Has client 1 type `bytes`, as the event loop acts on them.
    fn type_keys(h: &mut Harness, bytes: &[u8]) {
        h.state.run_read(ClientId(1), bytes).unwrap();
    }

    fn line_box_body(h: &Harness) -> Option<String> {
        let shown = h.state.clients[&ClientId(1)].floats.shown()?;
        Some(shown.float.content.body.clone())
    }

    #[test]
    fn a_box_with_a_line_takes_typing_but_not_a_paste_and_nothing_reaches_the_pane() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        open_line_box(&mut h, "sh");
        type_keys(&mut h, b"ell");
        assert_eq!(line_box_body(&h).as_deref(), Some("shell"));
        type_keys(&mut h, b"\x02d");
        type_keys(&mut h, b"\x1b[200~xyz\x1b[201~");
        type_keys(&mut h, b"!\x1b[200~xyz\x1b[201~");
        assert_eq!(line_box_body(&h).as_deref(), Some("shell"));
        assert!(h.state.clients[&ClientId(1)].attached.is_some());
        type_keys(&mut h, b"\x15ok\r");
        assert_eq!(line_box_body(&h), None, "Enter ends the box");
        assert!(h.typed(0).is_empty(), "nothing reached the pane");
    }

    /// Has `h`'s client 1 end a line box with Enter in a read that then
    /// starts a paste's start bracket, and finish the paste in the next
    /// read: the pane gets the paste whole, its start bracket included.
    fn assert_paste_after_enter_reaches_the_pane_whole(mut h: Harness) {
        open_line_box(&mut h, "sh");
        type_keys(&mut h, b"\r\x1b[20");
        assert_eq!(line_box_body(&h), None, "Enter ends the box");
        type_keys(&mut h, b"0~hello\x1b[201~");
        assert_eq!(h.typed(0).concat(), b"\x1b[200~hello\x1b[201~");
    }

    #[test]
    fn a_paste_begun_in_the_read_that_ended_a_line_box_reaches_the_pane_whole() {
        let (h, _rx) = Harness::viewing(INPUT_BACKLOG);
        assert_paste_after_enter_reaches_the_pane_whole(h);
        let (h, _rx) = showing_message(Harness::with_options(|o| o.focus_events = true));
        assert_paste_after_enter_reaches_the_pane_whole(h);
    }

    /// Options that forward keys as they are typed, and options under which
    /// every key is decoded, with `M-h` bound at the root.
    const DECODING_MODES: [&str; 2] = ["", ROOT_BOUND];

    /// Client 1 viewing a session under `config_text`, showing a message.
    fn viewing_under(config_text: &str) -> (Harness, OutboxReceiver) {
        let config = flummux_config::parse(config_text).unwrap();
        let resolved = ServerConfig::resolve(&config, Some("/bin/sh")).unwrap();
        showing_message(Harness::configured(resolved, INPUT_BACKLOG))
    }

    /// Client 1 viewing a session under `config_text`, with a line box up.
    fn line_box_under(config_text: &str) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = viewing_under(config_text);
        open_line_box(&mut h, "sh");
        (h, rx)
    }

    /// Client 1 under `config_text`, having ended a line box with Enter in
    /// a read that goes on with `rest`.
    fn end_line_box_with(config_text: &str, rest: &[u8]) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = line_box_under(config_text);
        let mut read = b"\r".to_vec();
        read.extend_from_slice(rest);
        type_keys(&mut h, &read);
        assert_eq!(line_box_body(&h), None, "Enter ends the box");
        (h, rx)
    }

    /// Under each of [`DECODING_MODES`], client 1 types `half` of a key
    /// into the rename prompt, a resize closes the prompt, and `then`
    /// happens: the pane gets `pane`, and no binding runs.
    fn assert_half_key_cut_off(half: &[u8], then: impl Fn(&mut Harness), pane: &[u8]) {
        for mode in DECODING_MODES {
            let (mut h, _rx) = viewing_under(mode);
            h.input(1, b"\x02,");
            h.input(1, half);
            h.resize(1, Size::new(80, 2)).unwrap();
            assert_eq!(line_box_body(&h), None, "{mode:?}: the resize closed it");
            then(&mut h);
            assert_eq!(h.typed(0).concat(), pane, "{mode:?}: {half:?}");
            assert_eq!(windows(&h), 1, "{mode:?}: {half:?}");
        }
    }

    #[test]
    fn the_rest_of_a_key_a_resize_cut_off_is_swallowed_and_the_next_key_typed() {
        for (half, rest) in [
            (&b"\x1b"[..], &b"[Ax"[..]),
            (b"\x1b[1", b";5Ax"),
            (b"\x1bO", b"Px"),
            (b"\xc3", b"\xa9x"),
            (b"\xf0\x9f", b"\x99\x82x"),
            (b"\x1b[20", b"5~x"),
            (b"\x1b\xc3", b"\xa9x"),
            (b"\x02\x1b", b"[Ax"),
        ] {
            assert_half_key_cut_off(half, |h| type_keys(h, rest), b"x");
            let given_up = |h: &mut Harness| {
                pass_escape_time(h);
                type_keys(h, b"[A");
            };
            assert_half_key_cut_off(half, given_up, b"[A");
        }
    }

    #[test]
    fn a_mouse_report_begun_after_enter_reaches_no_pane_as_text() {
        let mouse = "[options]\nmouse = true\n";
        let (mut h, _rx) = line_box_under(mouse);
        type_keys(&mut h, b"\r\x1b[<0;5");
        type_keys(&mut h, b";5mx");
        assert_eq!(h.typed(0).concat(), b"x");
    }

    /// Lets `escape-time` pass, and acts on the keys given up on.
    fn pass_escape_time(h: &mut Harness) {
        h.clock.advance(Duration::from_millis(10));
        h.state.act_on_due_keys();
    }

    #[test]
    fn a_paste_begun_after_enter_and_completed_after_escape_time_reaches_the_pane_whole() {
        for mode in DECODING_MODES {
            for rest in [&b"\x1b"[..], b"\x1b[", b"\x1b[20"] {
                let (mut h, _rx) = end_line_box_with(mode, rest);
                pass_escape_time(&mut h);
                let mut next = b"\x1b[200~".get(rest.len()..).unwrap().to_vec();
                next.extend_from_slice(b"hello\x1b[201~");
                type_keys(&mut h, &next);
                assert_eq!(
                    h.typed(0).concat(),
                    b"\x1b[200~hello\x1b[201~",
                    "{mode:?}: {rest:?}"
                );
            }
        }
    }

    #[test]
    fn a_paste_whose_start_bracket_runs_on_after_escape_time_once_a_line_box_ended_is_whole() {
        for mode in DECODING_MODES {
            let (mut h, _rx) = end_line_box_with(mode, b"\x1b[20");
            type_keys(&mut h, b"0");
            pass_escape_time(&mut h);
            type_keys(&mut h, b"~hello\x1b[201~");
            assert_eq!(h.typed(0).concat(), b"\x1b[200~hello\x1b[201~", "{mode:?}");
        }
    }

    /// Under each of [`DECODING_MODES`], client 1 types each of `reads` in
    /// turn into a line box that starts as `sh`: the box is still up, holds
    /// `body`, and nothing reached the pane.
    fn assert_line_box_holds(reads: &[&[u8]], body: &str) {
        for mode in DECODING_MODES {
            let (mut h, _rx) = line_box_under(mode);
            for read in reads {
                type_keys(&mut h, read);
            }
            assert_eq!(
                line_box_body(&h).as_deref(),
                Some(body),
                "{mode:?}: {reads:?}"
            );
            assert!(h.typed(0).is_empty(), "{mode:?}: {reads:?}");
        }
    }

    #[test]
    fn a_character_split_across_reads_reaches_a_line_box_whole() {
        assert_line_box_holds(&[b"\x15caf\xc3", b"\xa9"], "café");
        assert_line_box_holds(&[b"\xf0\x9f", b"\x99\x82"], "sh🙂");
    }

    #[test]
    fn an_escape_sequence_split_across_reads_never_types_into_a_line_box() {
        assert_line_box_holds(&[b"\x1b[", b"A"], "sh");
        assert_line_box_holds(&[b"\x1b", b"[A"], "sh");
        assert_line_box_holds(&[b"\x1b[1;", b"5C"], "sh");
        assert_line_box_holds(&[b"\x1bO", b"P"], "sh");
    }

    #[test]
    fn a_paste_split_after_its_escape_is_swallowed_by_a_line_box() {
        assert_line_box_holds(&[b"\x1b", b"[200~hello\x1b[201~"], "sh");
        assert_line_box_holds(&[b"x\x1b[2", b"00~hello\x1b[201~"], "shx");
    }

    #[test]
    fn a_lone_escape_cancels_a_line_box_after_escape_time() {
        for mode in DECODING_MODES {
            let (mut h, _rx) = line_box_under(mode);
            type_keys(&mut h, b"\x1b");
            assert_eq!(line_box_body(&h).as_deref(), Some("sh"), "{mode:?}");
            pass_escape_time(&mut h);
            assert_eq!(line_box_body(&h), None, "{mode:?}");
            type_keys(&mut h, b"x");
            assert_eq!(h.typed(0).concat(), b"x", "{mode:?}");
        }
    }

    #[test]
    fn a_prefix_typed_under_a_message_of_its_read_counts_for_no_later_read() {
        let (mut h, _rx) = harness_with_lasting_message(|o| o.mouse = true);
        h.input(1, b"\x02;\x02");
        assert!(
            has_message(&h),
            "the chord failed, and the prefix came later"
        );
        h.input(1, b"\x1b[<35;5;5M");
        assert!(has_message(&h), "a motion report is no key");
        h.input(1, b"d");
        assert!(!has_message(&h));
    }

    #[test]
    fn display_message_replaces_the_one_showing_and_needs_a_known_client() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let show = |client: u64, text: &str| Command::DisplayMessage {
            client: ClientId(client),
            text: text.into(),
        };
        h.run(human(1), show(1, "first")).unwrap();
        h.run(human(1), show(1, "second")).unwrap();
        let shown = h.state.clients[&ClientId(1)].message.clone();
        assert_eq!(shown.map(|m| m.text()).as_deref(), Some("second"));
        let err = h.run(human(1), show(7, "x")).unwrap_err();
        assert_eq!(err.to_string(), "can't find client: client 7");
    }

    /// Shows `text` on client 1's message row.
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
            o.message.display_time = 0;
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
        h.state.act_on_due_keys();
        assert_eq!(h.typed(0), [read.to_vec()]);
        assert!(!has_message(&h));
    }

    /// Options for a lasting message, with `M-h` bound at the root so that an
    /// Escape typed without the prefix is held for `escape-time`.
    const ROOT_BOUND: &str =
        "[options.message]\ndisplay-time = 0\n[root-bindings]\n\"M-h\" = \"select-pane -L\"";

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
        let options = "[options.message]\ndisplay-time = 0\n";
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
        assert_eq!(cells(&h), "a long message".len());
        h.state
            .resize_client(ClientId(1), Size::new(5, 24))
            .unwrap();
        assert_eq!(cells(&h), 5);
    }

    /// The box on client 1's screen.
    fn shown(h: &Harness) -> Option<&Shown> {
        h.state.clients[&ClientId(1)].floats.shown()
    }

    fn windows(h: &Harness) -> usize {
        h.state.sessions[&SessionId(0)].windows.len()
    }

    /// Presses each of `reads` in turn, and asserts that the box on client
    /// 1's screen stays up and that nothing reached `%0`.
    fn assert_swallowed(h: &mut Harness, reads: &[&[u8]]) {
        for read in reads {
            h.input(1, read);
            assert!(shown(h).is_some(), "{read:?}");
        }
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
    }

    /// Presses `read`, and asserts that it closed the box on client 1's
    /// screen and did not reach `%0`.
    fn assert_closes(h: &mut Harness, read: &[u8]) {
        h.input(1, read);
        assert!(shown(h).is_none(), "{read:?}");
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
    }

    /// Client 1 viewing session `a`, with a box answered by `keys` on its
    /// screen.
    fn boxed(keys: &[Key]) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing(INPUT_BACKLOG);
        h.state.open_float(ClientId(1), float("q", keys, None));
        assert!(shown(&h).is_some());
        (h, rx)
    }

    #[test]
    fn a_showing_box_swallows_the_key_that_closes_it() {
        let (mut h, _rx) = boxed(&[]);
        assert_closes(&mut h, b"x");
        h.input(1, b"y");
        assert_eq!(h.typed(0), [b"y".to_vec()]);

        h.state.open_float(ClientId(1), float("q", &[], None));
        h.input(1, b"\x02c");
        assert!(shown(&h).is_none());
        assert_eq!(windows(&h), 1, "the key after the prefix only closed it");
    }

    #[test]
    fn an_asking_box_keeps_every_other_key_from_the_pane() {
        let (mut h, _rx) = boxed(&[Y, N]);
        h.clock.advance(ANSWER_GUARD);
        assert_swallowed(&mut h, &[b"a", b"\x02c", b"\x1b[A"]);
        assert_eq!(windows(&h), 1);
        assert_closes(&mut h, b"n");
    }

    /// Asserts that the box `ok?` is on client 1's screen, unanswered, and
    /// that nothing reached `%0`.
    fn assert_still_asked(h: &Harness) {
        let body = shown(h).map(|shown| shown.float.content.body.clone());
        assert_eq!(body.as_deref(), Some("ok?"));
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn a_box_uncovered_by_a_read_is_never_answered_by_the_rest_of_it_however_long_it_takes() {
        let (mut h, _rx) = boxed(&[]);
        h.state.open_float(ClientId(1), float("ok?", &[Y], None));
        h.clock.step_each_read(ANSWER_GUARD);
        h.input(1, b"xy");
        assert_still_asked(&h);
    }

    #[test]
    fn a_held_escape_of_the_read_that_uncovered_a_box_never_answers_it_once_given_up_on() {
        let escape_time = ANSWER_GUARD + Duration::from_millis(100);
        let millis = u32::try_from(escape_time.as_millis()).unwrap();
        let by_deadline = |h: &mut Harness| h.state.act_on_due_keys();
        let by_next_read = |h: &mut Harness| h.input(1, b"z");
        for give_up in [&by_deadline as &dyn Fn(&mut Harness), &by_next_read] {
            let (mut h, _rx) = Harness::viewing_with_options(|o| o.escape_time = millis);
            h.state.open_float(ClientId(1), float("q", &[], None));
            h.state
                .open_float(ClientId(1), float("ok?", &[ESCAPE], None));
            h.input(1, b"x\x1b");
            h.clock.advance(escape_time);
            give_up(&mut h);
            assert_still_asked(&h);
        }
    }

    #[test]
    fn a_key_inside_the_guard_is_swallowed_not_queued() {
        let (mut h, _rx) = boxed(&[Y]);
        assert_swallowed(&mut h, &[b"y"]);
        h.clock.advance(ANSWER_GUARD);
        assert_swallowed(&mut h, &[b"a"]);
        assert_closes(&mut h, b"y");
    }

    #[test]
    fn a_paste_or_a_burst_never_answers() {
        let (mut h, _rx) = boxed(&[Y]);
        h.clock.advance(ANSWER_GUARD);
        assert_swallowed(&mut h, &[b"\x1b[200~y\x1b[201~", b"yy"]);
    }

    #[test]
    fn typed_text_never_answers_a_box_that_asks_however_it_starts() {
        for mode in DECODING_MODES {
            for read in [
                &b"yes\r"[..],
                b"yy",
                b"\x1by",
                b"y\x1b",
                b"y\x1b[20",
                b"y\x1bO",
                b"y\xc3",
            ] {
                let (mut h, _rx) = viewing_under(mode);
                h.state.open_float(ClientId(1), float("q", &[Y], None));
                h.clock.advance(ANSWER_GUARD);
                assert_swallowed(&mut h, &[read]);
                pass_escape_time(&mut h);
                assert!(shown(&h).is_some(), "{mode:?}: {read:?}");
                assert_closes(&mut h, b"y");
            }
        }
    }

    #[test]
    fn a_meta_key_split_after_its_escape_does_not_answer_a_box() {
        let (mut h, _rx) = boxed(&[Y]);
        h.clock.advance(ANSWER_GUARD);
        assert_swallowed(&mut h, &[b"\x1b", b"y"]);
    }

    #[test]
    fn the_prefix_alone_leaves_a_showing_box_up() {
        let (mut h, _rx) = boxed(&[]);
        assert_swallowed(&mut h, &[b"\x02"]);
        assert_closes(&mut h, b"c");
        assert_eq!(windows(&h), 1);
    }

    #[test]
    fn a_burst_is_judged_key_by_key() {
        let (mut h, _rx) = boxed(&[Y]);
        h.clock.advance(ANSWER_GUARD);
        h.input(1, b"y\x02c");
        assert!(shown(&h).is_none());
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
        assert_eq!(windows(&h), 2, "the chord after the answer ran");
    }

    #[test]
    fn a_prefix_after_the_answer_outlives_the_box_when_its_key_comes_later() {
        let (mut h, _rx) = boxed(&[Y]);
        h.clock.advance(ANSWER_GUARD);
        h.input(1, b"y\x02");
        assert!(shown(&h).is_none(), "y answered");
        h.input(1, b"c");
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
        assert_eq!(windows(&h), 2, "the prefix came after the answer");
    }

    #[test]
    fn a_prefix_typed_into_an_asking_box_goes_with_it_when_it_times_out() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let lasts = Duration::from_secs(1);
        h.state
            .open_float(ClientId(1), float("q", &[Y], Some(lasts)));
        h.clock.advance(ANSWER_GUARD);
        assert_swallowed(&mut h, &[b"a\x02"]);
        h.clock.advance(lasts);
        h.state.on_deadline();
        assert!(shown(&h).is_none(), "the box timed out");
        h.input(1, b"c");
        assert_eq!(h.typed(0), [b"c".to_vec()]);
        assert_eq!(windows(&h), 1, "the prefix went with the box");
    }

    #[test]
    fn a_message_too_long_for_the_row_opens_a_box() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let long = "w".repeat(81);
        show_message(&mut h, &long);
        assert!(!has_message(&h));
        let s = shown(&h).expect("a box shows the message");
        let content = &s.float.content;
        assert_eq!(content.body, long);
        assert_eq!(content.title, MESSAGE_TITLE);
        assert_eq!(content.footer.as_deref(), Some(MESSAGE_FOOTER));
        assert_eq!(s.float.lasts, h.state.config.message.lasts);
        assert_eq!(s.due, Some(s.since + Duration::from_millis(750)));
        assert_eq!(s.float.opener, Opener::Message);
        assert!(!s.float.asks());

        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        show_message(&mut h, &"w".repeat(80));
        assert!(has_message(&h));
        assert!(shown(&h).is_none());

        let (mut h, _rx) = harness_with_lasting_message(|_| {});
        show_message(&mut h, &long);
        assert!(!has_message(&h), "the box takes the row's message down");
        assert_eq!(shown(&h).map(|s| s.due), Some(None));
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
