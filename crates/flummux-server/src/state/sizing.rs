//! Fitting sessions to their clients and panes to their layout.

use flummux_protocol::Size;
use tokio::sync::mpsc::error::TrySendError;

use super::State;
use crate::model::{Pane, SessionId};
use crate::pty::PaneRequest;

/// What became of a resize offered to a pane.
enum Resize {
    /// The pane, its PTY and its screen have the new size.
    Done,
    /// The pane's queue is full; the resize must be retried.
    Deferred,
    /// The pane is gone, so there is nothing to resize.
    Gone,
}

/// Offers `pane` the new `size`, committing it only once the pane has it,
/// so the screen and the PTY never disagree. `try_send` only: the state loop
/// must never wait on a pane.
fn offer_resize(pane: &mut Pane, size: Size) -> Resize {
    match pane.handle.tx.try_send(PaneRequest::Resize(size)) {
        Ok(()) => {
            pane.size = size;
            pane.screen.resize(size);
            if !pane.screen.sync_open() {
                pane.sync_since = None;
            }
            Resize::Done
        }
        Err(TrySendError::Full(_)) => {
            tracing::warn!(pane = %pane.id, "pane queue full; resize deferred");
            Resize::Deferred
        }
        Err(TrySendError::Closed(_)) => {
            tracing::debug!(pane = %pane.id, "pane is gone; not resizing");
            Resize::Gone
        }
    }
}

impl State {
    /// Fits a session to the smallest client attached to it, like tmux, so
    /// every attached terminal can show the whole window. Unchanged when
    /// nobody is attached, so the panes keep their last good size.
    pub(super) fn recompute_size(&mut self, id: SessionId) {
        let size = self
            .clients
            .values()
            .filter(|c| c.attached == Some(id))
            .map(|c| c.size)
            .reduce(Size::min);
        let (Some(size), Some(session)) = (size, self.sessions.get_mut(&id)) else {
            return;
        };
        if session.size != size {
            session.size = size;
            // Every viewer's picture changes, not just the resizing
            // client's, and a diff against the old layout could leave stale
            // cells behind.
            for client in self.clients.values_mut() {
                if client.attached == Some(id) {
                    client.needs_full = true;
                }
            }
        }
        for window in session.windows.values_mut() {
            window.layout.set_size(size);
        }
        self.sync_panes(id);
    }

