//! The key table: which command each key typed after the prefix runs.

use std::collections::HashMap;

use crate::command::{Axis, Command, Direction, PaneTarget, WindowTarget};
use crate::keys::{Key, Modifier};
use crate::model::{ClientId, Focus};

/// What a bound key does, before it is aimed at where a client is looking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Binding {
    /// Detach the client.
    Detach,
    /// Split the active pane along an axis.
    SplitPane(Axis),
    /// Open a window in the client's session.
    NewWindow,
    /// Select a window of the client's session.
    SelectWindow(WindowTarget),
    /// Select a pane of the client's active window.
    SelectPane(PaneTarget),
    /// Move the active pane's border by this many cells.
    ResizePane(Direction, u16),
    /// Toggle zoom on the active window.
    ZoomPane,
}

/// The keys that follow the prefix and what each one does.
#[derive(Debug, Clone)]
pub(crate) struct KeyTable(HashMap<Key, Binding>);

impl KeyTable {
    /// The bindings tmux has by default, for those commands that exist.
    pub(crate) fn tmux_defaults() -> KeyTable {
        let mut table = HashMap::new();
        let chars = [
            ('"', Binding::SplitPane(Axis::TopBottom)),
            ('%', Binding::SplitPane(Axis::LeftRight)),
            ('c', Binding::NewWindow),
            ('n', Binding::SelectWindow(WindowTarget::Next)),
            ('p', Binding::SelectWindow(WindowTarget::Previous)),
            ('l', Binding::SelectWindow(WindowTarget::Last)),
            ('o', Binding::SelectPane(PaneTarget::Next)),
            (';', Binding::SelectPane(PaneTarget::Last)),
            ('z', Binding::ZoomPane),
            ('d', Binding::Detach),
        ];
        for (c, binding) in chars {
            table.insert(Key::Char(c), binding);
        }
        for n in 0..=9 {
            let digit = char::from_digit(n, 10).unwrap_or('0');
            let binding = Binding::SelectWindow(WindowTarget::Index(n));
            table.insert(Key::Char(digit), binding);
        }
        let directions = [
            Direction::Up,
            Direction::Down,
            Direction::Left,
            Direction::Right,
        ];
        for dir in directions {
            let towards = Binding::SelectPane(PaneTarget::Towards(dir));
            table.insert(Key::Arrow(dir, Modifier::None), towards);
            table.insert(Key::Arrow(dir, Modifier::Ctrl), Binding::ResizePane(dir, 1));
            table.insert(Key::Arrow(dir, Modifier::Meta), Binding::ResizePane(dir, 5));
        }
        KeyTable(table)
    }

    /// What `key` does, if it is bound.
    pub(crate) fn get(&self, key: Key) -> Option<&Binding> {
        self.0.get(&key)
    }

    /// How many keys are bound.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.len()
    }
}

/// The command `binding` stands for when `client` is looking at `focus`.
pub(crate) fn command_for(binding: &Binding, client: ClientId, focus: Focus) -> Command {
    match *binding {
        Binding::Detach => Command::DetachClient { client },
        Binding::SplitPane(axis) => Command::SplitPane {
            pane: focus.pane,
            axis,
            command: None,
            cwd: None,
            focus: true,
        },
        Binding::NewWindow => Command::NewWindow {
            session: focus.session,
            command: None,
            cwd: None,
            focus: true,
        },
        Binding::SelectWindow(target) => Command::SelectWindow {
            session: focus.session,
            target,
        },
        Binding::SelectPane(target) => Command::SelectPane {
            window: focus.window,
            target,
        },
        Binding::ResizePane(direction, cells) => Command::ResizePane {
            pane: focus.pane,
            direction,
            cells,
        },
        Binding::ZoomPane => Command::ZoomPane {
            window: focus.window,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PaneId, SessionId, WindowId};

    #[test]
    fn defaults_match_tmux() {
        let keys = KeyTable::tmux_defaults();
        let bound = |c: char, binding: Binding| {
            assert_eq!(keys.get(Key::Char(c)), Some(&binding), "{c:?}");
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
        for n in 0..=9 {
            let digit = char::from_digit(n, 10).unwrap();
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
            let arrow = |m| Key::Arrow(dir, m);
            let plain = Binding::SelectPane(PaneTarget::Towards(dir));
            assert_eq!(keys.get(arrow(Modifier::None)), Some(&plain));
            let ctrl = Binding::ResizePane(dir, 1);
            assert_eq!(keys.get(arrow(Modifier::Ctrl)), Some(&ctrl));
            let meta = Binding::ResizePane(dir, 5);
            assert_eq!(keys.get(arrow(Modifier::Meta)), Some(&meta));
            count += 3;
        }
        assert_eq!(keys.len(), count, "no bindings beyond the defaults");
    }

    #[test]
    fn deferred_keys_are_unbound() {
        let keys = KeyTable::tmux_defaults();
        for c in ['x', '&', ',', '[', ':', '?', ' ', '{', '}', '!', 'q', 'w'] {
            assert_eq!(keys.get(Key::Char(c)), None, "{c:?}");
        }
    }

    #[test]
    fn command_for_targets_the_focus() {
        let client = ClientId(9);
        let focus = Focus {
            session: SessionId(1),
            window: WindowId(2),
            pane: PaneId(3),
        };
        let cases = [
            (Binding::Detach, "DetachClient { client: ClientId(9) }"),
            (
                Binding::SplitPane(Axis::TopBottom),
                "SplitPane { pane: PaneId(3), axis: TopBottom, command: None, cwd: None, focus: true }",
            ),
            (
                Binding::NewWindow,
                "NewWindow { session: SessionId(1), command: None, cwd: None, focus: true }",
            ),
            (
                Binding::SelectWindow(WindowTarget::Last),
                "SelectWindow { session: SessionId(1), target: Last }",
            ),
            (
                Binding::SelectPane(PaneTarget::Next),
                "SelectPane { window: WindowId(2), target: Next }",
            ),
            (
                Binding::ResizePane(Direction::Left, 5),
                "ResizePane { pane: PaneId(3), direction: Left, cells: 5 }",
            ),
            (Binding::ZoomPane, "ZoomPane { window: WindowId(2) }"),
        ];
        for (binding, command) in cases {
            assert_eq!(
                format!("{:?}", command_for(&binding, client, focus)),
                command
            );
        }
    }
}
