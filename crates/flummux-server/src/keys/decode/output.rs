//! What one decoding step of a client's input comes to.

use std::time::Instant;

use super::Activity;
use crate::bindings::{KeyTable, TableId};
use crate::keys::{InputAction, Key, MouseEvent};

/// Decoded output of one step, with adjacent forwarded bytes, and adjacent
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
    /// What the client did besides the actions.
    pub(super) activity: Activity,
}

impl<'a> Output<'a> {
    pub(super) fn new(keys: &'a KeyTable, now: Instant, decodes_all: bool) -> Self {
        Output {
            keys,
            now,
            decodes_all,
            actions: Vec::new(),
            forward: Vec::new(),
            paste: Vec::new(),
            starts: false,
            activity: Activity::default(),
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
        self.actions.push(InputAction::Key { key, table });
    }

    /// Whether an action was decoded. Bytes still being gathered for the
    /// pane are none yet.
    pub(super) fn acted(&self) -> bool {
        !self.actions.is_empty()
    }

    /// Whether nothing was decoded: no action, and no bytes gathered for
    /// the pane or a paste.
    pub(super) fn is_empty(&self) -> bool {
        self.actions.is_empty() && self.forward.is_empty() && self.paste.is_empty()
    }

    pub(super) fn mouse(&mut self, event: MouseEvent) {
        self.flush();
        self.actions.push(InputAction::Mouse(event));
    }

    pub(super) fn focus(&mut self, gained: bool) {
        self.flush();
        self.actions.push(InputAction::Focus(gained));
    }

    pub(super) fn flush(&mut self) {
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
