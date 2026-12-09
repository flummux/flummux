//! `choose-tree` on a client: opening its tree, the keys it takes, and
//! closing it.

use crate::bindings::TableId;
use crate::command::{Actor, CommandError, Outcome, TreeOptions};
use crate::floating::tree::{Item, Press, Tree, TreeView};
use crate::floating::{Content, Ending, Float, Opener};
use crate::keys::{InputAction, Key};
use crate::model::ClientId;
use crate::state::State;

mod rows;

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
    /// `action`, one of the actions of a read that held a paste when
    /// `pasted`. Keys after the prefix, and in a key table, pass, and so do
    /// focus reports; every other key goes to the tree, unless the read held
    /// a paste, when it is swallowed. Bytes for the pane and the mouse are
    /// swallowed. A paste is left to the box rules, which swallow it whole.
    pub(crate) fn tree_takes(
        &mut self,
        client: ClientId,
        action: &InputAction,
        pasted: bool,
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
            InputAction::Key { key, .. } if !pasted => self.press_tree(client, key),
            InputAction::Key { .. } | InputAction::Mouse(_) | InputAction::Forward(_) => {
                TreeTake::Taken
            }
        }
    }

    /// Acts on `key` typed into the tree on `client`'s screen.
    fn press_tree(&mut self, client: ClientId, key: Key) -> TreeTake {
        let nodes = tree_nodes(&self.tree_rows());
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
                self.end_shown_float(client, Ending::Dismissed);
                TreeTake::Taken
            }
            Press::Choose(item) => {
                let choice = Choice {
                    item,
                    options: tree.options.clone(),
                    actor: tree.actor,
                };
                self.end_shown_float(client, Ending::Answered(key));
                TreeTake::Chose(choice)
            }
        }
    }

    /// Tells `client` on its message row that its tree did not fit its
    /// screen; any other ending needs nothing.
    pub(in crate::state) fn tree_ended(&mut self, client: ClientId, ending: Ending) {
        if ending != Ending::CannotShow {
            tracing::debug!(%client, %ending, "tree closed");
            return;
        }
        if let Err(err) = self.show_on_row(client, TOO_SMALL.to_owned()) {
            tracing::debug!(%client, %err, "no room to say a tree cannot show");
        }
    }
}

#[cfg(test)]
mod tests;
