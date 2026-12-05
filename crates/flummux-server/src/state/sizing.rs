//! Fitting sessions to their clients and panes to their layout.

use flummux_protocol::Size;

use super::State;
use crate::model::{Pane, SessionId};

/// What became of a resize offered to a pane.
enum Resize {
    /// The pane, its PTY and its screen have the new size.
    Done,
    /// The pane is gone, so there is nothing to resize.
    Gone,
}

/// Hands `pane` the new `size` and commits it, so the screen and the PTY
/// never disagree. The size travels apart from the pane's input, so it is
/// never held back by input the pane has not read, and sending it never
/// waits.
fn offer_resize(pane: &mut Pane, size: Size) -> Resize {
    if pane.handle.size.send(size).is_err() {
        tracing::debug!(pane = %pane.id, "pane is gone; not resizing");
        return Resize::Gone;
    }
    pane.size = size;
    pane.screen.resize(size);
    if !pane.screen.sync_open() {
        pane.sync_since = None;
    }
    Resize::Done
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
    /// layout gives it. A pane that is gone keeps its old size.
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
                    Resize::Gone => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::harness::{Harness, INPUT_BACKLOG, PaneRequest, human, type_into};
    use super::*;
    use crate::command::Outcome;
    use crate::model::{ClientId, PaneId};

    const SMALL: Size = Size { cols: 30, rows: 5 };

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
    fn a_resize_reaches_a_pane_with_no_room_for_input() {
        let (mut h, _rx) = Harness::viewing_sized(1, Size::new(80, 24));
        h.run(human(1), type_into(0)).unwrap();
        h.resize(1, SMALL).unwrap();
        assert_eq!(h.pane(0).size, SMALL);
        assert_eq!(h.pane(0).screen.size(), SMALL);
        assert_eq!(
            h.requests(0),
            [
                PaneRequest::Write(b"x".to_vec()),
                PaneRequest::Resize(SMALL)
            ]
        );
        assert!(!h.state.is_animating());
    }

    #[test]
    fn a_gone_pane_is_not_resized() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.receivers.lock().unwrap().remove(&PaneId(0));
        h.resize(1, SMALL).unwrap();
        assert_eq!(h.pane(0).size, Size::new(80, 24));
    }
}
