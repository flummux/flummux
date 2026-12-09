//! What one decoding pass of a client's input comes to.

use std::time::Instant;

use crate::bindings::{KeyTable, TableId};
use crate::keys::{InputAction, Key, MouseEvent};

/// Decoded output of one `feed`, with adjacent forwarded bytes, and adjacent
/// pasted bytes, coalesced.
#[derive(Debug)]
pub(super) struct Output<'a> {
    /// The key table the keys are judged by.
    pub(super) keys: &'a KeyTable,
    /// When the input arrived.
    pub(super) now: Instant,
    /// Whether every byte is decoded into keys, rather than only the prefix
    /// bytes looked for.
    pub(super) decodes_all: bool,
    actions: Vec<InputAction>,
    /// Bytes for the pane, not yet an action.
    pub(super) forward: Vec<u8>,
    /// Bytes of a paste, held only while `forward` is empty, so that
    /// flushing one after the other keeps the input's order.
    pub(super) paste: Vec<u8>,
    /// Whether `paste` holds the paste's start bracket.
    starts: bool,
    /// Whether `actions` holds anything typed, recorded as each is added so
    /// that asking costs nothing however many reports came before.
    typed_actions: bool,
    /// Whether a key was decoded whose binding can switch the key table, so
    /// that what follows it must be decoded after it has run.
    stop: bool,
}

impl<'a> Output<'a> {
    pub(super) fn new(keys: &'a KeyTable, now: Instant) -> Self {
        Output {
            keys,
            now,
            decodes_all: keys.decodes_all(),
            actions: Vec::new(),
            forward: Vec::new(),
            paste: Vec::new(),
            starts: false,
            typed_actions: false,
            stop: false,
        }
    }

    /// Starts a paste with `bracket`, the bytes of its start bracket the
    /// pane has not had, after the bytes forwarded so far.
    pub(super) fn start_paste(&mut self, bracket: Vec<u8>) {
        self.flush();
        self.paste = bracket;
        self.starts = true;
    }

    pub(super) fn key(&mut self, key: Key, table: TableId) {
        self.flush();
        self.typed_actions = true;
        self.stop |= self.keys.changes_table(table, &key);
        self.actions.push(InputAction::Key { key, table });
    }

    /// Whether a key was decoded that can switch the key table.
    pub(super) fn stopped(&self) -> bool {
        self.stop
    }

    pub(super) fn mouse(&mut self, event: MouseEvent) {
        self.flush();
        self.actions.push(InputAction::Mouse(event));
    }

    pub(super) fn focus(&mut self, gained: bool) {
        self.flush();
        self.actions.push(InputAction::Focus(gained));
    }

    /// Whether anything typed was decoded so far: anything but a mouse or
    /// focus report.
    pub(super) fn typed(&self) -> bool {
        !self.forward.is_empty() || !self.paste.is_empty() || self.typed_actions
    }

    pub(super) fn flush(&mut self) {
        if !self.forward.is_empty() || !self.paste.is_empty() {
            self.typed_actions = true;
        }
        if !self.forward.is_empty() {
            self.actions
                .push(InputAction::Forward(std::mem::take(&mut self.forward)));
        }
        if !self.paste.is_empty() {
            self.actions.push(InputAction::Paste {
                bytes: std::mem::take(&mut self.paste),
                starts: std::mem::take(&mut self.starts),
            });
        }
    }

    pub(super) fn finish(mut self) -> Vec<InputAction> {
        self.flush();
        self.actions
    }
}

#[cfg(test)]
mod tests;
