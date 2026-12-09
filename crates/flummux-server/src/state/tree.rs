//! `choose-tree` on a client: opening its tree, the keys it takes, and
//! closing it.

use crate::bindings::TableId;
use crate::command::{
    Actor, Command, CommandError, Outcome, PaneTarget, TreeOptions, WindowTarget,
};
use crate::floating::tree::{Item, Press, Tree, TreeView};
use crate::floating::{Content, Ending, Float, Opener, ReadSoFar};
use crate::keys::{InputAction, Key};
use crate::model::{ClientId, PaneId, SessionId, WindowId};
use crate::state::State;

mod rows;

pub(super) use rows::TreeRow;
use rows::tree_nodes;

/// A line chosen in a tree: what it lists, and what the tree opened with
/// and who opened it, which say what choosing it runs and as whom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    /// The item chosen.
    pub(crate) item: Item,
    /// What the tree opened with.
    pub(crate) options: TreeOptions,
    /// Who opened the tree.
    pub(crate) actor: Actor,
}

/// What a tree did with an input action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TreeTake {
    /// No tree is on the client's screen, or the action is a paste, which
    /// the box rules judge.
    NotTree,
    /// The tree lets the action go on as if it were not up.
    Pass,
    /// The tree took the action, which does nothing else.
    Taken,
    /// The tree took the key that chose this line, and closed.
    Chose(Choice),
}

/// The title on the tree's frame.
const TREE_TITLE: &str = "choose-tree";
/// The footer on the tree's frame.
const TREE_FOOTER: &str = "Enter chooses, q quits";
/// What a client too small for a tree is told.
const TOO_SMALL: &str = "the screen is too small for choose-tree";
/// What a client whose queue is full of boxes that ask is told.
const QUEUE_FULL: &str = "too many boxes are waiting for choose-tree";

impl State {
    /// Opens a tree on `client` with `options`, opened by `actor`, in place
    /// of any tree it shows or holds waiting. It opens on the client's
    /// active pane.
    ///
    /// # Errors
    ///
    /// [`CommandError::ClientNotFound`] if `client` is unknown or attached
    /// to nothing.
    pub(in crate::state) fn choose_tree(
        &mut self,
        actor: &Actor,
        client: ClientId,
        options: TreeOptions,
    ) -> Result<Outcome, CommandError> {
        let focus = self
            .focus(client)
            .ok_or(CommandError::ClientNotFound(client))?;
        self.withdraw_float(client, |float| float.tree.is_some());
        let tree = Tree {
            view: TreeView::new(options.collapsed(), Item::Pane(focus.pane)),
            options,
            actor: *actor,
        };
        let float = Float {
            content: Content::new(TREE_TITLE, "", Some(TREE_FOOTER)),
            keys: Vec::new(),
            lasts: None,
            opener: Opener::Tree,
            entry: None,
            tree: Some(Box::new(tree)),
        };
        self.open_float(client, float);
        Ok(Outcome::TreeShown)
    }

    /// What the tree on `client`'s screen, if it shows one, does with
    /// `action`, one of the actions of `read`. Keys after the prefix, and in
    /// a key table, pass, and so do focus reports; every other key goes to
    /// the tree, unless the read held a paste, when it is swallowed. Bytes
    /// for the pane and the mouse are swallowed. A paste is left to the box
    /// rules, which swallow it whole. A key that closes the tree ends it as
    /// [`State::end_float_by_key`] ends a box that takes every key typed, so
    /// the rest of its read is swallowed.
    pub(crate) fn tree_takes(
        &mut self,
        client: ClientId,
        action: &InputAction,
        read: &mut ReadSoFar,
    ) -> TreeTake {
        let shows_tree = self
            .clients
            .get(&client)
            .is_some_and(|entry| entry.floats.shows_tree());
        if !shows_tree {
            return TreeTake::NotTree;
        }
        match *action {
            InputAction::Paste { .. } => TreeTake::NotTree,
            InputAction::Focus(_) => TreeTake::Pass,
            InputAction::Key { table, .. } if table != TableId::ROOT => TreeTake::Pass,
            InputAction::Key { key, .. } if !read.pasted => self.press_tree(client, key, read),
            InputAction::Key { .. } | InputAction::Mouse(_) | InputAction::Forward(_) => {
                TreeTake::Taken
            }
        }
    }

