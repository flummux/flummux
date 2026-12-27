//! A client's input, from the bytes of a read to what they do, one action at
//! a time and in this order:
//!
//! 1. [`State::client_input`] is given the read, and [`State::run_read`] goes
//!    through it.
//! 2. [`State::decode_step`] decodes the next action under what takes the
//!    client's keys at that moment, which [`State::taker`] alone decides, and
//!    takes down the messages a key takes down.
//! 3. `boxes` offers it to the boxes on the client's screen. A prompt swallows
//!    every key but its answer. Any key, or the key after the prefix, closes a
//!    warning's box; a message's box takes none of them.
//! 4. `action` does what is left: the pane numbers take it, a bound key runs
//!    its command ([`State::command_for_binding`]), or it is typed into the
//!    pane.
//! 5. `failures` picks which failure of the whole read is shown.
//!
//! A reload resets the decoders. The keys one gives back are decoded already,
//! so [`State::act_on`] takes them from there.

use std::time::Instant;

use self::failures::Failures;
use crate::command::CommandError;
use crate::floating::ReadSoFar;
use crate::keys::{Activity, BoxKind, Decoded, InputAction, Taker, Under};
use crate::model::{ClientId, Life};
use crate::state::State;
use crate::state::tree::BoxTake;

mod action;
mod boxes;
mod failures;

/// Whether `actions` hold a pasted part of a read.
fn holds_paste_action(actions: &[InputAction]) -> bool {
    actions
        .iter()
        .any(|action| matches!(action, InputAction::Paste { .. }))
}

/// Whether `taker` is a warning's box.
fn is_warning(taker: Taker) -> bool {
    matches!(
        taker,
        Taker::Box {
            kind: BoxKind::AnyCloses,
            ..
        }
    )
}

impl State {
    /// Runs one read of `client`'s input, as [`State::run_read`] does,
    /// logging what failed. Under `window-size = "latest"` its session is
    /// fitted to it only once the whole read has been acted on: a click is
    /// placed in the layout the client was shown, not in one refitted to it.
    pub(crate) fn client_input(&mut self, client: ClientId, bytes: &[u8]) {
        if let Err(err) = self.run_read(client, bytes) {
            tracing::debug!(%client, "key press failed: {err}");
        }
        self.fit_to_latest(client);
    }

    /// Decodes one action of `client`'s read of `bytes`, acts on it, then
    /// decodes the next, so that whatever a key changes (a key table, the
    /// focus, copy mode, a box or the pane numbers coming or going) holds
    /// for every key after it, wherever the client's reads happen to split.
    /// The whole read arrived at one moment, however long its commands take,
    /// and a key the decoder held from an earlier read, given up on at its
    /// deadline, was typed when that read arrived.
    ///
    /// A read that held a paste, or began inside one, never lets a key in it
    /// answer or close a box. The keys after one that ends a box act on
    /// whatever is there then: the pane, a chord, or the box or the pane
    /// numbers that came up.
    ///
    /// # Errors
    ///
    /// The one failure of the read that [`State::show_failures`] picks, for
    /// the caller to log, never to send back.
    pub(in crate::state) fn run_read(
        &mut self,
        client: ClientId,
        bytes: &[u8],
    ) -> Result<(), CommandError> {
        let mut read = ReadSoFar::new(self.read_holds_paste(client, bytes), self.now());
        let mut failures = Failures::default();
        let mut typed_before = false;
        let mut rest = bytes;
        loop {
            let step = self.decode_step(client, rest, &mut read);
            read.pasted |= holds_paste_action(&step.actions);
            let typed = ReadSoFar {
                at: step.typed_at,
                alone: step.done && !typed_before,
                ..read
            };
            typed_before |= step.actions.iter().any(InputAction::is_typed);
            self.act_on_read(client, step.actions, typed, &mut failures);
            if step.done {
                break;
            }
            rest = rest.get(step.used..).unwrap_or_default();
        }
        self.show_failures(client, failures)
    }

