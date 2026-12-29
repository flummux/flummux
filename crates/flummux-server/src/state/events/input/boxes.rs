//! What the boxes on a client's screen take of its input before anything else
//! sees it.

use std::time::Instant;

use flummux_protocol::TermModes;

use crate::floating::{Ending, ReadSoFar, Take};
use crate::keys::{BoxKind, InputAction, Taker};
use crate::model::ClientId;
use crate::state::State;
use crate::state::tree::BoxTake;

impl State {
    /// What the boxes on `client`'s screen, if any, do with `action`, one of
    /// the actions of `read`. A paste is judged first, by what took the keys
    /// when it began, as [`State::paste_swallowed`] says, and one that a
    /// question took may go into it. A mouse event is for the box that takes
    /// the mouse where it is, as [`State::mouse_in_box`] says. A key that
    /// [`Taker::Nobody`] takes goes no further. The rest
    /// is for the box that takes the client's keys: a tree, as
    /// [`State::tree_takes`] says, or any other, as [`State::float_takes`]
    /// says.
    pub(super) fn box_takes(
        &mut self,
        client: ClientId,
        action: &InputAction,
        read: ReadSoFar,
    ) -> BoxTake {
        if let InputAction::Paste { bytes, starts } = action {
            if !self.paste_swallowed(client, *starts, read.at) {
                return BoxTake::Pass;
            }
            self.paste_into_question(client, bytes, *starts, read.at);
            return BoxTake::Taken;
        }
        if let InputAction::Mouse(event) = action {
            return if self.mouse_in_box(client, *event, read.at) {
                BoxTake::Taken
            } else {
                BoxTake::Pass
            };
        }
        if self.taker(client, read.at) == Taker::Nobody && action.is_typed() {
            return BoxTake::Taken;
        }
        if self.tree_has_keys(client, read.at) {
            return self.tree_takes(client, action, read);
        }
        if self.float_takes(client, action, read) {
            BoxTake::Taken
        } else {
            BoxTake::Pass
        }
    }

    /// Whether a tree takes a key `client` typed `at`, as [`State::taker`]
    /// says.
    fn tree_has_keys(&self, client: ClientId, at: Instant) -> bool {
        matches!(
            self.taker(client, at),
            Taker::Box {
                kind: BoxKind::Unprefixed,
                ..
            }
        )
    }

    /// Whether the topmost box on `client`'s screen that takes keys took
    /// `action`, ending the box if it should. A tree is for
    /// [`State::tree_takes`]. A key of a `read` that held a paste never
    /// answers or closes a box, which swallows it: pasted text can hold its
    /// own end and start brackets around a `y`. Typed bytes that the read
    /// follows with part of a key do not answer one either: they were not
    /// typed alone. A key that ends a box does nothing else; the keys after
    /// it act on what is there then, a prefix the decoder holds after it
    /// among them, and on the states of the agents then: the one it answered
    /// may wait no longer.
    fn float_takes(&mut self, client: ClientId, action: &InputAction, read: ReadSoFar) -> bool {
        let modes = self
            .focus(client)
            .and_then(|focus| self.pane_modes(focus.pane))
            .unwrap_or_default();
        let typed = self.type_into_float(client, action, modes, read);
        let Some(take) = typed.or_else(|| self.judge_float(client, action, modes, read)) else {
            return false;
        };
        match take {
            Take::Pass => false,
            Take::Swallow => true,
            Take::End(ending) => {
                self.end_shown_float(client, ending);
                self.hand_on(client, read.at);
                self.settle_agent_states();
                true
            }
        }
    }

    /// Hands what `client`'s decoder holds, typed `at`, which came after the
    /// key that just ended a box, to what takes the keys now, as
    /// [`PrefixDecoder::hand_on`](crate::keys::PrefixDecoder::hand_on) does.
    fn hand_on(&mut self, client: ClientId, at: Instant) {
        let taker = self.taker(client, at);
        if let Some(entry) = self.clients.get_mut(&client) {
            entry.keys.hand_on(taker);
        }
    }

    /// What the topmost box on `client`'s screen that takes keys does with
    /// `action`, for a box that is not typed into. `None` when there is none.
    /// A key of `read` is judged typed when `read` arrived, however long the
    /// keys before it took, so a box that a key of the read uncovered is
    /// never answered by the rest of it. A key in a read that held a paste is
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
        let shown = entry.boxes.top_taking_keys()?;
        let runs_on = matches!(action, InputAction::Forward(_)) && entry.keys.is_inside_key();
        Some(match shown.takes(action, modes, read.at) {
            Take::Pass => Take::Pass,
            _ if read.pasted => Take::Swallow,
            Take::End(Ending::Answered(_)) if runs_on => Take::Swallow,
            take => take,
        })
    }

    /// Gives `action` of `read` to the topmost box on `client`'s screen that
    /// takes keys if it is a question, or types it there if the box takes a
    /// line of text and the read held no paste, and has the client redrawn
    /// when the box swallowed it. `None` when it is neither, or there is none.
    fn type_into_float(
        &mut self,
        client: ClientId,
        action: &InputAction,
        modes: TermModes,
        read: ReadSoFar,
    ) -> Option<Take> {
        let now = self.now();
        let (boxes, screen, position) = self.boxes_and_place(client)?;
        let top = boxes.top_taking_keys_mut()?;
        let take = match top.press_question(action, read, now, screen, position) {
            Some(take) => take,
            None if read.pasted => return None,
            None => boxes.type_into(action, modes, screen, position)?,
        };
        if take == Take::Swallow {
            self.redraw_client(client);
        }
        Some(take)
    }

    /// Whether bytes of `client`'s paste, typed `at`, are swallowed: all of a
    /// paste that began, at the bytes that hold its start bracket (`starts`),
    /// while a box that takes keys or the pane numbers were on the client's
    /// screen, even once they have gone, or while [`Taker::Nobody`] took the
    /// keys; none of one that began otherwise, even once they are up. A
    /// question may take it as text ([`State::paste_into_question`]). It never
    /// answers a box nor closes one, and one that begins at the numbers takes
    /// them down.
    fn paste_swallowed(&mut self, client: ClientId, starts: bool, at: Instant) -> bool {
        if starts {
            let taker = self.taker(client, at);
            if let Taker::Numbers { .. } = taker {
                self.close_picker(client);
            }
            if let Some(entry) = self.clients.get_mut(&client) {
                entry.paste_taker = taker;
            }
        }
        self.clients
            .get(&client)
            .is_some_and(|entry| entry.paste_taker.covers_pane())
    }

    /// Gives `bytes` of `client`'s paste, typed at `at`, to the question on
    /// its screen that had the keys when the paste began, if one had, and has
    /// the client redrawn. `starts` is as for [`State::paste_swallowed`],
    /// which judges the paste first.
    fn paste_into_question(&mut self, client: ClientId, bytes: &[u8], starts: bool, at: Instant) {
        let taker = self.clients.get(&client).map(|entry| entry.paste_taker);
        if let Some(Taker::Box {
            nth,
            kind: BoxKind::Every,
        }) = taker
            && let Some((boxes, screen, position)) = self.boxes_and_place(client)
        {
            if let Some(up) = boxes.nth_mut(nth) {
                up.paste_into_question((bytes, starts), at, screen, position);
            }
            self.redraw_client(client);
        }
    }
}
