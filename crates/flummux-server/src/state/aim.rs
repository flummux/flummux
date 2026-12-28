//! From a binding to the command it stands for: the branch of an
//! `if-pane-command`, the focus its `-t` target names and the pane its `-s`
//! source names, all read from the state on the human's behalf. Key presses,
//! command lines and `choose-tree` templates all come through here.

use super::State;
use crate::bindings::{Binding, BindingTarget, PaneRef, command_for, send_keys_command};
use crate::command::{Command, CommandError, Requester};
use crate::model::{Focus, PaneId};

impl State {
    /// The name of the process in `pane`'s foreground, if it can be read.
    pub(crate) fn pane_command(&self, pane: PaneId) -> Option<String> {
        self.probe(pane)?.command()
    }

    /// The binding that runs for `binding` when a client is looking at
    /// `focus`: `binding` itself, or the branch of each `if-pane-command` that
    /// the active pane's foreground process selects. `None` when the branch
    /// taken is missing. A process whose name cannot be read matches nothing.
    pub(crate) fn resolve_binding<'a>(
        &self,
        binding: &'a Binding,
        focus: Focus,
    ) -> Option<&'a Binding> {
        let Binding::IfPaneCommand {
            pattern,
            then,
            otherwise,
        } = binding
        else {
            return Some(binding);
        };
        let matched = self
            .pane_command(focus.pane)
            .is_some_and(|name| pattern.is_match(&name));
        let branch = if matched {
            Some(then)
        } else {
            otherwise.as_ref()
        };
        self.resolve_binding(branch?, focus)
    }

    /// Where `binding` acts when it is run from `current`: the focus its
    /// `-t` target names, or `current` for a binding without one.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] naming the session, window or pane the target
    /// names that does not exist.
    pub(crate) fn aim(&self, binding: &Binding, current: Focus) -> Result<Focus, CommandError> {
        match binding.target() {
            Some(BindingTarget::Pane(pane)) => pane.resolve(&self.sessions, current.session),
            Some(BindingTarget::Window(window)) => window.resolve(&self.sessions, current.session),
            Some(BindingTarget::Session(session)) => session.focus(&self.sessions),
            None => Ok(current),
        }
    }

    /// The pane `source` names when a command is run from `current`, or the
    /// pane `current` is on when there is no `source`.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] naming the session, window or pane `source`
    /// names that does not exist.
    pub(crate) fn source_pane(
        &self,
        source: Option<&PaneRef>,
        current: Focus,
    ) -> Result<PaneId, CommandError> {
        match source {
            Some(pane) => Ok(pane.resolve(&self.sessions, current.session)?.pane),
            None => Ok(current.pane),
        }
    }

    /// The command a resolved `binding` stands for when `requester` is
    /// looking at `focus`, aimed at the focus its `-t` target names, or
    /// `None` when it has nothing to run.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of a `-t` or `-s` target that names nothing, or
    /// of a `-c` directory that cannot be told or is relative
    /// ([`State::launch_command`]).
    pub(crate) fn command_for_binding(
        &self,
        binding: &Binding,
        requester: Requester,
        focus: Focus,
    ) -> Result<Option<Command>, CommandError> {
        let current = focus;
        let focus = self.aim(binding, focus)?;
        let pane = focus.pane;
        Ok(match binding {
            Binding::SendPrefix { second } => {
                let keys = &self.config.keys;
                let byte = if *second {
                    keys.prefix2()
                } else {
                    Some(keys.prefix())
                };
                byte.map(|byte| Command::SendInput {
                    pane,
                    bytes: vec![byte],
                    typed: true,
                })
            }
            Binding::SendKeys(keys) => self
                .pane_modes(pane)
                .and_then(|modes| send_keys_command(pane, keys, modes)),
            Binding::JoinPane {
                source,
                axis,
                focus: select,
                ..
            } => Some(Command::JoinPane {
                pane: self.source_pane(source.as_ref(), current)?,
                beside: pane,
                axis: *axis,
                focus: *select,
            }),
            Binding::Arrange(arrange) => Some(self.arrange_command(arrange, focus)?),
            Binding::NewWindow { .. } | Binding::RespawnPane { .. } | Binding::SplitPane { .. } => {
                self.launch_command(binding, focus)?
            }
            Binding::SwitchSession(_) => {
                Some(Command::show_session(requester.client(), focus.session))
            }
            binding => command_for(binding, requester, focus),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::harness::{Harness, P0, P2, P3};
    use super::*;
    use crate::bindings::{BufferBinding, ReadBinding, ServerBinding, SessionRef, WindowRef};
    use crate::command::{Axis, CaptureRange};
    use crate::model::{SessionId, WindowId};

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
            name: Some("x".into()),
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
            name: Some("x".into()),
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
                name: Some("x".into()),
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
            Binding::NewWindow { cwd: None },
            respawn(None),
        ] {
            let aimed = h.state.aim(&binding, current);
            assert_eq!(aimed.ok(), Some(current), "{binding:?}");
        }
    }

    /// `respawn-pane`, with `-t target` when there is one.
    fn respawn(target: Option<&str>) -> Binding {
        Binding::RespawnPane {
            target: target.map(|text| text.parse().expect("a pane target")),
            kill: false,
            cwd: None,
            words: Vec::new(),
        }
    }

    #[test]
    fn respawn_aims_at_the_pane_its_target_names() {
        let (h, current, _) = targets();
        let aimed = |target| {
            let aimed = h.state.aim(&respawn(Some(target)), current);
            aimed.map(|focus| focus.pane).map_err(|e| e.to_string())
        };
        assert_eq!(aimed("%3"), Ok(P3));
        assert_eq!(aimed("%9"), Err("can't find pane: %9".to_owned()));
    }

    /// Where `binding` aims from `current`, or the error it gives.
    fn aim_read(h: &Harness, current: Focus, binding: &Binding) -> Result<Focus, String> {
        h.state.aim(binding, current).map_err(|e| e.to_string())
    }

    /// Asserts that the binding `aimed_at` makes for a `-t` target aims at
    /// the pane it names, `%3`, and fails for a pane that does not exist.
    fn assert_aims_at_the_pane(h: &Harness, current: Focus, aimed_at: impl Fn(&str) -> Binding) {
        let gone = aim_read(h, current, &aimed_at("%9"));
        assert_eq!(gone, Err("can't find pane: %9".to_owned()));
        let found = aim_read(h, current, &aimed_at("%3")).map(|focus| focus.pane);
        assert_eq!(found, Ok(P3));
    }

    #[test]
    fn reads_aim_at_what_their_targets_name() {
        let (h, current, second) = targets();
        let session = |name: &str| Some(SessionRef::Name(name.to_owned()));
        let windows = |target| {
            Binding::Read(ReadBinding::ListWindows {
                target,
                format: None,
            })
        };
        let a_active = Ok(current);
        assert_eq!(aim_read(&h, current, &windows(session("a"))), a_active);
        let missing = Err("can't find session: zzz".to_owned());
        assert_eq!(aim_read(&h, current, &windows(session("zzz"))), missing);
        let has = |target| Binding::Read(ReadBinding::HasSession(target));
        assert_eq!(aim_read(&h, current, &has(session("a"))), a_active);
        assert_eq!(aim_read(&h, current, &has(session("zzz"))), missing);
        let one = aim_read(&h, current, &has(session("1"))).map(|focus| focus.pane);
        assert_eq!(one, Ok(P3));
        let capture = |target: &str| {
            Binding::Read(ReadBinding::CapturePane {
                target: Some(target.parse().unwrap()),
                range: CaptureRange::default(),
                escapes: false,
            })
        };
        assert_aims_at_the_pane(&h, current, capture);
        let paste = |target: &str| {
            Binding::Buffer(BufferBinding::Paste {
                name: None,
                delete: false,
                bracket: true,
                separator: None,
                target: Some(target.parse().unwrap()),
            })
        };
        assert_aims_at_the_pane(&h, current, paste);
        let panes = Binding::Read(ReadBinding::ListPanes {
            session: false,
            target: Some(":1".parse().unwrap()),
            format: None,
        });
        let aimed = aim_read(&h, current, &panes).map(|focus| focus.window);
        assert_eq!(aimed, Ok(second));
    }

    #[test]
    fn join_pane_aims_at_its_target_and_resolves_its_source() {
        let (h, current, _) = targets();
        let join = |target: Option<&str>| Binding::JoinPane {
            source: None,
            target: target.map(|text| text.parse().unwrap()),
            axis: Axis::LeftRight,
            focus: true,
        };
        let aimed = h.state.aim(&join(Some(":1")), current);
        assert_eq!(aimed.ok().map(|focus| focus.pane), Some(P2));
        assert_eq!(h.state.aim(&join(None), current).ok(), Some(current));
        let source = |text: Option<&str>| {
            let pane: Option<PaneRef> = text.map(|text| text.parse().unwrap());
            h.state
                .source_pane(pane.as_ref(), current)
                .map_err(|e| e.to_string())
        };
        assert_eq!(source(Some("1:")), Ok(P3));
        assert_eq!(source(None), Ok(P0));
        assert_eq!(source(Some("%9")), Err("can't find pane: %9".to_owned()));
    }

    #[test]
    fn reads_without_a_target_keep_their_focus() {
        let (h, current, _) = targets();
        let reads = [
            Binding::Server(ServerBinding::ListSessions(None)),
            Binding::Server(ServerBinding::ListWindows(None)),
            Binding::Read(ReadBinding::ListPanes {
                session: true,
                target: None,
                format: None,
            }),
            Binding::Read(ReadBinding::HasSession(None)),
            Binding::Read(ReadBinding::CapturePane {
                target: None,
                range: CaptureRange::default(),
                escapes: true,
            }),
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
