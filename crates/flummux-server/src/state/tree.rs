//! `choose-tree` on a client: opening its tree, the keys and the mouse it
//! takes, and closing it.

use flummux_protocol::Size;

use crate::bindings::TableId;
use crate::command::{
    Actor, Command, CommandError, Outcome, PaneTarget, TreeOptions, WindowTarget,
};
use crate::floating::tree::{Item, Node, Press, Tree, TreeView};
use crate::floating::{
    Body, BoxMouse, BoxSize, Content, Ending, Float, KeyRule, Layer, Opener, ReadSoFar,
};
use crate::keys::{InputAction, Key};
use crate::model::{ClientId, PaneId, SessionId, WindowId};
use crate::state::State;

mod activity;
mod choice;
mod preview;
mod rows;

pub(super) use rows::Listings;
use rows::{Shown, tree_nodes};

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

/// What the boxes on a client's screen did with an input action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BoxTake {
    /// Nothing: the action goes on as if no box were up.
    Pass,
    /// A box took the action, or it is a paste swallowed because a box or
    /// the pane numbers were up when it began: it does nothing else.
    Taken,
    /// A tree took the key that chose this line, and closed.
    Chose(Choice),
}

/// The title on the tree's frame.
const TREE_TITLE: &str = "choose-tree";
/// The footer on the tree's frame.
const TREE_FOOTER: &str = "Enter chooses, q quits";
/// The footer on the frame of a list of agents.
const AGENTS_FOOTER: &str = "Enter chooses, a activity, q quits";

impl State {
    /// Opens a tree on `client` with `options`, opened by `actor`, in place
    /// of any tree it has. It opens on the client's active pane; a list of
    /// agents without that pane opens on its first line.
    ///
    /// # Errors
    ///
    /// [`CommandError::ClientNotFound`] if `client` is unknown or attached
    /// to nothing, and [`CommandError::NoAgentRunning`] for a list of agents
    /// while no agent runs in a pane. A tree already open stays then.
    pub(in crate::state) fn choose_tree(
        &mut self,
        actor: &Actor,
        client: ClientId,
        options: TreeOptions,
    ) -> Result<Outcome, CommandError> {
        let focus = self
            .focus(client)
            .ok_or(CommandError::ClientNotFound(client))?;
        let mut selected = Item::Pane(focus.pane);
        let mut drawn = Vec::new();
        let mut footer = TREE_FOOTER;
        if options.agents {
            footer = AGENTS_FOOTER;
            drawn = tree_nodes(&self.tree_rows(Shown::by(&options)));
            let first = drawn.first().ok_or(CommandError::NoAgentRunning)?;
            if drawn.iter().all(|node| node.item != selected) {
                selected = first.item;
            }
        }
        self.withdraw_float(client, |float| float.tree().is_some());
        let mut tree = Tree::new(options, *actor, selected);
        tree.drawn = drawn;
        let float = Float {
            body: Body::Tree {
                content: Content::new(TREE_TITLE, "", Some(footer)),
                tree: Box::new(tree),
            },
            keys: KeyRule::Unprefixed,
            mouse: true,
            size: BoxSize::Fill,
            layer: Layer::Tree,
            lasts: None,
            opener: Opener::Tree,
        };
        self.open_float(client, float);
        Ok(Outcome::TreeShown)
    }

    /// The tree on `client`'s screen, if it shows one.
    fn tree_on(&self, client: ClientId) -> Option<&Tree> {
        let shown = self.clients.get(&client)?.boxes.shown_tree()?;
        shown.float.tree()
    }

