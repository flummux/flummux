//! `choose-tree`'s tree: the items it lists, which of them show, and the
//! selection the person moves with keys and the mouse. Pure: the state gives
//! it the items in tree order on every frame, key and mouse event, so it
//! never holds a stale one.

use std::collections::{HashMap, HashSet};

use crate::command::{Actor, Direction, TreeOptions};
use crate::floating::BoxMouse;
use crate::keys::{Key, KeyCode, Mods};
use crate::model::{PaneId, SessionId, WindowId};
use crate::render::Glyphs;

pub(crate) mod preview;

/// One thing the tree lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Item {
    /// A session.
    Session(SessionId),
    /// A window.
    Window(WindowId),
    /// A pane.
    Pane(PaneId),
}

impl Item {
    /// The item's id as a target: `$N`, `@N` or `%N`.
    pub(crate) fn target(self) -> String {
        match self {
            Item::Session(id) => id.to_string(),
            Item::Window(id) => id.to_string(),
            Item::Pane(id) => id.to_string(),
        }
    }

    /// How deep the item sits: 0 for a session, 1 for a window, 2 for a
    /// pane.
    pub(crate) fn depth(self) -> usize {
        match self {
            Item::Session(_) => 0,
            Item::Window(_) => 1,
            Item::Pane(_) => 2,
        }
    }
}

/// An item in its place in the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Node {
    /// The item.
    pub(crate) item: Item,
    /// The item it hangs off, `None` for a session.
    pub(crate) parent: Option<Item>,
    /// Whether no later item hangs off the same parent.
    pub(crate) last: bool,
    /// Whether any item hangs off this one.
    pub(crate) children: bool,
}

/// The nodes of `items`, each an item and its parent, given in tree order:
/// every item after its parent and before its parent's next sibling.
pub(crate) fn nodes(items: &[(Item, Option<Item>)]) -> Vec<Node> {
    items
        .iter()
        .enumerate()
        .map(|(at, &(item, parent))| {
            let later = &items[at + 1..];
            Node {
                item,
                parent,
                last: later
                    .iter()
                    .take_while(|(next, _)| next.depth() >= item.depth())
                    .all(|(_, next_parent)| *next_parent != parent),
                children: later.first().is_some_and(|(_, p)| *p == Some(item)),
            }
        })
        .collect()
}

/// Which items a tree opens with folded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Collapsed {
    /// None: everything shows.
    Nothing,
    /// Sessions, and windows too, so only sessions show (`-s`).
    Sessions,
    /// Windows, so sessions and their windows show (`-w`).
    Windows,
}

/// A node as the tree shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    /// The node.
    pub(crate) node: Node,
    /// Whether its children show.
    pub(crate) expanded: bool,
    /// For each ancestor below the sessions, shallowest first, whether it
    /// has a later sibling, so that a rail continues down past this line.
    pub(crate) rails: Vec<bool>,
}

impl Line {
    /// What the line starts with, before the item's name: the branches,
    /// then `+ ` for a folded item with children or `- ` for an unfolded
    /// one.
    pub(crate) fn prefix(&self, glyphs: &Glyphs) -> String {
        let mut prefix: String = self
            .rails
            .iter()
            .map(|&rail| if rail { glyphs.rail } else { glyphs.gap })
            .collect();
        if self.node.parent.is_some() {
            prefix.push_str(if self.node.last {
                glyphs.corner
            } else {
                glyphs.tee
            });
        }
        if self.node.children {
            prefix.push_str(if self.expanded { "- " } else { "+ " });
        }
        prefix
    }
}

/// What a key or the mouse did to the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Press {
    /// The view changed and is drawn again.
    Redraw,
    /// It changed nothing.
    Ignored,
    /// The person chose this item.
    Choose(Item),
    /// The person closed the tree without choosing.
    Quit,
}

/// What a key asks of the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
    Unfold,
    Fold,
    UnfoldAll,
    FoldAll,
    Choose,
    Shortcut(usize),
    Quit,
}

/// How many lines have a shortcut key.
const SHORTCUTS: usize = 36;

/// The key that chooses line `index` at once: `0` to `9`, then `M-a` to
/// `M-z`; `None` past those.
pub(crate) fn shortcut(index: usize) -> Option<Key> {
    let (base, offset, mods) = match index {
        0..=9 => (b'0', index, Mods::default()),
        10..SHORTCUTS => (b'a', index - 10, Mods::META),
        _ => return None,
    };
    let byte = base + u8::try_from(offset).ok()?;
    Some(Key {
        code: KeyCode::Char(char::from(byte)),
        mods,
    })
}

