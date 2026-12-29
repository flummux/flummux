//! `choose-tree`'s tree: the items it lists, which of them show, and the
//! selection the person moves with keys and the mouse. Pure: the state gives
//! it the items in tree order on every frame, key and mouse event, so none of
//! a tree's is ever stale. A list of agents, whose lines move by themselves,
//! instead keeps the items as they were last drawn, for keys and the mouse to
//! act on what the person saw.

use std::collections::{HashMap, HashSet};

use flummux_protocol::Size;

use crate::command::{Actor, Direction, TreeOptions};
use crate::floating::BoxMouse;
use crate::keys::{Key, KeyCode, Mods};
use crate::model::{PaneId, SessionId, WindowId};
use crate::render::Glyphs;

pub(crate) mod activity;
pub(crate) mod preview;

use activity::ActivityView;
use preview::{Preview, Split, Strip};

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
    /// The item it hangs off, `None` for a session and for a pane in a list of
    /// agents.
    pub(crate) parent: Option<Item>,
    /// Whether no later item hangs off the same parent.
    pub(crate) last: bool,
    /// Whether any item hangs off this one.
    pub(crate) children: bool,
    /// Whether it is the active window of its session or the active pane of
    /// its window.
    pub(crate) active: bool,
}

/// The nodes of `items`, each an item and its parent, given in tree order:
/// every item after its parent and before its parent's next sibling. None is
/// marked active.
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
                active: false,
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
    /// The person asked what the agents of this item, the selected one, did.
    Activity(Item),
    /// The person closed the tree without choosing.
    Quit,
}

/// What a key asks of the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Move(Move),
    Unfold,
    Fold,
    UnfoldAll,
    FoldAll,
    Choose,
    Shortcut(usize),
    Preview,
    ShiftLeft,
    ShiftRight,
    Activity,
    Quit,
}

/// Where a key moves the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
}

impl Move {
    /// The line it goes to from line `at`, stopping at the first line and at
    /// line `last`, where a page is `rows` lines.
    fn stopping(self, at: usize, last: usize, rows: usize) -> usize {
        match self {
            Move::Up => at.saturating_sub(1),
            Move::Down => (at + 1).min(last),
            Move::PageUp => at.saturating_sub(rows),
            Move::PageDown => (at + rows).min(last),
            Move::First => 0,
            Move::Last => last,
        }
    }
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
        KeyCode::Arrow(Direction::Up) | KeyCode::Char('k' | '\x10') => Action::Move(Move::Up),
        KeyCode::Arrow(Direction::Down) | KeyCode::Char('j' | '\x0e') => Action::Move(Move::Down),
        KeyCode::PageUp => Action::Move(Move::PageUp),
        KeyCode::PageDown => Action::Move(Move::PageDown),
        KeyCode::Home | KeyCode::Char('g') => Action::Move(Move::First),
        KeyCode::End | KeyCode::Char('G') => Action::Move(Move::Last),
        KeyCode::Arrow(Direction::Right) | KeyCode::Char('l' | '+') => Action::Unfold,
        KeyCode::Arrow(Direction::Left) | KeyCode::Char('h' | '-') => Action::Fold,
        KeyCode::Char('\r') => Action::Choose,
        KeyCode::Char('v') => Action::Preview,
        KeyCode::Char('<') => Action::ShiftLeft,
        KeyCode::Char('>') => Action::ShiftRight,
        KeyCode::Char('a') => Action::Activity,
        KeyCode::Escape | KeyCode::Char('q' | '\x07') => Action::Quit,
        _ => return shortcut_index(key).map(Action::Shortcut),
    })
}

/// What the person sees of the tree: which items are folded, which is
/// selected, which line is at the top of the screen, and the preview.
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
    /// What shows under the list while there is room for it.
    preview: Preview,
    /// How far the columns of the preview of this item, the selected one, are
    /// shifted to the right. The ends that hold it back depend on the width,
    /// so it can be past them after a resize.
    shift: (Item, isize),
}

impl TreeView {
    /// A view that folds by `collapsed` and selects `selected`, with no
    /// preview.
    pub(crate) fn new(collapsed: Collapsed, selected: Item) -> TreeView {
        TreeView {
            collapsed,
            toggled: HashSet::new(),
            selected,
            at: 0,
            top: 0,
            preview: Preview::Off,
            shift: (selected, 0),
        }
    }

    /// This view with `preview` under its list.
    pub(crate) fn with_preview(self, preview: Preview) -> TreeView {
        TreeView { preview, ..self }
    }

    /// The selected item.
    pub(crate) fn selected(&self) -> Item {
        self.selected
    }

    /// How a panel body of size `body` is shared between the list of `lines`
    /// lines and the preview.
    pub(crate) fn split(&self, lines: usize, body: Size) -> Split {
        preview::split(self.preview, lines, body)
    }

    /// The columns of a preview `cols` wide: the children of the selected
    /// session or window among `nodes`, or the selected pane alone.
    pub(crate) fn strip(&self, nodes: &[Node], cols: u16) -> Strip {
        self.strip_shifted(nodes, cols, self.shift.1)
    }

