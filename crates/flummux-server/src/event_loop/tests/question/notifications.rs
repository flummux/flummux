//! Telling the person outside flummux that an agent waits or has finished.

use super::super::wire::Wire;
use super::*;

impl Scene {
    /// Draws, then gives whether the person's terminal was last asked to
    /// report its focus, if it was told anything since the last look.
    fn asked_for_focus(&mut self) -> Option<bool> {
        self.wire.state.render_dirty();
        let told = self.wire.queued(PERSON).into_iter().rev();
        told.into_iter().find_map(|msg| match msg {
            ServerMessage::HostModes { focus_events, .. } => Some(focus_events),
            _ => None,
        })
    }

    /// Reloads the configuration with the `[options.notifications]` lines
    /// `options`.
    fn reload_notifications(&mut self, options: &str) {
        self.reload(&format!("[options.notifications]\n{options}"));
    }
}

#[test]
fn a_terminal_is_asked_for_its_focus_while_that_decides() {
    let mut s = Scene::new("");
    assert_eq!(s.asked_for_focus(), Some(true));
    for (options, asked) in [
        ("when = \"always\"", false),
        ("bell = false\ncommand = [\"x\"]", true),
        ("bell = false\nterminal = \"osc9\"", true),
        ("bell = false", false),
        ("", true),
    ] {
        s.reload_notifications(options);
        assert_eq!(s.asked_for_focus(), Some(asked), "{options}");
    }
}

#[test]
fn a_terminal_is_not_asked_for_its_focus_before_an_agent_connects() {
    let mut wire = Wire::in_session();
    wire.state.render_dirty();
    let asked = |msg: &ServerMessage| {
        matches!(
            msg,
            ServerMessage::HostModes {
                focus_events: true,
                ..
            }
        )
    };
    assert!(!wire.queued(PERSON).iter().any(asked));
}

#[test]
fn focus_asked_for_notifications_is_not_passed_to_panes() {
    let mut s = Scene::new("");
    assert_eq!(s.asked_for_focus(), Some(true));
    s.wire.state.pane_output(PANE, b"\x1b[?1004h");
    s.input(PERSON, b"\x1b[O");
    s.input(PERSON, b"\x1b[I");
    assert_eq!(s.typed(), b"");
}
