//! Delivering frames: each session's view, composed and sent to the clients
//! whose screens changed.

use std::collections::HashMap;

use crate::model::{ClientEntry, ClientId, HostModesSent, Session, SessionId};
use crate::outbox::Delivery;
use crate::render::{
    Look, Numbered, PaneView, Pulse, View, compose_window, diff, fit_window, overlay_float,
    overlay_message, overlay_pane_numbers, window_offset,
};
use crate::settings::PickerOptions;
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
            size: window.layout.size(),
        })
    }

    /// Where `client`'s screen starts in the window it shows, column then
    /// row, as its frames place it ([`window_offset`]): `(0, 0)` unless the
    /// window is larger than the client.
    pub(crate) fn view_offset(&self, client: ClientId) -> (u16, u16) {
        let Some(entry) = self.clients.get(&client) else {
            return (0, 0);
        };
        let window = entry
            .attached
            .and_then(|session| self.sessions.get(&session))
            .and_then(Session::active_window);
        let Some(window) = window else {
            return (0, 0);
        };
        let cursor = window
            .visible_rects()
            .into_iter()
            .find(|(id, _)| *id == window.active)
            .and_then(|(id, rect)| {
                let cursor = window.panes.get(&id)?.screen.cursor();
                Some((
                    rect.col.saturating_add(cursor.col),
                    rect.row.saturating_add(cursor.row),
                ))
            });
        window_offset(entry.size, window.layout.size(), cursor.unwrap_or((0, 0)))
    }

    /// The panes on show in `session`'s active window, only the zoomed pane
    /// when it is zoomed, each with its number.
    pub(crate) fn numbered_view(&self, session: SessionId) -> Vec<Numbered> {
        let Some(window) = self.sessions.get(&session).and_then(Session::active_window) else {
            return Vec::new();
        };
        let numbers = window.numbered_panes(self.config.windows.pane_base_index);
        window
            .visible_rects()
            .into_iter()
            .filter_map(|(id, rect)| {
                let &(number, _) = numbers.iter().find(|(_, pane)| *pane == id)?;
                Some(Numbered {
                    rect,
                    number,
                    active: id == window.active,
                })
            })
            .collect()
    }

    /// The pane numbers `client` shows over `session`: none unless its
    /// numbers are up for the window on show.
    fn numbers_shown(&self, client: ClientId, session: SessionId) -> Vec<Numbered> {
        let picker = self.clients.get(&client).and_then(|entry| entry.picker);
        let on_show = self.sessions.get(&session).map(|session| session.active);
        match picker {
            Some(picker) if Some(picker.window) == on_show => self.numbered_view(session),
            _ => Vec::new(),
        }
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
        let (look, picker) = (self.config.look, self.config.picker);
        for (id, session) in wanted {
            let numbers = self.numbers_shown(id, session);
            let view = views.entry(session).or_insert_with(|| self.view(session));
            let (Some(view), Some(client)) = (view.as_ref(), self.clients.get_mut(&id)) else {
                continue;
            };
            if send_frame(id, client, view, &look, (&numbers, picker)) == Delivery::Closed {
                self.gone.push(id);
            }
        }
        for session in self.sessions.values_mut() {
            session.dirty = false;
        }
    }
}

/// Composes `view` for `client`, with the pane `numbers` over the window in
/// the colours `picker` gives, then fits the window to the client and
/// draws the client's own message and floating box over it, and offers it
/// the difference from its last frame.
///
/// A frame the client has not taken yet is replaced rather than queued
/// behind, so a client that falls behind gets the current screen next
/// instead of replaying everything it missed. The replacement is a full
/// frame: the client never saw the frame it would be diffed against.
fn send_frame(
    id: ClientId,
    client: &mut ClientEntry,
    view: &View,
    look: &Look,
    (numbers, picker): (&[Numbered], PickerOptions),
) -> Delivery {
    let mut window = compose_window(view, look);
    overlay_pane_numbers(&mut window, numbers, picker.colour, picker.active);
    let mut grid = fit_window(window, client.size, look);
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

    use flummux_protocol::Color;

    use crate::command::Axis;
    use crate::model::{ClientId, PaneId, SessionId};
    use crate::state::harness::{Command, Harness, WindowId, human, panned};

    /// Renders what changed and returns how many cells of client 1's last
    /// frame have `colour` as their background.
    fn painted(h: &mut Harness, colour: Color) -> usize {
        columns_painted(h, 1, colour).len()
    }

    /// Renders what changed and returns the column of each cell of client
    /// `n`'s last frame that has `colour` as its background.
    fn columns_painted(h: &mut Harness, n: u64, colour: Color) -> Vec<u16> {
        h.state.render_dirty();
        let Some(grid) = h.state.clients[&ClientId(n)].last_frame.as_ref() else {
            return Vec::new();
        };
        let columns = (0..grid.size.rows).flat_map(|_| 0..grid.size.cols);
        let cells = grid.cells.iter().zip(columns);
        cells
            .filter_map(|(cell, col)| (cell.bg == colour).then_some(col))
            .collect()
    }

    #[test]
    fn the_numbers_are_drawn_before_the_window_is_fitted() {
        let (red, blue) = (Color::Indexed(1), Color::Indexed(4));
        let (mut h, _outboxes) = panned();
        let numbers = Command::DisplayPanes {
            client: ClientId(2),
        };
        h.run(human(2), numbers).unwrap();
        let active = columns_painted(&mut h, 2, red);
        assert_eq!(active.len(), 8, "a big 1 over the active %1");
        assert!(
            active.iter().all(|col| (19..=21).contains(col)),
            "window columns 59 to 61 are client 2's 19 to 21: {active:?}"
        );
        assert_eq!(columns_painted(&mut h, 2, blue), [], "%0 is out of view");
    }

    #[test]
    fn frames_show_numbers_only_while_the_picker_is_up() {
        let (red, blue) = (Color::Indexed(1), Color::Indexed(4));
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        assert_eq!(painted(&mut h, red), 0);
        let numbers = Command::DisplayPanes {
            client: ClientId(1),
        };
        h.run(human(1), numbers).unwrap();
        assert_eq!(painted(&mut h, red), 12, "a big 0 over the active %0");
        assert_eq!(painted(&mut h, blue), 8, "a big 1 over %1");
        let actions = h.state.feed_keys(ClientId(1), b"x");
        drop(h.state.act_on(ClientId(1), actions));
        assert_eq!(painted(&mut h, red), 0);
    }

    #[test]
    fn a_zoomed_window_numbers_only_the_zoomed_pane_with_its_own_number() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, true)]);
        h.run(
            human(1),
            Command::ZoomPane {
                window: WindowId(0),
            },
        )
        .unwrap();
        let [shown] = &h.state.numbered_view(SessionId(0))[..] else {
            panic!("a zoomed window numbers one pane");
        };
        assert_eq!((shown.number, shown.active), (1, true));
        assert_eq!(shown.rect.size(), Size::new(80, 24));
    }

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
