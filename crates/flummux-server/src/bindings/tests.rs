use super::*;
use crate::model::{PaneId, SessionId, WindowId};

#[test]
fn defaults_match_tmux() {
    let keys = KeyTable::tmux_defaults();
    let bound = |c: char, binding: Binding| {
        assert_eq!(
            keys.get(Key::plain(KeyCode::Char(c))),
            Some(&binding),
            "{c:?}"
        );
    };
    bound('"', Binding::SplitPane(Axis::TopBottom));
    bound('%', Binding::SplitPane(Axis::LeftRight));
    bound('c', Binding::NewWindow);
    bound('n', Binding::SelectWindow(WindowTarget::Next));
    bound('p', Binding::SelectWindow(WindowTarget::Previous));
    bound('l', Binding::SelectWindow(WindowTarget::Last));
    bound('o', Binding::SelectPane(PaneTarget::Next));
    bound(';', Binding::SelectPane(PaneTarget::Last));
    bound('z', Binding::ZoomPane);
    bound('d', Binding::Detach);
    for (digit, n) in ('0'..='9').zip(0u32..) {
        bound(digit, Binding::SelectWindow(WindowTarget::Index(n)));
    }
    let mut count = 20;
    let directions = [
        Direction::Up,
        Direction::Down,
        Direction::Left,
        Direction::Right,
    ];
    for dir in directions {
        let arrow = |mods| Key {
            code: KeyCode::Arrow(dir),
            mods,
        };
        let plain = Binding::SelectPane(PaneTarget::Towards(dir));
        assert_eq!(keys.get(arrow(Mods::default())), Some(&plain));
        let ctrl = Binding::ResizePane(dir, 1);
        assert_eq!(keys.get(arrow(Mods::CTRL)), Some(&ctrl));
        let meta = Binding::ResizePane(dir, 5);
        assert_eq!(keys.get(arrow(Mods::META)), Some(&meta));
        count += 3;
    }
    assert_eq!(keys.len(), count, "no bindings beyond the defaults");
}

#[test]
fn deferred_keys_are_unbound() {
    let keys = KeyTable::tmux_defaults();
    for c in ['x', '&', ',', '[', ':', '?', ' ', '{', '}', '!', 'q', 'w'] {
        assert_eq!(keys.get(Key::plain(KeyCode::Char(c))), None, "{c:?}");
    }
}

/// The commands every binding stands for when the client is `ClientId(9)`
/// and looking at session `s`, window `w` and pane `p`.
fn expected(s: u32, w: u32, p: u32) -> [(Binding, Command); 7] {
    let (session, window, pane) = (SessionId(s), WindowId(w), PaneId(p));
    let open = |axis| Command::SplitPane {
        pane,
        axis,
        command: None,
        cwd: None,
        focus: true,
    };
    [
        (
            Binding::Detach,
            Command::DetachClient {
                client: ClientId(9),
            },
        ),
        (Binding::SplitPane(Axis::TopBottom), open(Axis::TopBottom)),
        (
            Binding::NewWindow,
            Command::NewWindow {
                session,
                command: None,
                cwd: None,
                focus: true,
            },
        ),
        (
            Binding::SelectWindow(WindowTarget::Last),
            Command::SelectWindow {
                session,
                target: WindowTarget::Last,
            },
        ),
        (
            Binding::SelectPane(PaneTarget::Next),
            Command::SelectPane {
                window,
                target: PaneTarget::Next,
            },
        ),
        (
            Binding::ResizePane(Direction::Left, 5),
            Command::ResizePane {
                pane,
                direction: Direction::Left,
                cells: 5,
            },
        ),
        (Binding::ZoomPane, Command::ZoomPane { window }),
    ]
}

#[test]
fn command_for_targets_the_focus() {
    for (s, w, p) in [(1, 2, 3), (4, 5, 6)] {
        let focus = Focus {
            session: SessionId(s),
            window: WindowId(w),
            pane: PaneId(p),
        };
        for (binding, command) in expected(s, w, p) {
            assert_eq!(command_for(&binding, ClientId(9), focus), Some(command));
        }
    }
}

#[test]
fn bindings_the_key_handler_owns_have_no_command() {
    let focus = Focus {
        session: SessionId(1),
        window: WindowId(2),
        pane: PaneId(3),
    };
    for binding in [Binding::SendPrefix, Binding::SourceFile(None)] {
        assert_eq!(command_for(&binding, ClientId(9), focus), None);
    }
}
