//! Aiming a binding: the focus its `-t` target names, read from the state on
//! the human's behalf before the binding becomes a command.

use super::State;
use crate::bindings::Binding;
use crate::command::CommandError;
use crate::model::Focus;

impl State {
    /// Where `binding` acts when it is run from `current`: the focus its
    /// `-t` target names, or `current` for a binding without one.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] naming the session, window or pane the target
    /// names that does not exist.
    pub(crate) fn aim(&self, binding: &Binding, current: Focus) -> Result<Focus, CommandError> {
        match binding {
            Binding::SelectWindowAt(window) => window.resolve(&self.sessions, current.session),
            Binding::KillPane(Some(pane)) => pane.resolve(&self.sessions, current.session),
            _ => Ok(current),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::harness::{Harness, P0, P2, P3};
    use super::*;
    use crate::bindings::{PaneRef, WindowRef};
    use crate::command::Axis;
    use crate::model::{PaneId, SessionId, WindowId};

    /// Sessions `a` (`$0`: window index 0 holding `%0`, window index 1
    /// holding `%1` and the active `%2`), `1` (`$1`, `%3`), `$0` (`$2`,
    /// `%4`) and `%x` (`$3`, `%5`), with the focus on `a`'s window 0. Also
    /// returns `a`'s window 1.
    fn targets() -> (Harness, Focus, WindowId) {
        let mut h = Harness::safe();
        h.create(Some("a"));
        let (second, _) = h.new_window(0, false);
        h.split(1, Axis::LeftRight, true);
        for name in ["1", "$0", "%x"] {
            h.create(Some(name));
        }
        let current = Focus {
            session: SessionId(0),
            window: WindowId(0),
            pane: P0,
        };
        (h, current, second)
    }

    /// The pane `kill-pane -t text` aims at, or the error that parsing or
    /// resolving `text` gives.
    fn aimed(h: &Harness, current: Focus, text: &str) -> Result<PaneId, String> {
        let pane: PaneRef = text.parse().map_err(|e| format!("parse: {e}"))?;
        h.state
            .aim(&Binding::KillPane(Some(pane)), current)
            .map(|focus| focus.pane)
            .map_err(|e| e.to_string())
    }

    #[test]
    fn targets_resolve_against_the_state() {
        let (h, current, second) = targets();
        let found = |pane: u32| Ok(PaneId(pane));
        let error = |text: &str| Err(text.to_owned());
        let window = second.to_string();
        let cases = [
            ("%2", found(2)),
            ("%9", error("can't find pane: %9")),
            (&window, found(2)),
            (":1", found(2)),
            (":=1", found(2)),
            ("1", found(2)),
            ("=1", found(2)),
            ("a:0", found(0)),
            ("1:", found(3)),
            ("$2", found(4)),
            ("=$0", found(4)),
            ("$0:1", found(2)),
            ("%x", error("parse: invalid id in target \"%x\"")),
            ("=%x", found(5)),
            (":7", error("can't find window: 7")),
            ("7", error("can't find window: 7")),
            ("zzz", error("can't find session: zzz")),
            ("b:0", error("can't find session: b")),
            ("$9", error("can't find session: $9")),
            ("@9", error("can't find window: @9")),
        ];
        for (text, expected) in cases {
            assert_eq!(aimed(&h, current, text), expected, "{text:?}");
        }
    }

    #[test]
    fn select_window_aims_at_the_window_its_target_names() {
        let (h, current, second) = targets();
        let target: WindowRef = ":1".parse().unwrap();
        let aimed = h.state.aim(&Binding::SelectWindowAt(target), current);
        let expected = Focus {
            session: SessionId(0),
            window: second,
            pane: P2,
        };
        assert_eq!(aimed.ok(), Some(expected));
        let other: WindowRef = "1:".parse().unwrap();
        let aimed = h.state.aim(&Binding::SelectWindowAt(other), current);
        let aimed = aimed.ok().map(|focus| (focus.session, focus.pane));
        assert_eq!(aimed, Some((SessionId(1), P3)));
    }

    #[test]
    fn a_binding_without_a_target_keeps_its_focus() {
        let (h, current, _) = targets();
        for binding in [
            Binding::KillPane(None),
            Binding::ZoomPane,
            Binding::NewWindow,
        ] {
            let aimed = h.state.aim(&binding, current);
            assert_eq!(aimed.ok(), Some(current), "{binding:?}");
        }
    }

    #[test]
    fn no_parsed_target_panics_the_resolver() {
        let (h, current, _) = targets();
        let tricky = [
            "",
            ":",
            "=",
            "$4294967295",
            "@4294967295",
            "%4294967295",
            "0:",
            ":0",
            "=:",
            "$0:4294967295",
        ];
        for text in tricky {
            if let Ok(pane) = text.parse::<PaneRef>() {
                let _ = h.state.aim(&Binding::KillPane(Some(pane)), current);
            }
            if let Ok(window) = text.parse::<WindowRef>() {
                let _ = h.state.aim(&Binding::SelectWindowAt(window), current);
            }
        }
    }
}
