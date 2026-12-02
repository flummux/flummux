//! The key table: which command each key typed after the prefix runs.

mod parse;

use std::collections::HashMap;
use std::path::PathBuf;

use crate::command::{Axis, Command, Direction, PaneTarget, WindowTarget};
use crate::keys::{Key, KeyCode, Mods};
use crate::model::{ClientId, Focus};

/// What a bound key does, before it is aimed at where a client is looking.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Send the prefix key through to the pane.
    SendPrefix,
    /// Reload the configuration, from this file or the default one.
    SourceFile(Option<PathBuf>),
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
            table.insert(Key::plain(KeyCode::Char(c)), binding);
        }
        for (digit, n) in ('0'..='9').zip(0u32..) {
            let binding = Binding::SelectWindow(WindowTarget::Index(n));
            table.insert(Key::plain(KeyCode::Char(digit)), binding);
        }
        let directions = [
            Direction::Up,
            Direction::Down,
            Direction::Left,
            Direction::Right,
        ];
        for dir in directions {
            let towards = Binding::SelectPane(PaneTarget::Towards(dir));
            let arrow = |mods| Key {
                code: KeyCode::Arrow(dir),
                mods,
            };
            table.insert(arrow(Mods::default()), towards);
            table.insert(arrow(Mods::CTRL), Binding::ResizePane(dir, 1));
            table.insert(arrow(Mods::META), Binding::ResizePane(dir, 5));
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

/// The command `binding` stands for when `client` is looking at `focus`, or
/// `None` for bindings the key handler deals with itself.
pub(crate) fn command_for(binding: &Binding, client: ClientId, focus: Focus) -> Option<Command> {
    let command = match *binding {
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
        Binding::SendPrefix | Binding::SourceFile(_) => return None,
    };
    Some(command)
}

#[cfg(test)]
mod tests;