    /// Acts on `actions`, which a reset of `client`'s decoder gave back, as
    /// one read that arrived now, with nothing left to decode. As the decoder
    /// has started over, the actions alone say whether the client was used,
    /// and no question's pause starts again. The caller fits the session to
    /// the client afterwards, as [`State::client_input`] does.
    ///
    /// # Errors
    ///
    /// As [`State::run_read`].
    pub(in crate::state) fn act_on(
        &mut self,
        client: ClientId,
        actions: Vec<InputAction>,
    ) -> Result<(), CommandError> {
        let mut read = ReadSoFar::new(holds_paste_action(&actions), self.now());
        let taker = self.taker(client, read.at);
        let activity = Activity {
            prefix_pressed: false,
            used: actions.iter().any(InputAction::is_use),
        };
        self.note_decoded(client, taker, &actions, activity, &mut read);
        let mut failures = Failures::default();
        self.act_on_read(client, actions, read, &mut failures);
        self.show_failures(client, failures)
    }

    /// Acts on what `client`'s input decoded to, in order, so bytes typed
    /// after a detach go nowhere. `read` says whether the read they came
    /// from held a paste, whatever part of it `actions` are, and when it
    /// arrived, which is when each of them was typed (see
    /// [`ReadSoFar::at`]). The failures of the actions are added to
    /// `failures`, which the caller shows with [`State::show_failures`] once
    /// the whole read has been acted on.
    fn act_on_read(
        &mut self,
        client: ClientId,
        actions: Vec<InputAction>,
        read: ReadSoFar,
        failures: &mut Failures,
    ) {
        for action in actions {
            let Some(focus) = self.focus(client) else {
                continue;
            };
            let result = match self.box_takes(client, &action, read) {
                BoxTake::Taken => continue,
                BoxTake::Chose(choice) => Some((true, self.run_choice(client, &choice))),
                BoxTake::Pass => self.run_action(client, focus, action, read.at),
            };
            // A failure must not stop later actions, such as a detach, so
            // the one to report is kept until every action has run.
            if let Some((is_key, Err(err))) = result {
                failures.note(client, err, is_key);
            }
        }
    }

    /// Shows one failure of a read on `client`'s screen: the last bound
    /// key's failure, else a busy pane's refusal of typing. Returns that
    /// failure, else the last other failure to forward typing (a pane that
    /// is gone), for the caller to log, never to send back.
    fn show_failures(&mut self, client: ClientId, failures: Failures) -> Result<(), CommandError> {
        let (shown, lost) = failures.settle(client);
        if let Some(err) = shown {
            self.show_failed_key(client, &err);
            return Err(err);
        }
        lost.map_or(Ok(()), Err)
    }

    /// Whether a read of `bytes` from `client` holds a bracketed paste: the
    /// client is inside one or the read holds a start bracket.
    fn read_holds_paste(&self, client: ClientId, bytes: &[u8]) -> bool {
        self.clients
            .get(&client)
            .is_some_and(|entry| entry.keys.holds_paste(bytes))
    }

    /// Decodes the next action of `bytes`, the rest of `client`'s `read`, as
    /// [`PrefixDecoder::decode_next`](crate::keys::PrefixDecoder::decode_next)
    /// does; the caller acts on it, then decodes the next. The base table
    /// and what is on the client's screen are those of this moment, so each
    /// action is decoded under what the one before it left.
    ///
    /// What the step says of the client is noted as [`State::note_decoded`]
    /// does. Whatever it shows to be typed, an action or not, restarts the
    /// pause of a question that has the keys or just had them, as
    /// [`Boxes::note_typed`] says. An unknown client gets no actions and its
    /// read is done.
    fn decode_step(&mut self, client: ClientId, bytes: &[u8], read: &mut ReadSoFar) -> Decoded {
        let now = read.at;
        self.drop_stale_picker(client);
        let base = self.base_table(client, now);
        let taker = self.taker(client, now);
        let Some(entry) = self.clients.get_mut(&client) else {
            return Decoded {
                actions: Vec::new(),
                used: bytes.len(),
                typed_at: now,
                typed: Vec::new(),
                activity: Activity::default(),
                done: true,
            };
        };
        let under = Under { base, taker };
        let step = entry.keys.decode_next(bytes, now, &self.config.keys, under);
        entry.boxes.note_typed(&step.typed);
        self.note_decoded(client, taker, &step.actions, step.activity, read);
        step
    }

