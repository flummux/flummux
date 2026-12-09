//! Fitting sessions to their clients and panes to their layout.
//!
//! Commands record sizes in the layouts at once, so the commands after them
//! see the new geometry. Panes are fitted to their layouts once per render,
//! by `State::settle_sizes`, so a burst of size changes reflows each pane
//! once, to its final size, and a pane's PTY and screen change together.
//! Only the window on show is fitted: a hidden window's panes keep their size
//! until it is shown.

use flummux_config::WindowSize;
use flummux_protocol::Size;

use super::State;
use crate::model::{Pane, SessionId};
use crate::render::window_area;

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
/// waits. A dead pane's screen is resized whether or not anything still
/// takes its sizes: a respawn that could not start leaves none to.
fn offer_resize(pane: &mut Pane, size: Size) -> Resize {
    if pane.handle.size.send(size).is_err() && !pane.is_dead() {
        tracing::debug!(pane = %pane.id, "pane is gone; not resizing");
        return Resize::Gone;
    }
    pane.size = size;
    pane.screen.resize(size);
    if let Some(copy) = &mut pane.copy {
        copy.fit(size.rows);
    }
    if !pane.screen.sync_open() {
        pane.sync_since = None;
    }
    Resize::Done
}

impl State {
    /// The size of a session created without a client to fit
    /// (`default-size`).
    pub(crate) fn default_size(&self) -> Size {
        self.config.sizing.default
    }

    /// The size the clients attached to session `id` give it under
    /// `window-size`: the smallest or the largest of their window areas (the
    /// terminal less the status bar's row) per dimension, so under
    /// `smallest`, the default, every attached terminal can show the whole
    /// window, or the window area of the one used last. `None` under
    /// `manual` and when nobody is attached.
    fn fitted_size(&self, id: SessionId) -> Option<Size> {
        let position = self.config.status.position;
        let attached = self.clients.iter().filter(|(_, c)| c.attached == Some(id));
        let areas = attached.map(|(&client, c)| (window_area(c.size, position), (c.touched, client)));
        match self.config.sizing.mode {
            WindowSize::Smallest => areas.map(|(area, _)| area).reduce(Size::min),
            WindowSize::Largest => areas.map(|(area, _)| area).reduce(Size::max),
            WindowSize::Latest => areas.max_by_key(|&(_, used)| used).map(|(area, _)| area),
            WindowSize::Manual => None,
        }
    }