/// The label line `index` starts with, `(0) ` to `(M-z) `, if it has a
/// shortcut.
pub(crate) fn shortcut_label(index: usize) -> Option<String> {
    shortcut(index).map(|key| format!("({key}) "))
}

/// The line `key` chooses at once, if it is a shortcut.
fn shortcut_index(key: Key) -> Option<usize> {
    (0..SHORTCUTS).find(|&index| shortcut(index) == Some(key))
}

/// The action `key` asks for, if any.
fn action(key: Key) -> Option<Action> {
    if key.mods == Mods::META {
        return match key.code {
            KeyCode::Char('+') => Some(Action::UnfoldAll),
            KeyCode::Char('-') => Some(Action::FoldAll),
            _ => shortcut_index(key).map(Action::Shortcut),
        };
    }
    if key.mods != Mods::default() {
        return None;
    }
    Some(match key.code {
        KeyCode::Arrow(Direction::Up) | KeyCode::Char('k' | '\x10') => Action::Up,
        KeyCode::Arrow(Direction::Down) | KeyCode::Char('j' | '\x0e') => Action::Down,
        KeyCode::PageUp => Action::PageUp,
        KeyCode::PageDown => Action::PageDown,
        KeyCode::Home | KeyCode::Char('g') => Action::First,
        KeyCode::End | KeyCode::Char('G') => Action::Last,
        KeyCode::Arrow(Direction::Right) | KeyCode::Char('l' | '+') => Action::Unfold,
        KeyCode::Arrow(Direction::Left) | KeyCode::Char('h' | '-') => Action::Fold,
        KeyCode::Char('\r') => Action::Choose,
        KeyCode::Escape | KeyCode::Char('q' | '\x07') => Action::Quit,
        _ => return shortcut_index(key).map(Action::Shortcut),
    })
}

/// What the person sees of the tree: which items are folded, which is
/// selected, and which line is at the top of the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TreeView {
    /// Which items are folded unless toggled.
    collapsed: Collapsed,
    /// The items folded or unfolded against `collapsed`.
    toggled: HashSet<Item>,
    /// The selected item.
    selected: Item,
    /// The line the selected item was last on, where the selection stays
    /// when the item is gone.
    at: usize,
    /// The line at the top of the screen.
    top: usize,
}

impl TreeView {
    /// A view that folds by `collapsed` and selects `selected`.
    pub(crate) fn new(collapsed: Collapsed, selected: Item) -> TreeView {
        TreeView {
            collapsed,
            toggled: HashSet::new(),
            selected,
            at: 0,
            top: 0,
        }
    }

    /// The line of the selected item.
    pub(crate) fn selected_at(&self) -> usize {
        self.at
    }

    /// The line at the top of the screen.
    pub(crate) fn top(&self) -> usize {
        self.top
    }

    /// Whether `item`'s children show.
    fn expanded(&self, item: Item) -> bool {
        let unfolded = match (self.collapsed, item) {
            (Collapsed::Nothing, _) | (_, Item::Pane(_)) => true,
            (Collapsed::Sessions, _) => false,
            (Collapsed::Windows, item) => matches!(item, Item::Session(_)),
        };
        unfolded != self.toggled.contains(&item)
    }

    /// The lines of the nodes whose ancestors all show their children.
    pub(crate) fn lines(&self, nodes: &[Node]) -> Vec<Line> {
        let mut open: HashMap<Item, Vec<bool>> = HashMap::new();
        let mut lines = Vec::new();
        for node in nodes {
            let rails = match node.parent {
                None => Vec::new(),
                Some(parent) => match open.get(&parent) {
                    Some(rails) => rails.clone(),
                    None => continue,
                },
            };
            let expanded = self.expanded(node.item);
            if expanded {
                let mut below = rails.clone();
                if node.parent.is_some() {
                    below.push(!node.last);
                }
                open.insert(node.item, below);
            }
            lines.push(Line {
                node: *node,
                expanded,
                rails,
            });
        }
        lines
    }

    /// Settles the view on `nodes` for a screen of `rows` lines and gives
    /// its lines. The selection stays on its item; when a fold hides it, it
    /// moves to its nearest visible ancestor, and when the item is gone, to
    /// the line it was on, or the last line. The top line moves so that the
    /// selection shows.
    pub(crate) fn settle(&mut self, nodes: &[Node], rows: usize) -> Vec<Line> {
        self.toggled
            .retain(|item| nodes.iter().any(|node| node.item == *item));
        let lines = self.lines(nodes);
        let Some(last) = lines.len().checked_sub(1) else {
            (self.at, self.top) = (0, 0);
            return lines;
        };
        let at_item = |item: Item| lines.iter().position(|line| line.node.item == item);
        let mut ancestor = Some(self.selected);
        let found = loop {
            match ancestor {
                None => break None,
                Some(item) => match at_item(item) {
                    Some(at) => break Some(at),
                    None => {
                        ancestor = nodes
                            .iter()
                            .find(|node| node.item == item)
                            .and_then(|node| node.parent);
                    }
                },
            }
        };
        self.at = found.unwrap_or(self.at.min(last));
        self.selected = lines[self.at].node.item;
        let rows = rows.max(1);
        self.top = self
            .top
            .min(self.at)
            .max((self.at + 1).saturating_sub(rows))
            .min((last + 1).saturating_sub(rows));
        lines
    }