    /// The columns [`TreeView::strip`] would give if they were shifted by
    /// `shift`.
    fn strip_shifted(&self, nodes: &[Node], cols: u16, shift: isize) -> Strip {
        if matches!(self.selected, Item::Pane(_)) {
            return preview::strip(1, 0, 0, cols);
        }
        let children: Vec<&Node> = nodes
            .iter()
            .filter(|node| node.parent == Some(self.selected))
            .collect();
        let active = children.iter().position(|node| node.active).unwrap_or(0);
        preview::strip(children.len(), active, shift, cols)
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

    /// Settles the view on `nodes` for a panel body of size `body` and gives
    /// its lines. The selection stays on its item; when a fold hides it, it
    /// moves to its nearest visible ancestor, and when the item is gone, to
    /// the line it was on, or the last line. The top line moves so that the
    /// selection shows in the rows of the list. The preview of a new
    /// selection is not shifted.
    pub(crate) fn settle(&mut self, nodes: &[Node], body: Size) -> Vec<Line> {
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
        if self.shift.0 != self.selected {
            self.shift = (self.selected, 0);
        }
        let rows = self.split(lines.len(), body).list.max(1);
        self.top = self
            .top
            .min(self.at)
            .max((self.at + 1).saturating_sub(rows))
            .min((last + 1).saturating_sub(rows));
        lines
    }

    /// Acts on `key` typed in a tree of `nodes` in a panel body of size `body`.
    /// A shortcut chooses its line only while that line is on the screen. The
    /// keys of the preview do nothing in a body too small for one.
    pub(crate) fn press(&mut self, key: Key, nodes: &[Node], body: Size) -> Press {
        let lines = self.settle(nodes, body);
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
        let split = self.split(lines.len(), body);
        let rows = split.list.max(1);
        match action {
            Action::Move(to) => self.select(self.line_at(to, last, rows), &lines),
            Action::Choose => return Press::Choose(self.selected),
            Action::Activity => return Press::Activity(self.selected),
            Action::Shortcut(index) => {
                return lines
                    .get(index)
                    .filter(|_| (self.top..self.top + rows).contains(&index))
                    .map_or(Press::Ignored, |line| Press::Choose(line.node.item));
            }
            Action::Unfold | Action::Fold => {
                self.fold(&lines[self.at], action == Action::Fold);
            }
            Action::UnfoldAll | Action::FoldAll => {
                self.fold_all(action == Action::FoldAll);
            }
            Action::Preview if preview::has_room(body) => self.preview = self.preview.next(),
            Action::ShiftLeft => self.shift_by(-1, nodes, split),
            Action::ShiftRight => self.shift_by(1, nodes, split),
            Action::Preview | Action::Quit => {}
        }
        self.settle(nodes, body);
        self.changed_from(&before)
    }

    /// The line the selection goes to by `to`, in a tree whose last line is
    /// `last` and whose list has `rows` rows.
    fn line_at(&self, to: Move, last: usize, rows: usize) -> usize {
        match to {
            Move::Up if self.at == 0 => last,
            Move::Down if self.at == last => 0,
            _ => to.stopping(self.at, last, rows),
        }
    }

    /// Shifts the columns of the preview of `split`, if it has one, by `by`
    /// from where they are now, unless that is an end.
    fn shift_by(&mut self, by: isize, nodes: &[Node], split: Split) {
        let Some(size) = split.preview else {
            return;
        };
        let now = self.strip(nodes, size.cols).shift;
        let shifted = self.strip_shifted(nodes, size.cols, now + by).shift;
        if shifted != now {
            self.shift.1 = shifted;
        }
    }

    /// Acts on `input`, the mouse in a tree of `nodes` in a panel body of
    /// size `body`: a turn of the wheel moves the selection a line, stopping at
    /// the ends, and a press selects the line on its row of the list, if
    /// there is one. It never chooses.
    pub(crate) fn point(&mut self, input: BoxMouse, nodes: &[Node], body: Size) -> Press {
        let lines = self.settle(nodes, body);
        let target = match input {
            BoxMouse::Wheel { back: true } => self.at.saturating_sub(1),
            BoxMouse::Wheel { back: false } => self.at + 1,
            BoxMouse::Press { row } if row >= self.split(lines.len(), body).list => {
                return Press::Ignored;
            }
            BoxMouse::Press { row } => self.top + row,
        };
        if target >= lines.len() {
            return Press::Ignored;
        }
        let before = self.clone();
        self.select(target, &lines);
        self.settle(nodes, body);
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
    /// The panes the last frame previewed, each with its
    /// [`Pane::revision`](crate::model::Pane::revision) then; none while no
    /// preview is on show.
    pub(crate) previewed: Vec<(PaneId, u64)>,
    /// The nodes a list of agents was last drawn from, or opened with; none
    /// for a tree.
    pub(crate) drawn: Vec<Node>,
    /// The view of what the agents of a pane did, while it shows in place of
    /// the list. The list below it keeps its selection.
    pub(crate) activity: Option<ActivityView>,
}

impl Tree {
    /// A tree opened by `actor` with `options`, on `selected`.
    pub(crate) fn new(options: TreeOptions, actor: Actor, selected: Item) -> Tree {
        Tree {
            view: TreeView::new(options.collapsed, selected).with_preview(options.preview),
            options,
            actor,
            previewed: Vec::new(),
            drawn: Vec::new(),
            activity: None,
        }
    }
}

#[cfg(test)]
mod tests;