    /// Fits a session's layouts to the size its attached clients give it
    /// ([`State::fitted_size`]), and marks it for a full redraw when that
    /// changes its size. The panes of its active window are fitted at the
    /// next render, those of a hidden window when it is next shown.
    /// Unchanged when nobody is attached, so the panes keep their last good
    /// size, and under `manual`.
    pub(super) fn recompute_size(&mut self, id: SessionId) {
        let size = self.fitted_size(id);
        let (Some(size), Some(session)) = (size, self.sessions.get_mut(&id)) else {
            return;
        };
        if session.size != size {
            session.size = size;
            session.dirty = true;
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
    }

    /// Resizes every pane of every session's active window whose size
    /// differs from what its layout gives it, and marks the sessions whose
    /// panes changed. A pane that is gone keeps its old size.
    ///
    /// A hidden window is left alone: its panes, program and screen alike,
    /// keep the size they were last given (at spawn, or when the window was
    /// last on show) until it is next shown, and are then fitted once, to the
    /// size it has by then. The screen cannot be at another size from its
    /// PTY, because it clamps what a program draws and cuts the alternate
    /// screen rather than reflowing it. Whatever reads a pane's size or
    /// screen sees this applied size.
    pub(super) fn settle_sizes(&mut self) {
        for session in self.sessions.values_mut() {
            let Some(window) = session.windows.get_mut(&session.active) else {
                continue;
            };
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
    use std::time::Duration;

    use flummux_config::Options;
    use flummux_protocol::ServerMessage;

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, PaneRequest, WindowId, drain, human, side_by_side,
        type_into,
    };
    use super::*;
    use crate::command::{Axis, Outcome, WindowTarget};
    use crate::model::{ClientId, PaneId};
    use crate::outbox::OutboxReceiver;
    use crate::screen::new_screen;
    use crate::testing::config_from;

    const SMALL: Size = Size { cols: 30, rows: 5 };
    /// What a pane was told when it was told nothing.
    const NOTHING: [PaneRequest; 0] = [];

    /// What `%0` shows at `row`, `col`.
    fn ch_at(h: &Harness, row: u16, col: u16) -> char {
        let s = h.pane(0).screen.snapshot();
        s.cells[usize::from(row) * usize::from(s.size.cols) + usize::from(col)].ch
    }

    /// `%0` on the alternate screen with `X` at row 0, column 50.
    const ALT_X: &[u8] = b"\x1b[?1049h\x1b[1;51HX";

    /// Client 1 viewing `%0`, which shows [`ALT_X`], after client 1 was
    /// resized to each of `sizes` in one batch, with nothing fitted yet.
    fn alt_x_resized_to(sizes: &[Size]) -> Harness {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.state.pane_output(P0, ALT_X);
        h.requests(0);
        for &size in sizes {
            h.resize(1, size).unwrap();
        }
        h
    }

    #[test]
    fn a_burst_of_resizes_reaches_the_pane_once_at_its_final_size() {
        let mut h = alt_x_resized_to(&[Size::new(40, 24), Size::new(60, 20)]);
        assert_eq!(h.requests(0), NOTHING);
        assert_eq!(
            (h.pane(0).size, h.pane(0).screen.size()),
            (Size::new(80, 24), Size::new(80, 24))
        );
        h.settle();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(60, 20))]);
        assert_eq!(
            (h.pane(0).size, h.pane(0).screen.size()),
            (Size::new(60, 20), Size::new(60, 20))
        );
        assert_eq!(
            ch_at(&h, 0, 50),
            'X',
            "the alternate screen was never cut to 40 columns"
        );
    }

    #[test]
    fn a_burst_that_ends_at_the_size_it_began_tells_the_pane_nothing() {
        let mut h = alt_x_resized_to(&[Size::new(40, 24), Size::new(80, 24)]);
        h.settle();
        assert_eq!(h.requests(0), NOTHING);
        assert_eq!(ch_at(&h, 0, 50), 'X');
    }

    #[test]
    fn output_before_the_render_is_fed_at_the_size_the_program_was_told() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let bytes = b"\x1b[1;61HX";
        h.resize(1, Size::new(40, 24)).unwrap();
        h.state.pane_output(P0, bytes);
        h.settle();
        let mut told = new_screen(Size::new(80, 24), 0);
        told.feed(bytes);
        told.resize(Size::new(40, 24));
        let mut late = new_screen(Size::new(40, 24), 0);
        late.feed(bytes);
        let shown = h.pane(0).screen.snapshot();
        assert_eq!(shown, told.snapshot(), "fed at 80 columns, then reflowed");
        assert_ne!(shown, late.snapshot());
    }

    #[test]
    fn the_frame_after_a_burst_is_at_the_last_size_the_client_sent() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        h.state.render_dirty();
        drain(&mut rx);
        h.resize(1, Size::new(60, 20)).unwrap();
        h.resize(1, Size::new(70, 22)).unwrap();
        h.state.render_dirty();
        let frames: Vec<Size> = drain(&mut rx)
            .into_iter()
            .filter_map(|m| match m {
                ServerMessage::Frame(f) => Some(f.size),
                _ => None,
            })
            .collect();
        assert_eq!(frames, [Size::new(70, 22)]);
        assert_eq!(h.pane(0).screen.size(), Size::new(70, 22));
    }

    #[test]
    fn panes_of_a_session_nobody_views_are_fitted_at_the_next_render() {
        let mut h = Harness::with_session();
        h.requests(0);
        h.assert_split_resizes_p0_after(|h| {
            h.state.render_dirty();
        });
    }

    #[test]
    fn a_split_checks_the_size_recorded_not_the_size_applied() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.resize(1, Size::new(2, 24)).unwrap();
        h.assert_too_small_to_split();
    }

    #[test]
    fn zooming_in_and_out_in_one_batch_tells_the_panes_nothing() {
        let (mut h, _rx) = side_by_side();
        for _ in 0..2 {
            let zoom = Command::ZoomPane {
                window: WindowId(0),
            };
            h.run(human(1), zoom).unwrap();
        }
        h.settle();
        assert_eq!(h.requests(0), NOTHING);
        assert_eq!(h.requests(1), NOTHING);
    }

    #[test]
    fn a_viewer_found_gone_while_rendering_refits_the_panes_in_the_same_render() {
        let (mut h, [_a, b]) = Harness::viewed_twice(Size::new(40, 10));
        h.state.render_dirty();
        h.requests(0);
        drop(b);
        h.state.mark_dirty(SessionId(0));
        h.state.render_dirty();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 24))]);
    }

    #[test]
    fn session_size_is_min_of_attached_clients() {
        let mut h = Harness::safe();
        let _a = h.client(1, 80, 24);
        let _b = h.client(2, 100, 10);
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        h.settle();
        h.attach(2, Some("a")).unwrap();
        h.settle();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 10))]);
        h.detach(2);
        h.settle();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 24))]);
        assert!(h.state.clients[&ClientId(1)].needs_full);
        assert!(matches!(h.resize(1, SMALL), Ok(Outcome::Resized)));
        h.settle();
        assert_eq!(h.requests(0), [PaneRequest::Resize(SMALL)]);
    }

    /// Under the options `edit` sets, clients 1 (80x24) and 2 (100x10), in
    /// that order, attached to session `a` (`$0`).
    fn viewed_by_two(edit: impl FnOnce(&mut Options)) -> (Harness, [OutboxReceiver; 2]) {
        Harness::viewed_by(edit, [Size::new(80, 24), Size::new(100, 10)])
    }

    /// The sizes of sessions `$0` and `$1`.
    fn both_sizes(h: &Harness) -> [Size; 2] {
        [h.session(0).size, h.session(1).size]
    }

    #[test]
    fn each_window_size_fits_a_session_to_its_clients() {
        let fitted = [
            (WindowSize::Smallest, Size::new(80, 10)),
            (WindowSize::Largest, Size::new(100, 24)),
            (WindowSize::Latest, Size::new(100, 10)),
            (WindowSize::Manual, Size::new(80, 24)),
        ];
        for (mode, size) in fitted {
            let (h, _outboxes) = viewed_by_two(|o| o.window_size = mode);
            assert_eq!(h.session(0).size, size, "{mode:?}");
        }
    }

    #[test]
    fn largest_takes_the_largest_per_dimension() {
        let (mut h, _outboxes) = viewed_by_two(|o| o.window_size = WindowSize::Largest);
        h.settle();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(100, 24))]);
        h.detach(2);
        assert_eq!(h.session(0).size, Size::new(80, 24));
    }

    #[test]
    fn latest_follows_the_client_used_last() {
        let (mut h, _outboxes) = viewed_by_two(|o| o.window_size = WindowSize::Latest);
        h.state.client_input(ClientId(1), b"x");
        assert_eq!(h.session(0).size, Size::new(80, 24));
        h.state.client_input(ClientId(2), b"x");
        assert_eq!(h.session(0).size, Size::new(100, 10));
        h.resize(1, Size::new(90, 20)).unwrap();
        assert_eq!(h.session(0).size, Size::new(100, 10), "a resize is no use");
        h.state.client_input(ClientId(1), b"x");
        assert_eq!(h.session(0).size, Size::new(90, 20));
        h.resize(1, SMALL).unwrap();
        assert_eq!(h.session(0).size, SMALL, "the latest client's resize");
    }

    #[test]
    fn latest_places_a_click_before_it_refits_the_window() {
        let (mut h, _outboxes) = viewed_by_two(|o| {
            o.window_size = WindowSize::Latest;
            o.mouse = true;
        });
        h.state.client_input(ClientId(1), b"x");
        h.split(0, Axis::LeftRight, false);
        h.settle();
        h.state.client_input(ClientId(2), b"\x1b[<0;46;3M");
        assert_eq!(h.focus_of(0).0, P1, "column 45 showed %1");
        assert_eq!(h.session(0).size, Size::new(100, 10));
    }

    /// Client 2's reads, one after another, named, and whether they are a
    /// use of it: a key, the prefix, a paste or a mouse button is; a focus
    /// report, pointer motion with no button held and bytes not yet decoded
    /// are not.
    const USES: &[(&str, &[&[u8]], bool)] = &[
        ("a key", &[b"x"], true),
        ("the prefix", &[b"\x02"], true),
        ("a paste", &[b"\x1b[200~hi\x1b[201~"], true),
        ("a button press", &[b"\x1b[<0;5;5M"], true),
        ("a button release", &[b"\x1b[<0;5;5m"], true),
        ("a wheel turn", &[b"\x1b[<64;5;5M"], true),
        ("a focus report", &[b"\x1b[O"], false),
        ("pointer motion", &[b"\x1b[<35;5;5M"], false),
        ("reports only", &[b"\x1b[O\x1b[I\x1b[<35;5;5M"], false),
        ("the prefix and a report", &[b"\x02\x1b[I"], true),
        ("a report and a key", &[b"\x1b[Ix"], true),
        ("a lone Escape", &[b"\x1b"], false),
        ("a focus report in two reads", &[b"\x1b", b"[O"], false),
        (
            "a focus report in three reads",
            &[b"\x1b", b"[", b"O"],
            false,
        ),
        ("motion in two reads", &[b"\x1b[<35;5", b";5M"], false),
        ("a press in two reads", &[b"\x1b[<0;5", b";5M"], true),
        ("a key in two reads", &[b"\x1b[", b"A"], true),
        ("an Escape and a key in two reads", &[b"\x1b", b"x"], true),
    ];

    /// Clients 1 and 2 under `window-size = "latest"` with mouse and focus
    /// reports on, client 1 the one used last.
    fn latest_used_by_client_1() -> (Harness, [OutboxReceiver; 2]) {
        let (mut h, outboxes) = viewed_by_two(|o| {
            o.window_size = WindowSize::Latest;
            o.focus_events = true;
            o.mouse = true;
        });
        h.state.client_input(ClientId(1), b"x");
        assert_eq!(h.session(0).size, Size::new(80, 24));
        (h, outboxes)
    }

    #[test]
    fn latest_follows_a_client_only_once_it_is_used() {
        let wrong: Vec<_> = USES
            .iter()
            .filter(|&&(_, reads, used)| {
                let (mut h, _outboxes) = latest_used_by_client_1();
                for read in reads {
                    h.state.client_input(ClientId(2), read);
                }
                let followed = h.session(0).size == Size::new(100, 10);
                followed != used
            })
            .map(|(name, ..)| name)
            .collect();
        assert_eq!(wrong, [] as [&&str; 0]);
    }

    #[test]
    fn latest_follows_bytes_held_once_their_deadline_makes_them_a_key() {
        let (mut h, _outboxes) = latest_used_by_client_1();
        h.state.client_input(ClientId(2), b"\x1b");
        h.clock.advance(Duration::from_secs(1));
        h.state.act_on_due_keys();
        assert_eq!(h.session(0).size, Size::new(100, 10), "an Escape typed");
    }

    #[test]
    fn latest_follows_bytes_held_once_a_reload_hands_them_on() {
        for (read, used) in [(&b"\x1b"[..], true), (b"\x1b[I", false)] {
            let (mut h, _outboxes) = latest_used_by_client_1();
            h.state.client_input(ClientId(2), read);
            let config = h.state.config.clone();
            h.state.apply_config(config);
            let followed = h.session(0).size == Size::new(100, 10);
            assert_eq!(followed, used, "{read:?}");
        }
    }

    #[test]
    fn manual_never_follows_clients() {
        let (mut h, _outboxes) = viewed_by_two(|o| {
            o.window_size = WindowSize::Manual;
            o.default_size = "100x30".into();
        });
        assert_eq!(h.session(0).size, Size::new(100, 30), "created at 80x24");
        h.resize(1, SMALL).unwrap();
        h.state.client_input(ClientId(1), b"x");
        h.detach(2);
        assert_eq!(h.session(0).size, Size::new(100, 30));
        h.settle();
        assert_eq!(h.pane(0).size, Size::new(100, 30));
    }

    #[test]
    fn a_reload_that_changes_window_size_refits_every_session() {
        let (mut h, _outboxes) = viewed_by_two(|_| {});
        let _more = [h.client(3, 70, 20), h.client(4, 40, 40)];
        h.create(Some("b"));
        h.attach(3, Some("b")).unwrap();
        h.attach(4, Some("b")).unwrap();
        let smallest = [Size::new(80, 10), Size::new(40, 20)];
        assert_eq!(both_sizes(&h), smallest);
        h.state
            .apply_config(config_from(
                "[options]\nstatus = \"off\"\nwindow-size = \"largest\"\n",
            ));
        assert_eq!(both_sizes(&h), [Size::new(100, 24), Size::new(70, 40)]);
        assert!(h.state.clients[&ClientId(1)].needs_full);
        h.state
            .apply_config(config_from("[options]\nstatus = \"off\"\n"));
        assert_eq!(both_sizes(&h), smallest);
    }

    #[test]
    fn a_size_change_redraws_every_viewer() {
        let (mut h, _rxs) = Harness::two_clients_and_a();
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
        h.settle();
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

    /// Shows window index `index` of `$0` as client 1's human.
    fn show(h: &mut Harness, index: u32) {
        let cmd = Command::SelectWindow {
            session: SessionId(0),
            target: WindowTarget::Index(index),
        };
        h.run(human(1), cmd).unwrap();
    }

    #[test]
    fn showing_a_hidden_window_tells_its_program_the_final_size_exactly_once() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, false);
        h.print_lines(1, 100);
        h.requests(1);
        for size in [Size::new(60, 20), Size::new(70, 22)] {
            h.resize(1, size).unwrap();
            h.state.render_dirty();
            assert_eq!(h.requests(1), NOTHING, "told {size:?} while hidden");
            assert_eq!(
                (h.pane(1).size, h.pane(1).screen.size()),
                (Size::new(80, 24), Size::new(80, 24)),
                "a hidden pane reads at its applied size",
            );
        }
        show(&mut h, 1);
        assert_eq!(h.requests(1), NOTHING, "told before the render");
        h.state.render_dirty();
        assert_eq!(h.requests(1), [PaneRequest::Resize(Size::new(70, 22))]);
        assert_eq!(
            (h.pane(1).size, h.pane(1).screen.size()),
            (Size::new(70, 22), Size::new(70, 22))
        );
        h.state.mark_dirty(SessionId(0));
        h.state.render_dirty();
        assert_eq!(h.requests(1), NOTHING, "told again at a later render");
    }

    #[test]
    fn a_window_shown_and_hidden_in_one_batch_is_not_fitted() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.new_window(0, false);
        h.requests(1);
        h.resize(1, Size::new(60, 20)).unwrap();
        h.state.render_dirty();
        show(&mut h, 1);
        show(&mut h, 0);
        h.state.render_dirty();
        assert_eq!(h.requests(1), NOTHING);
        assert_eq!(h.pane(1).size, Size::new(80, 24));
    }

    #[test]
    fn a_gone_pane_is_not_resized() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.receivers.lock().unwrap().remove(&PaneId(0));
        h.resize(1, SMALL).unwrap();
        h.settle();
        h.settle();
        assert_eq!(h.pane(0).size, Size::new(80, 24));
    }
}
