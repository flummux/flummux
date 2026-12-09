//! Delivering frames: each session's view, composed and sent to the clients
//! whose screens changed.

use std::collections::HashMap;

use crate::model::{ClientEntry, ClientId, HostModesSent, SessionId};
use crate::outbox::Delivery;
use crate::render::{Look, PaneView, Pulse, View, compose, diff, overlay_float, overlay_message};
use crate::state::State;

impl State {
    /// Removes the clients marked gone during this event. Removal can mark
    /// a client gone again (detaching it while its outbox is closed), so
    /// marks for clients already removed are discarded afterwards rather
    /// than acted on twice. Returns whether any client was removed.
    fn reap_gone(&mut self) -> bool {
        let gone = std::mem::take(&mut self.gone);
        let mut removed = false;
        for id in gone {
            if self.clients.contains_key(&id) {
                self.remove_client(id);
                removed = true;
            }
        }
        let clients = &self.clients;
        self.gone.retain(|id| clients.contains_key(id));
        removed
    }

    /// Fits the panes on show to the sizes commands gave their layouts since
    /// the last render, sends a frame to every attached client whose session
    /// changed or who needs a full redraw, then removes the clients found gone
    /// during this event (closed outboxes, undeliverable `Detached`). Returns
    /// whether any were removed.
    pub(crate) fn render_dirty(&mut self) -> bool {
        let mut removed = false;
        // Removing a client can resize its session, which marks every other
        // viewer as needing a redraw; render again so that the panes are
        // fitted and that redraw is sent without waiting for the next event.
        loop {
            self.render_pass();
            if !self.reap_gone() {
                return removed;
            }
            removed = true;
        }
    }

    /// What `session`'s clients see: its active window's panes, laid out,
    /// or only its active pane when the window is zoomed.
    pub(crate) fn view(&self, session: SessionId) -> Option<View> {
        let window = self.sessions.get(&session)?.active_window()?;
        let mut panes = Vec::new();
        let mut active = 0;
        for (id, rect) in window.visible_rects() {
            let Some(pane) = window.panes.get(&id) else {
                continue;
            };
            if id == window.active {
                active = panes.len();
            }
            let (offset, history) = pane.screen.scroll_position();
            panes.push(PaneView {
                rect,
                snapshot: pane.screen.snapshot(),
                scroll: (offset > 0).then_some((offset, history)),
                border: pane.highlight_age(self.tick).map(|age| Pulse {
                    options: self.config.look.pulse,
                    age,
                }),
            });
        }
        Some(View {
            panes,
            separators: window.visible_separators(),
            active,
        })
    }

    /// Alerts the clients of each session a bell rang in since the last
    /// pass, fits every pane on show to its layout, then sends one round of
    /// frames to every client that needs one, after the host modes of every
    /// client that is owed them or that is attached and whose panes on show
    /// changed whether they want all pointer motion.
    fn render_pass(&mut self) {
        self.deliver_bells();
        self.settle_sizes();
        self.schedule_names();
        let owed: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|&(&id, client)| match client.host_modes {
                HostModesSent::Owed => true,
                HostModesSent::Current { motion } => {
                    client.attached.is_some() && self.wants_host_motion(id) != motion
                }
            })
            .map(|(&id, _)| id)
            .collect();
        for id in owed {
            self.send_host_modes(id);
        }
        self.send_titles();
        let wanted: Vec<(ClientId, SessionId)> = self
            .clients
            .iter()
            .filter_map(|(&id, client)| {
                let session = client.attached?;
                let dirty = self.sessions.get(&session)?.dirty;
                (dirty || client.needs_full).then_some((id, session))
            })
            .collect();
        // One view per session per pass, shared by all its viewers.
        let mut views: HashMap<SessionId, Option<View>> = HashMap::new();
        let look = self.config.look;
        for (id, session) in wanted {
            let view = views.entry(session).or_insert_with(|| self.view(session));
            let (Some(view), Some(client)) = (view.as_ref(), self.clients.get_mut(&id)) else {
                continue;
            };
            if send_frame(id, client, view, &look) == Delivery::Closed {
                self.gone.push(id);
            }
        }
        for session in self.sessions.values_mut() {
            session.dirty = false;
        }
    }
}

/// Composes `view` for `client` and offers it the difference from its
/// last frame.
///
/// A frame the client has not taken yet is replaced rather than queued
/// behind, so a client that falls behind gets the current screen next
/// instead of replaying everything it missed. The replacement is a full
/// frame: the client never saw the frame it would be diffed against.
fn send_frame(id: ClientId, client: &mut ClientEntry, view: &View, look: &Look) -> Delivery {
    let mut grid = compose(client.size, view, look);
    if let Some(message) = &client.message {
        overlay_message(&mut grid.cells, grid.size, &message.cells);
    }
    if let Some(shown) = client.floats.shown() {
        overlay_float(&mut grid, &shown.panel, look);
    }
    let waiting = client.tx.frame_waiting();
    if waiting {
        tracing::trace!(client = %id, "frame not taken yet; replacing it with a full one");
    }
    let prev = if client.needs_full || waiting {
        None
    } else {
        client.last_frame.as_ref()
    };
    let delivery = client.tx.send_frame(diff(prev, &grid));
    if delivery == Delivery::Sent {
        client.last_frame = Some(grid);
        client.needs_full = false;
    } else {
        tracing::debug!(client = %id, "client already disconnected");
    }
    delivery
}

#[cfg(test)]
mod tests {
    use flummux_protocol::Size;

    use crate::command::Axis;
    use crate::model::{PaneId, SessionId};
    use crate::state::harness::{Command, Harness, WindowId, human};

    #[test]
    fn zoomed_view_is_the_active_pane_over_the_whole_window() {
        let (mut h, _rx) =
            Harness::viewing_split(&[(0, Axis::LeftRight, false), (0, Axis::TopBottom, true)]);
        h.state.pane_output(PaneId(2), b"zoomed");
        let zoom = Command::ZoomPane {
            window: WindowId(0),
        };
        h.run(human(1), zoom).unwrap();
        let view = h.state.view(SessionId(0)).unwrap();
        let [shown] = &view.panes[..] else {
            panic!("a zoomed view shows one pane: {:?}", view.panes.len());
        };
        assert_eq!((shown.rect.col, shown.rect.row), (0, 0));
        assert_eq!(shown.rect.size(), Size::new(80, 24));
        assert_eq!(shown.snapshot.cells[0].ch, 'z');
        assert_eq!((view.separators.len(), view.active), (0, 0));
    }
}
