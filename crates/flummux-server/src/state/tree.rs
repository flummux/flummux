//! `choose-tree` on a client: opening its tree and closing it.

use crate::command::{Actor, CommandError, Outcome, TreeOptions};
use crate::floating::tree::{Item, Tree, TreeView};
use crate::floating::{Content, Ending, Float, Opener};
use crate::model::ClientId;
use crate::state::State;

mod rows;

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