    /// Acts on `key` typed in a tree of `nodes` on a screen of `rows` lines.
    /// A shortcut chooses its line only while that line is on the screen.
    pub(crate) fn press(&mut self, key: Key, nodes: &[Node], rows: usize) -> Press {
        let lines = self.settle(nodes, rows);
        let Some(action) = action(key) else {
            return Press::Ignored;
        };
        if action == Action::Quit {
            return Press::Quit;
        }
        let Some(last) = lines.len().checked_sub(1) else {
            return Press::Ignored;
        };
        let before = self.clone();
        let rows = rows.max(1);
        let target = match action {
            Action::Up => Some(self.at.checked_sub(1).unwrap_or(last)),
            Action::Down => Some(if self.at == last { 0 } else { self.at + 1 }),
            Action::PageUp => Some(self.at.saturating_sub(rows)),
            Action::PageDown => Some((self.at + rows).min(last)),
            Action::First => Some(0),
            Action::Last => Some(last),
            Action::Choose => return Press::Choose(self.selected),
            Action::Shortcut(index) => {
                return lines
                    .get(index)
                    .filter(|_| (self.top..self.top + rows).contains(&index))
                    .map_or(Press::Ignored, |line| Press::Choose(line.node.item));
            }
            Action::Unfold | Action::Fold => {
                self.fold(&lines[self.at], action == Action::Fold);
                None
            }
            Action::UnfoldAll | Action::FoldAll => {
                self.fold_all(action == Action::FoldAll);
                None
            }
            Action::Quit => None,
        };
        if let Some(target) = target {
            self.select(target, &lines);
        }
        self.settle(nodes, rows);
        self.changed_from(&before)
    }

    /// Acts on `input`, the mouse in a tree of `nodes` on a screen of `rows`
    /// lines: a turn of the wheel moves the selection a line, stopping at
    /// the ends, and a press selects the line on its row, if there is one.
    /// It never chooses.
    pub(crate) fn point(&mut self, input: BoxMouse, nodes: &[Node], rows: usize) -> Press {
        let lines = self.settle(nodes, rows);
        let target = match input {
            BoxMouse::Wheel { back: true } => self.at.saturating_sub(1),
            BoxMouse::Wheel { back: false } => self.at + 1,
            BoxMouse::Press { row } => self.top + row,
        };
        if target >= lines.len() {
            return Press::Ignored;
        }
        let before = self.clone();
        self.select(target, &lines);
        self.settle(nodes, rows);
        self.changed_from(&before)
    }

    /// Selects line `at` of `lines`.
    fn select(&mut self, at: usize, lines: &[Line]) {
        self.at = at;
        self.selected = lines[at].node.item;
    }

    /// What was done to the view, which was `before`.
    fn changed_from(&self, before: &TreeView) -> Press {
        if self == before {
            Press::Ignored
        } else {
            Press::Redraw
        }
    }

    /// Folds (`fold`) or unfolds the selected `line`. Folding a line that
    /// shows no children instead selects its parent.
    fn fold(&mut self, line: &Line, fold: bool) {
        if fold && !(line.expanded && line.node.children) {
            if let Some(parent) = line.node.parent {
                self.selected = parent;
            }
        } else if line.node.children && line.expanded == fold {
            let item = line.node.item;
            if !self.toggled.remove(&item) {
                self.toggled.insert(item);
            }
        }
    }

    /// Folds every item to the sessions (`fold`), or unfolds every item.
    fn fold_all(&mut self, fold: bool) {
        self.collapsed = if fold {
            Collapsed::Sessions
        } else {
            Collapsed::Nothing
        };
        self.toggled.clear();
    }
}

/// A tree on a client's screen: what the person sees of it, what it opened
/// with, and who opened it, whom a choice runs as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tree {
    /// What the person sees.
    pub(crate) view: TreeView,
    /// What it opened with.
    pub(crate) options: TreeOptions,
    /// Who opened it.
    pub(crate) actor: Actor,
}

#[cfg(test)]
mod tests;
