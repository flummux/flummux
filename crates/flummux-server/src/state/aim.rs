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
            Binding::KillPane(Some(pane))
            | Binding::CapturePane {
                target: Some(pane), ..
            }
            | Binding::DisplayMessage {
                target: Some(pane), ..
            } => pane.resolve(&self.sessions, current.session),
            Binding::KillSession(Some(session))
            | Binding::RenameSession {
                target: Some(session),
                ..
            }
            | Binding::ListWindows {
                target: Some(session),
                ..
            }
            | Binding::HasSession(Some(session)) => session.focus(&self.sessions),
            Binding::SelectWindowAt(window)
            | Binding::KillWindow(Some(window))
            | Binding::RenameWindow {
                target: Some(window),
                ..
            }
            | Binding::ListPanes {
                target: Some(window),
                ..
            } => window.resolve(&self.sessions, current.session),
            _ => Ok(current),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::harness::{Harness, P0, P2, P3};
    use super::*;
    use crate::bindings::{PaneRef, SessionRef, WindowRef};
    use crate::command::{Axis, CaptureRange};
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
    fn kill_and_rename_aim_at_what_their_target_names() {
        let (h, current, second) = targets();
        let session = |text: &str| text.parse::<SessionRef>().unwrap();
        let window = |text: &str| text.parse::<WindowRef>().unwrap();
        let rename = |target| Binding::RenameSession {
            target: Some(target),
            name: "x".into(),
        };
        let aimed = |binding: Binding| {
            h.state
                .aim(&binding, current)
                .map(|focus| (focus.session, focus.window, focus.pane))
                .map_err(|e| e.to_string())
        };
        assert_eq!(
            aimed(Binding::KillSession(Some(session("1")))),
            Ok((SessionId(1), WindowId(2), P3))
        );
        assert_eq!(
            aimed(rename(session("zzz"))),
            Err("can't find session: zzz".to_owned())
        );
        assert_eq!(
            aimed(rename(session("$9"))),
            Err("can't find session: $9".to_owned())
        );
        assert_eq!(
            aimed(Binding::KillWindow(Some(window(":1")))),
            Ok((SessionId(0), second, P2))
        );
        let rename_window = |text: &str| Binding::RenameWindow {
            target: Some(window(text)),
            name: "x".into(),
        };
        assert_eq!(
            aimed(rename_window("@9")),
            Err("can't find window: @9".to_owned())
        );
        assert_eq!(
            aimed(rename_window(":7")),
            Err("can't find window: 7".to_owned())
        );
        for binding in [
            Binding::KillSession(None),
            Binding::RenameWindow {
                target: None,
                name: "x".into(),
            },
        ] {
            assert_eq!(aimed(binding), Ok((SessionId(0), WindowId(0), P0)));
        }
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

    /// Where `binding` aims from `current`, or the error it gives.
    fn aim_read(h: &Harness, current: Focus, binding: &Binding) -> Result<Focus, String> {
        h.state.aim(binding, current).map_err(|e| e.to_string())
    }

    #[test]
    fn reads_aim_at_what_their_targets_name() {
        let (h, current, second) = targets();
        let session = |name: &str| Some(SessionRef::Name(name.to_owned()));
        let windows = |target| Binding::ListWindows {
            all: false,
            target,
            format: None,
        };
        let a_active = Ok(current);
        assert_eq!(aim_read(&h, current, &windows(session("a"))), a_active);
        let missing = Err("can't find session: zzz".to_owned());
        assert_eq!(aim_read(&h, current, &windows(session("zzz"))), missing);
        let has = Binding::HasSession;
        assert_eq!(aim_read(&h, current, &has(session("a"))), a_active);
        assert_eq!(aim_read(&h, current, &has(session("zzz"))), missing);
        let one = aim_read(&h, current, &has(session("1"))).map(|focus| focus.pane);
        assert_eq!(one, Ok(P3));
        let capture = |target: &str| Binding::CapturePane {
            target: Some(target.parse().unwrap()),
            range: CaptureRange::default(),
            escapes: false,
        };
        let gone = aim_read(&h, current, &capture("%9"));
        assert_eq!(gone, Err("can't find pane: %9".to_owned()));
        let found = aim_read(&h, current, &capture("%3")).map(|focus| focus.pane);
        assert_eq!(found, Ok(P3));
        let panes = Binding::ListPanes {
            all: false,
            session: false,
            target: Some(":1".parse().unwrap()),
            format: None,
        };
        let aimed = aim_read(&h, current, &panes).map(|focus| focus.window);
        assert_eq!(aimed, Ok(second));
    }

    #[test]
    fn reads_without_a_target_keep_their_focus() {
        let (h, current, _) = targets();
        let reads = [
            Binding::ListSessions(None),
            Binding::ListWindows {
                all: true,
                target: None,
                format: None,
            },
            Binding::ListPanes {
                all: false,
                session: true,
                target: None,
                format: None,
            },
            Binding::HasSession(None),
            Binding::CapturePane {
                target: None,
                range: CaptureRange::default(),
                escapes: true,
            },
        ];
        for binding in reads {
            assert_eq!(aim_read(&h, current, &binding), Ok(current), "{binding:?}");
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
            if let Ok(session) = text.parse::<SessionRef>() {
                let _ = h.state.aim(&Binding::KillSession(Some(session)), current);
            }
            if let Ok(window) = text.parse::<WindowRef>() {
                let _ = h.state.aim(&Binding::SelectWindowAt(window), current);
            }
        }
    }
}