    /// Acts on `key`, one of the keys of `read`, typed into the tree on
    /// `client`'s screen.
    fn press_tree(&mut self, client: ClientId, key: Key, read: &mut ReadSoFar) -> TreeTake {
        let nodes = tree_nodes(&self.tree_rows(false));
        let Some(floats) = self.clients.get_mut(&client).map(|entry| &mut entry.floats) else {
            return TreeTake::NotTree;
        };
        let Some(rows) = floats.shown().map(|shown| shown.panel.body_size().rows) else {
            return TreeTake::NotTree;
        };
        let Some(tree) = floats.shown_tree_mut() else {
            return TreeTake::NotTree;
        };
        match tree.view.press(key, &nodes, usize::from(rows)) {
            Press::Ignored => TreeTake::Taken,
            Press::Redraw => {
                self.redraw_client(client);
                TreeTake::Taken
            }
            Press::Quit => {
                self.end_float_by_key(client, Ending::Dismissed, read, true);
                TreeTake::Taken
            }
            Press::Choose(item) => {
                let choice = Choice {
                    item,
                    options: tree.options.clone(),
                    actor: tree.actor,
                };
                self.end_float_by_key(client, Ending::Answered(key), read, true);
                TreeTake::Chose(choice)
            }
        }
    }

    /// The commands that take `client` to `item`, in order: to its
    /// session, then to its window, then to its pane, each left out where
    /// the client already is.
    ///
    /// # Errors
    ///
    /// [`CommandError::UnknownSession`], [`CommandError::WindowNotFound`] or
    /// [`CommandError::PaneNotFound`] if `item` does not exist.
    pub(crate) fn steps_to(
        &self,
        client: ClientId,
        item: Item,
    ) -> Result<Vec<Command>, CommandError> {
        let (session, window, pane) = self.place_of(item)?;
        let mut steps = Vec::new();
        let attached = self.clients.get(&client).and_then(|entry| entry.attached);
        if attached != Some(session) {
            steps.push(Command::AttachClient {
                client,
                target: Some(session.to_string()),
            });
        }
        let Some(window) = window else {
            return Ok(steps);
        };
        let found = self.session(session)?;
        if found.active != window {
            steps.push(Command::SelectWindow {
                session,
                target: WindowTarget::Id(window),
            });
        }
        let active = found.windows.get(&window).map(|w| w.active);
        if let Some(pane) = pane.filter(|&pane| active != Some(pane)) {
            steps.push(Command::SelectPane {
                window,
                origin: None,
                target: PaneTarget::Id(pane),
            });
        }
        Ok(steps)
    }

    /// The session `item` is in, and the window and pane it names, if it
    /// names one.
    fn place_of(
        &self,
        item: Item,
    ) -> Result<(SessionId, Option<WindowId>, Option<PaneId>), CommandError> {
        match item {
            Item::Session(session) => Ok((self.session(session)?.id, None, None)),
            Item::Window(window) => self
                .window_in_session(window)
                .map(|(session, _)| (session.id, Some(window), None))
                .ok_or(CommandError::WindowNotFound(window)),
            Item::Pane(pane) => self
                .locate(pane)
                .map(|loc| (loc.session, Some(loc.window), Some(pane)))
                .ok_or(CommandError::PaneNotFound(pane)),
        }
    }

    /// Tells `client` on its message row that its tree did not fit its
    /// screen, or could not join a queue full of boxes that ask; any other
    /// ending needs nothing.
    pub(in crate::state) fn tree_ended(&mut self, client: ClientId, ending: Ending) {
        let text = match ending {
            Ending::CannotShow => TOO_SMALL,
            Ending::Displaced => QUEUE_FULL,
            _ => {
                tracing::debug!(%client, %ending, "tree closed");
                return;
            }
        };
        if let Err(err) = self.show_on_row(client, text.to_owned()) {
            tracing::debug!(%client, %err, %ending, "no room to say why a tree closed");
        }
    }
}

#[cfg(test)]
mod tests;