    /// What the tree on `client`'s screen does with `action`, one of the
    /// actions of `read`, when it is the one to take the client's keys
    /// ([`State::tree_has_keys`]). Keys after the prefix, and in a key table,
    /// pass; every other key goes to the tree, unless `read` held a paste or
    /// the key was typed just after a prompt or a question over the tree went,
    /// or the selected line of a list of agents
    /// ([`Boxes::tree_is_paused`](crate::floating::Boxes::tree_is_paused)),
    /// when it is swallowed. Bytes for the pane are swallowed. Pastes and
    /// focus reports are not a tree's, and its mouse, which never pauses, is
    /// for [`State::mouse_in_box`]. A key that closes the tree does nothing
    /// else; the keys after it act on what is there then.
    pub(crate) fn tree_takes(
        &mut self,
        client: ClientId,
        action: &InputAction,
        read: ReadSoFar,
    ) -> BoxTake {
        let paused = self
            .clients
            .get(&client)
            .is_some_and(|entry| entry.boxes.tree_is_paused(read.at));
        match *action {
            InputAction::Paste { .. } | InputAction::Focus(_) | InputAction::Mouse(_) => {
                BoxTake::Pass
            }
            InputAction::Key { table, .. } if table != TableId::ROOT => BoxTake::Pass,
            InputAction::Key { key, .. } if !read.pasted && !paused => self.press_tree(client, key),
            InputAction::Key { .. } | InputAction::Forward(_) => BoxTake::Taken,
        }
    }

    /// Acts on `key`, typed into the tree on `client`'s screen: it moves the
    /// selection, folds a line, opens the view of what the agents of a line of
    /// a list of agents did, or ends the tree, quitting it or choosing a line.
    /// While that view is up, it takes the key instead.
    fn press_tree(&mut self, client: ClientId, key: Key) -> BoxTake {
        if let Some(taken) = self.press_activity(client, key) {
            return taken;
        }
        let pressed = self.act_on_tree(client, |view, nodes, body| view.press(key, nodes, body));
        match pressed {
            None => BoxTake::Pass,
            Some(Press::Ignored | Press::Redraw) => BoxTake::Taken,
            Some(Press::Activity(item)) => {
                let agents = self.tree_on(client).is_some_and(|t| t.options.agents);
                if let (true, Item::Pane(pane)) = (agents, item) {
                    self.open_activity(client, pane);
                }
                BoxTake::Taken
            }
            Some(Press::Quit) => {
                self.end_shown_float(client, Ending::Dismissed);
                BoxTake::Taken
            }
            Some(Press::Choose(item)) => {
                let Some(tree) = self.tree_on(client) else {
                    return BoxTake::Pass;
                };
                let choice = Choice {
                    item,
                    options: tree.options.clone(),
                    actor: tree.actor,
                };
                self.end_shown_float(client, Ending::Answered(key));
                BoxTake::Chose(choice)
            }
        }
    }

    /// Moves the selection of the tree on `client`'s screen as `input`, the
    /// mouse in it, asks. The view of what agents did takes the mouse instead
    /// while it is up.
    pub(in crate::state) fn point_in_tree(&mut self, client: ClientId, input: BoxMouse) {
        if self.point_in_activity(client, input).is_some() {
            return;
        }
        self.act_on_tree(client, |view, nodes, body| view.point(input, nodes, body));
    }

    /// Runs `act` on the view of the tree on `client`'s screen, given the
    /// tree's nodes and the size of its panel's body, and has the client
    /// redrawn if that changed the view. `None` if it shows no tree. The nodes
    /// are those of now, but in a list of agents those last drawn: its lines
    /// move by themselves, and a key acts on the line the person saw.
    fn act_on_tree(
        &mut self,
        client: ClientId,
        act: impl FnOnce(&mut TreeView, &[Node], Size) -> Press,
    ) -> Option<Press> {
        let tree = self.tree_on(client)?;
        let nodes = if tree.options.agents {
            tree.drawn.clone()
        } else {
            tree_nodes(&self.tree_rows(Shown::default()))
        };
        let boxes = &mut self.clients.get_mut(&client)?.boxes;
        let body = boxes.shown_tree()?.panel.body_size();
        let done = act(&mut boxes.shown_tree_mut()?.view, &nodes, body);
        if done == Press::Redraw {
            self.redraw_client(client);
        }
        Some(done)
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
        let mut steps: Vec<Command> = self.move_to_session(client, session).into_iter().collect();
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

    /// Tells `client` in a message that its tree did not fit its
    /// screen, or could not join a full queue; any other
    /// ending needs nothing.
    pub(in crate::state) fn tree_ended(&mut self, client: ClientId, ending: &Ending) {
        if !self.tell_why_it_closed(client, ending, "choose-tree") {
            tracing::debug!(%client, %ending, "tree closed");
        }
    }
}

#[cfg(test)]
mod tests;
