//! What a command prints on the command line's stdout.

use crate::command::Outcome;

/// The text `outcome` sends to the stdout of the command line that ran it.
///
/// There is no wildcard arm: a new [`Outcome`] does not compile until it says
/// what it prints.
pub(super) fn output(outcome: &Outcome) -> String {
    match outcome {
        Outcome::SessionCreated { .. }
        | Outcome::Attached { .. }
        | Outcome::Detached
        | Outcome::Resized
        | Outcome::InputSent
        | Outcome::PaneCreated { .. }
        | Outcome::WindowCreated { .. }
        | Outcome::WindowSelected { .. }
        | Outcome::PaneSelected { .. }
        | Outcome::PaneResized
        | Outcome::ZoomToggled { .. }
        | Outcome::PaneKilled
        | Outcome::PaneBroken { .. }
        | Outcome::PaneScrolled
        | Outcome::MessageShown
        | Outcome::ReloadQueued
        | Outcome::SessionKilled
        | Outcome::WindowKilled
        | Outcome::SessionRenamed
        | Outcome::WindowRenamed
        | Outcome::ServerKilled => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PaneId, SessionId, WindowId};

    #[test]
    fn every_outcome_today_prints_nothing() {
        let (session, window, pane) = (SessionId(0), WindowId(0), PaneId(0));
        let outcomes = [
            Outcome::SessionCreated {
                session,
                name: "0".into(),
                pane,
            },
            Outcome::Attached {
                session,
                name: "0".into(),
            },
            Outcome::Detached,
            Outcome::Resized,
            Outcome::InputSent,
            Outcome::PaneCreated { pane },
            Outcome::WindowCreated { window, pane },
            Outcome::WindowSelected { window },
            Outcome::PaneSelected { pane },
            Outcome::PaneResized,
            Outcome::ZoomToggled { zoomed: true },
            Outcome::PaneKilled,
            Outcome::PaneBroken { window },
            Outcome::PaneScrolled,
            Outcome::MessageShown,
            Outcome::ReloadQueued,
            Outcome::SessionKilled,
            Outcome::WindowKilled,
            Outcome::SessionRenamed,
            Outcome::WindowRenamed,
            Outcome::ServerKilled,
        ];
        for outcome in outcomes {
            assert_eq!(output(&outcome), "", "{outcome:?}");
        }
    }
}