    /// Notes what a part of `client`'s `read` came to, before any of it is
    /// acted on: `actions`, decoded while `taker` took the keys, and
    /// `activity`.
    ///
    /// The client is marked the one used most recently if it was used, but its
    /// session is not fitted to it here: that waits until the whole read has
    /// been acted on. The session is marked used as [`State::note_input`]
    /// says. The first part of `read` that types something no warning's box
    /// takes, as [`State::typed_past_warnings`] says, takes down what
    /// [`State::clear_message`] does; no later one does, so a message the read
    /// itself shows stays.
    fn note_decoded(
        &mut self,
        client: ClientId,
        taker: Taker,
        actions: &[InputAction],
        activity: Activity,
        read: &mut ReadSoFar,
    ) {
        self.note_input(client, taker, activity.used, actions);
        let typed = self.typed_past_warnings(client, actions, activity.prefix_pressed, read.at);
        if typed && !read.message_cleared {
            read.message_cleared = true;
            self.clear_message(client);
        }
    }

    /// What takes a key `client` typed `at`: the topmost box on its screen
    /// that takes keys, else the pane numbers, else its focused pane, which
    /// that key closes if the pane is dead and was kept until one is typed.
    /// Just after a question went by itself, nothing does rather than a tree
    /// or what is under the boxes, as [`Boxes::hushes`] says.
    /// Everything that asks who gets a key, a chord or a new paste asks this.
    /// `at` is when the read that held it arrived, however long the keys
    /// before it took, so that one read never outlasts a pause.
    pub(crate) fn taker(&self, client: ClientId, at: Instant) -> Taker {
        let entry = self.clients.get(&client);
        if entry.is_some_and(|entry| entry.boxes.hushes(at)) {
            return Taker::Nobody;
        }
        self.taker_but_for_the_pause(client)
    }

