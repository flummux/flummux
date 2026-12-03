use flummux_protocol::ServerMessage;
use tokio::sync::mpsc;

use super::super::harness::{Harness, P0, P1, WindowId, human};
use crate::command::{Axis, Command, PaneTarget};
use crate::model::ClientId;

const CLIENT: ClientId = ClientId(1);
const WANTS_FOCUS: &[u8] = b"\x1b[?1004h";
const IN: &[u8] = b"\x1b[I";
const OUT: &[u8] = b"\x1b[O";

/// What was typed when nothing was.
fn nothing() -> Vec<Vec<u8>> {
    Vec::new()
}

/// Client 1 looking at `%0` (active) and `%1`, with `focus-events` on.
fn viewing(on: bool) -> (Harness, mpsc::Receiver<ServerMessage>) {
    let mut h = Harness::with_options(|options| options.focus_events = on);
    let rx = h.client(1, 80, 24);
    h.create(Some("a"));
    h.attach(1, Some("a")).unwrap();
    h.run(
        human(1),
        Command::SplitPane {
            pane: P0,
            axis: Axis::LeftRight,
            command: None,
            cwd: None,
            focus: false,
        },
    )
    .unwrap();
    h.requests(0);
    h.requests(1);
    (h, rx)
}

impl Harness {
    /// `%from` was told it lost focus and `%to` that it gained it.
    fn assert_moved(&self, from: u32, to: u32) {
        assert_eq!(self.typed(from), [OUT.to_vec()]);
        assert_eq!(self.typed(to), [IN.to_vec()]);
    }

    fn select(&mut self, pane: crate::model::PaneId) {
        let select = Command::SelectPane {
            window: WindowId(0),
            origin: None,
            target: PaneTarget::Id(pane),
        };
        self.run(human(1), select).unwrap();
    }
}

#[test]
fn host_focus_in_reaches_active_pane_that_asked() {
    let (mut h, _rx) = viewing(true);
    h.state.pane_output(P0, WANTS_FOCUS);
    h.state.host_focus(CLIENT, false);
    assert_eq!(h.typed(0), [OUT.to_vec()]);
    h.state.host_focus(CLIENT, true);
    assert_eq!(h.typed(0), [IN.to_vec()]);
    assert_eq!(h.typed(1), nothing());
}

#[test]
fn pane_that_did_not_ask_gets_nothing() {
    let (mut h, _rx) = viewing(true);
    h.state.host_focus(CLIENT, true);
    h.select(P1);
    h.select(P0);
    assert_eq!(h.typed(0), nothing());
    assert_eq!(h.typed(1), nothing());
}

#[test]
fn select_pane_sends_out_then_in() {
    let (mut h, _rx) = viewing(true);
    h.state.pane_output(P0, WANTS_FOCUS);
    h.state.pane_output(P1, WANTS_FOCUS);
    h.select(P1);
    assert_eq!(h.typed(0), [OUT.to_vec()]);
    assert_eq!(h.typed(1), [IN.to_vec()]);
    h.select(P1);
    assert!(
        h.typed(0).is_empty() && h.typed(1).is_empty(),
        "no change, no report"
    );
}

#[test]
fn killing_the_active_pane_focuses_the_survivor_once() {
    let (mut h, _rx) = viewing(true);
    h.state.pane_output(P0, WANTS_FOCUS);
    h.state.pane_output(P1, WANTS_FOCUS);
    h.run(human(1), Command::KillPane { pane: P0 }).unwrap();
    assert_eq!(h.typed(1), [IN.to_vec()]);
}

#[test]
fn option_off_sends_nothing() {
    let (mut h, _rx) = viewing(false);
    h.state.pane_output(P0, WANTS_FOCUS);
    h.state.pane_output(P1, WANTS_FOCUS);
    h.state.host_focus(CLIENT, true);
    h.select(P1);
    assert_eq!((h.typed(0), h.typed(1)), (nothing(), nothing()));
}

#[test]
fn host_modes_report_the_option() {
    let (mut h, mut rx) = viewing(true);
    while rx.try_recv().is_ok() {}
    h.state.send_host_modes(CLIENT);
    assert_eq!(
        rx.try_recv().unwrap(),
        ServerMessage::HostModes {
            mouse: false,
            focus_events: true
        }
    );
}

/// Client 1 connected, not attached, with focus events on; session `a` has
/// `%0`, which asked for focus reports.
fn detached() -> (Harness, mpsc::Receiver<ServerMessage>) {
    let mut h = Harness::with_options(|options| options.focus_events = true);
    let rx = h.client(1, 80, 24);
    h.create(Some("a"));
    h.state.pane_output(P0, WANTS_FOCUS);
    h.requests(0);
    (h, rx)
}

#[test]
fn host_focus_out_silences_pane_switches_until_focus_returns() {
    let (mut h, _rx) = viewing(true);
    h.state.pane_output(P0, WANTS_FOCUS);
    h.state.pane_output(P1, WANTS_FOCUS);
    h.state.host_focus(CLIENT, false);
    assert_eq!(h.typed(0), [OUT.to_vec()]);
    h.select(P1);
    assert_eq!((h.typed(0), h.typed(1)), (nothing(), nothing()));
    h.state.host_focus(CLIENT, true);
    assert_eq!((h.typed(0), h.typed(1)), (nothing(), vec![IN.to_vec()]));
}

#[test]
fn attach_sends_focus_in_and_detach_focus_out() {
    let (mut h, _rx) = detached();
    h.attach(1, Some("a")).unwrap();
    assert_eq!(h.typed(0), [IN.to_vec()]);
    h.detach(1);
    assert_eq!(h.typed(0), [OUT.to_vec()]);
}

#[test]
fn moving_between_sessions_tells_both_panes() {
    let (mut h, _rx) = detached();
    h.create(Some("b"));
    h.state.pane_output(P1, WANTS_FOCUS);
    h.attach(1, Some("a")).unwrap();
    h.requests(0);
    h.requests(1);
    h.attach(1, Some("b")).unwrap();
    h.assert_moved(0, 1);
}

#[test]
fn select_window_tells_both_panes() {
    let (mut h, _rx) = detached();
    h.attach(1, Some("a")).unwrap();
    let (_, second) = h.new_window(0, false);
    h.state.pane_output(second, WANTS_FOCUS);
    h.requests(0);
    h.requests(second.0);
    let select = Command::SelectWindow {
        session: crate::model::SessionId(0),
        target: crate::command::WindowTarget::Next,
    };
    h.run(human(1), select).unwrap();
    h.assert_moved(0, second.0);
}

#[test]
fn focus_reports_do_not_return_a_scrolled_pane_to_live_output() {
    let (mut h, _rx) = viewing(true);
    h.state.pane_output(P0, WANTS_FOCUS);
    h.print_lines(0, 60);
    h.run(human(1), Command::ScrollPane { pane: P0, lines: 5 })
        .unwrap();
    h.state.host_focus(CLIENT, false);
    assert_eq!(h.typed(0), [OUT.to_vec()]);
    assert_eq!(h.pane(0).screen.scroll_position().0, 5);
}