    /// Resizes every pane of `session` whose size differs from what its
    /// layout gives it. A resize that cannot be queued leaves the pane at
    /// its old size and marks the session for a retry at the next render.
    pub(super) fn sync_panes(&mut self, session: SessionId) {
        let Some(session) = self.sessions.get_mut(&session) else {
            return;
        };
        for window in session.windows.values_mut() {
            for (id, size) in window.pane_sizes() {
                let Some(pane) = window.panes.get_mut(&id).filter(|p| p.size != size) else {
                    continue;
                };
                match offer_resize(pane, size) {
                    Resize::Done => session.dirty = true,
                    Resize::Deferred => session.resize_pending = true,
                    Resize::Gone => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::harness::{Harness, human, type_into};
    use super::*;
    use crate::command::{Axis, Outcome};
    use crate::model::{ClientId, PaneId};
    use flummux_protocol::ServerMessage;
    use tokio::sync::mpsc;

    const SMALL: Size = Size { cols: 30, rows: 5 };

    /// Client 1 (80x24) attached to session `a`, whose one-slot pane queue
    /// is already full when the client shrinks to [`SMALL`].
    fn shrunk_with_a_full_queue() -> (Harness, mpsc::Receiver<ServerMessage>) {
        let (mut h, rx) = Harness::viewing(1);
        h.run(human(1), type_into(0)).unwrap();
        h.resize(1, SMALL).unwrap();
        (h, rx)
    }

    #[test]
    fn session_size_is_min_of_attached_clients() {
        let mut h = Harness::safe();
        let _a = h.client(1, 80, 24);
        let _b = h.client(2, 100, 10);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        h.attach(2, Some("a")).unwrap();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 10))]);
        h.detach(2);
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 24))]);
        assert!(h.state.clients[&ClientId(1)].needs_full);
        assert!(matches!(h.resize(1, SMALL), Ok(Outcome::Resized)));
        assert_eq!(h.requests(0), [PaneRequest::Resize(SMALL)]);
    }

    #[test]
    fn a_size_change_redraws_every_viewer() {
        let mut h = Harness::safe();
        let _a = h.client(1, 80, 24);
        let _b = h.client(2, 80, 24);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        h.attach(2, Some("a")).unwrap();
        h.state.render_dirty();
        assert!(!h.state.clients[&ClientId(1)].needs_full);
        h.resize(2, Size::new(80, 24)).unwrap();
        assert!(!h.state.clients[&ClientId(1)].needs_full);
        h.resize(2, SMALL).unwrap();
        assert!(h.state.clients[&ClientId(1)].needs_full);
        assert!(h.state.sessions[&SessionId(0)].dirty);
    }

    #[test]
    fn resize_is_retried_after_a_full_queue_and_screen_stays_in_step() {
        let (mut h, _rx) = shrunk_with_a_full_queue();
        // Nothing was delivered, so neither the pane nor its screen moved.
        assert_eq!(h.pane(0).size, Size::new(80, 24));
        assert_eq!(h.pane(0).screen.size(), Size::new(80, 24));
        assert_eq!(h.requests(0), [PaneRequest::Write(b"x".to_vec())]);
        // With room in the queue, the same size is sent and committed.
        h.resize(1, SMALL).unwrap();
        assert_eq!(h.pane(0).size, SMALL);
        assert_eq!(h.pane(0).screen.size(), SMALL);
        assert_eq!(h.requests(0), [PaneRequest::Resize(SMALL)]);
    }

    #[test]
    fn deferred_pane_resize_keeps_ticks_coming_until_it_lands() {
        let (mut h, _rx) = shrunk_with_a_full_queue();
        assert!(h.state.is_animating(), "a deferred resize needs ticks");
        assert_eq!(h.requests(0), [PaneRequest::Write(b"x".to_vec())]);
        h.state.tick();
        h.state.render_dirty();
        assert_eq!(h.pane(0).size, SMALL);
        assert!(!h.state.is_animating(), "nothing is left to retry");
    }

    #[test]
    fn deferred_pane_resize_is_retried_on_next_render() {
        let (mut h, _rx) = shrunk_with_a_full_queue();
        assert_eq!(h.pane(0).size, Size::new(80, 24));
        assert_eq!(h.pane(0).screen.size(), Size::new(80, 24));
        assert!(h.resize_pending(0));
        // A render while the queue is still full retries, fails again and
        // must leave the retry pending.
        h.state.render_dirty();
        assert!(h.resize_pending(0));
        assert_eq!(h.pane(0).size, Size::new(80, 24));
        assert_eq!(h.requests(0), [PaneRequest::Write(b"x".to_vec())]);
        h.state.render_dirty();
        assert_eq!(h.requests(0), [PaneRequest::Resize(SMALL)]);
        assert_eq!(h.pane(0).size, SMALL);
        assert!(!h.resize_pending(0));
    }

    #[test]
    fn one_deferred_pane_does_not_hold_back_its_siblings() {
        let (mut h, _rx) = Harness::viewing(1);
        h.split(0, Axis::LeftRight, false);
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(40, 24))]);
        h.run(human(1), type_into(0)).unwrap();
        h.resize(1, Size::new(60, 10)).unwrap();
        // `%0` comes first and is deferred; `%1` must be resized anyway.
        assert_eq!(h.requests(1), [PaneRequest::Resize(Size::new(29, 10))]);
        assert_eq!(h.pane(1).size, Size::new(29, 10));
        assert_eq!(h.pane(1).screen.size(), Size::new(29, 10));
        assert_eq!(h.pane(0).size, Size::new(40, 24));
        assert_eq!(h.requests(0), [PaneRequest::Write(b"x".to_vec())]);
        assert!(h.resize_pending(0));
        h.state.render_dirty();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(30, 10))]);
        assert_eq!(h.pane(0).size, Size::new(30, 10));
        assert!(!h.resize_pending(0));
    }

    #[test]
    fn a_gone_pane_is_not_resized_or_retried() {
        let (mut h, _rx) = Harness::viewing(16);
        h.receivers.lock().unwrap().remove(&PaneId(0));
        h.resize(1, SMALL).unwrap();
        assert_eq!(h.pane(0).size, Size::new(80, 24));
        assert!(!h.resize_pending(0));
    }
}