    /// What [`State::taker`] says when no question just went by itself.
    pub(in crate::state) fn taker_but_for_the_pause(&self, client: ClientId) -> Taker {
        let entry = self.clients.get(&client);
        if let Some(taker) = entry.and_then(|entry| entry.boxes.taker()) {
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

    /// Whether `client` typed something `at` that no warning's box takes in
    /// the input that decoded to `actions`, none of them acted on yet: the
    /// prefix (`prefix_pressed`), or an action that is a key, the bytes of one
    /// or a paste. Host focus reports and mouse events are not typed. What a
    /// warning's box takes does nothing but close it, so it takes no message
    /// down.
    fn typed_past_warnings(
        &self,
        client: ClientId,
        actions: &[InputAction],
        prefix_pressed: bool,
        at: Instant,
    ) -> bool {
        let typed = actions.iter().any(|action| match action {
            InputAction::Mouse(_) | InputAction::Focus(_) => false,
            InputAction::Key { .. }
            | InputAction::Forward(_)
            | InputAction::Paste { starts: true, .. } => !self.warning_is_next(client, at),
            InputAction::Paste { starts: false, .. } => !self
                .clients
                .get(&client)
                .is_some_and(|entry| is_warning(entry.paste_taker)),
        });
        typed || (prefix_pressed && !self.warning_is_next(client, at))
    }

    /// Whether a warning's box takes a key `client` typed `at`, a chord's
    /// included.
    fn warning_is_next(&self, client: ClientId, at: Instant) -> bool {
        is_warning(self.taker(client, at))
    }

    /// Decodes all of `bytes` as `client`'s input, one
    /// [`State::decode_step`] after another, as if each key ran and changed
    /// nothing but the repeat window it opens.
    #[cfg(test)]
    pub(in crate::state) fn feed_keys(
        &mut self,
        client: ClientId,
        bytes: &[u8],
    ) -> Vec<InputAction> {
        let now = self.now();
        let mut read = ReadSoFar::new(false, now);
        let mut actions = Vec::new();
        let mut used = 0;
        loop {
            let step = self.decode_step(client, &bytes[used..], &mut read);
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
}

#[cfg(test)]
mod hush_tests;
#[cfg(test)]
mod question_tests;
#[cfg(test)]
mod read_tests;

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_config::{MessageType, Options};
    use flummux_protocol::Size;

    use super::*;
    use crate::command::MessageOverrides;
    use crate::floating::tests::{ESCAPE, N, Y, float, line_box};
    use crate::floating::{ANSWER_GUARD, Shown};
    use crate::keys::Key;
    use crate::model::SessionId;
    use crate::outbox::OutboxReceiver;
    use crate::state::harness::{Command, Harness, INPUT_BACKLOG, human};
    use crate::testing::config_from;

    /// Opens a box taking a line of text, which starts as `prefill`, on
    /// client 1.
    fn open_line_box(h: &mut Harness, prefill: &str) {
        h.state.open_float(ClientId(1), line_box(prefill));
    }

    /// Client 1 viewing a session with root `F6` bound to `command`, where a
    /// message lasts until a key.
    fn f6_runs(command: &str) -> (Harness, OutboxReceiver) {
        let config = config_from(&format!(
            "[options.message]\ndisplay-time = 0\n[root-bindings]\nF6 = \"{command}\"\n"
        ));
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
            assert_eq!(h.shown(1).as_deref(), Some(failure));
            assert_eq!(h.typed(0), [b"x".to_vec()], "the key after it still acts");
            h.input(1, b"y");
            assert_eq!(h.shown(1), None, "a key of the next read clears it");
        }
    }

    #[test]
    fn a_key_takes_down_the_message_shown_before_its_read_but_not_one_of_the_read() {
        let (mut h, _rx) = f6_runs("display-message new");
        h.show_message(1, "old");
        h.input(1, b"a\x1b[17~b");
        assert_eq!(h.shown(1).as_deref(), Some("new"));
    }

    #[test]
    fn the_last_failure_of_a_read_is_the_one_shown() {
        let (mut h, _rx) = f6_runs("send-keys -X cancel");
        h.input(1, b"\x1b[17~\x029");
        assert_eq!(h.shown(1).as_deref(), Some("can't find window: 9"));
    }

    /// Has client 1 type `bytes`, as the event loop acts on them.
    fn type_keys(h: &mut Harness, bytes: &[u8]) {
        h.state.run_read(ClientId(1), bytes).unwrap();
    }

    fn line_box_body(h: &Harness) -> Option<String> {
        let shown = h.state.clients[&ClientId(1)].boxes.shown()?;
        Some(shown.float.content().body.clone())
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
        showing_message(Harness::configured(config_from(config_text), INPUT_BACKLOG))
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
            overrides: MessageOverrides::default(),
        };
        h.run(human(1), show(1, "first")).unwrap();
        h.run(human(1), show(1, "second")).unwrap();
        assert_eq!(h.shown(1).as_deref(), Some("second"));
        let err = h.run(human(1), show(7, "x")).unwrap_err();
        assert_eq!(err.to_string(), "can't find client: client 7");
    }

    /// `h` with client 1 attached to a session, showing the message "hi".
    fn showing_message(mut h: Harness) -> (Harness, OutboxReceiver) {
        let rx = h.client(1, 80, 24);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        h.show_message(1, "hi");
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
        h.shown(1).is_some()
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
        let (mut h, _rx) =
            showing_message(Harness::configured(config_from(config_text), INPUT_BACKLOG));
        h.state.feed_keys(ClientId(1), first);
        h.show_message(1, "hi");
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
        let (mut h, _rx) = Harness::viewing_with_options(|o| {
            o.message.kind = MessageType::Line;
        });
        h.show_message(1, "a long message");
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
        h.state.clients[&ClientId(1)].boxes.shown()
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
        let body = shown(h).map(|shown| shown.float.content().body.clone());
        assert_eq!(body.as_deref(), Some("ok?"));
        assert_eq!(h.typed(0), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn a_box_uncovered_by_a_read_is_never_answered_by_the_rest_of_it_however_long_it_takes() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        open_line_box(&mut h, "sh");
        h.state.open_float(ClientId(1), float("ok?", &[Y], None));
        h.clock.step_each_read(ANSWER_GUARD);
        h.input(1, b"\ry");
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
            open_line_box(&mut h, "sh");
            h.state
                .open_float(ClientId(1), float("ok?", &[ESCAPE], None));
            h.input(1, b"\r\x1b");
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
    fn display_time_zero_keeps_the_message_until_a_key() {
        let (mut h, _rx) = harness_with_lasting_message(|_| {});
        assert_eq!(h.state.next_deadline(), None);
        h.clock.advance(Duration::from_secs(3600));
        h.state.on_deadline();
        assert!(has_message(&h));
        h.state.feed_keys(ClientId(1), b"x");
        assert!(!has_message(&h));
    }
}
