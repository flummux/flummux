//! Drawing `choose-tree`'s tree: the rows it lists, read fresh from the
//! state on every frame, and the lines they make.

use std::collections::{HashMap, HashSet};

use flummux_protocol::Cell;

use crate::command::{InSession, PaneFields, PaneRow, SessionRow, WindowRow};
use crate::floating::tree::{Item, Line, Node, nodes, shortcut_label};
use crate::format::{Budget, Context, Fields, Format, Span, Variable};
use crate::model::{ClientId, SessionId};
use crate::render::{BorderStyle, Glyphs, MESSAGE_STYLE, Panel, line_cells};
use crate::state::State;
use crate::state::reads::{by_index, fill_costly, pane_rows, session_row, window_row};

/// The steps the lines of one tree may take, together, to expand its line
/// format for one frame.
const TREE_STEPS: usize = 1 << 19;

/// One row of a tree: a session, a window or a pane, as a listing describes
/// it.
#[derive(PartialEq)]
pub(crate) enum TreeRow {
    /// A session.
    Session(SessionRow),
    /// A window.
    Window(WindowRow),
    /// A pane.
    Pane(PaneRow),
}

/// A row of something in a session that a format can read.
pub(crate) trait SessionFields: Fields + InSession {}

impl<R: Fields + InSession> SessionFields for R {}

impl TreeRow {
    /// The item the row lists.
    pub(crate) fn item(&self) -> Item {
        match self {
            TreeRow::Session(row) => Item::Session(row.id),
            TreeRow::Window(row) => Item::Window(row.id),
            TreeRow::Pane(row) => Item::Pane(row.id),
        }
    }

    /// The item the row's item hangs off, `None` for a session.
    pub(crate) fn parent(&self) -> Option<Item> {
        match self {
            TreeRow::Session(_) => None,
            TreeRow::Window(row) => Some(Item::Session(row.session.id)),
            TreeRow::Pane(row) => Some(Item::Window(row.window.id)),
        }
    }

    /// Whether the row's item is the active one of its parent; never for a
    /// session.
    pub(crate) fn is_active(&self) -> bool {
        match self {
            TreeRow::Session(_) => false,
            TreeRow::Window(row) => row.active,
            TreeRow::Pane(row) => row.active,
        }
    }

    /// The row as a format reads it.
    pub(crate) fn fields(&self) -> &dyn SessionFields {
        match self {
            TreeRow::Session(row) => row,
            TreeRow::Window(row) => row,
            TreeRow::Pane(row) => row,
        }
    }

    /// The name its line shows: the session's name, the window's index or
    /// the pane's index.
    pub(crate) fn name(&self) -> String {
        match self {
            TreeRow::Session(row) => row.name.clone(),
            TreeRow::Window(row) => row.index.to_string(),
            TreeRow::Pane(row) => row.index.to_string(),
        }
    }
}

impl InSession for TreeRow {
    fn session_id(&self) -> SessionId {
        self.fields().session_id()
    }
}

/// The nodes of `rows`, which are in tree order.
pub(crate) fn tree_nodes(rows: &[TreeRow]) -> Vec<Node> {
    let items: Vec<(Item, Option<Item>)> =
        rows.iter().map(|row| (row.item(), row.parent())).collect();
    let mut nodes = nodes(&items);
    for (node, row) in nodes.iter_mut().zip(rows) {
        node.active = row.is_active();
    }
    nodes
}

/// Which values that change on their own a tree's format may read. The others
/// are left out of the tree's rows, so that they do not have it drawn again.
/// The default reads neither.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(in crate::state) struct Shown {
    /// The panes' history sizes.
    history: bool,
    /// The time each session was last used.
    activity: bool,
}

impl Shown {
    /// What `format` may read.
    fn by(format: &Format) -> Shown {
        Shown {
            history: format.uses(Variable::HistorySize),
            activity: format.uses(Variable::SessionActivity),
        }
    }
}

/// The rows of the trees on show, by what a tree's format may read: empty
/// while no client shows a tree.
pub(in crate::state) type Listings = HashMap<Shown, Vec<TreeRow>>;

/// What every line of one frame of a tree is drawn with.
struct Drawing<'a> {
    /// The branches' glyphs.
    glyphs: Glyphs,
    /// The text after each line's name.
    format: &'a Format,
    /// Which of a pane's foreground process and its directory the format
    /// may show.
    fields: PaneFields,
    /// The columns a line has.
    cols: u16,
    /// The columns every shortcut label is padded to.
    label_cols: usize,
}

impl State {
    /// The rows each tree on show is drawn from, [`State::tree_rows`], under
    /// what [`State::tree_reads`] says of its client.
    pub(in crate::state) fn rows_on_show(&self) -> Listings {
        let reads: HashSet<Shown> = self
            .clients
            .keys()
            .filter_map(|&client| self.tree_reads(client))
            .collect();
        reads
            .into_iter()
            .map(|shown| (shown, self.tree_rows(shown)))
            .collect()
    }

    /// What the format of the tree on `client`'s screen may read, `None` if
    /// it shows none.
    pub(in crate::state) fn tree_reads(&self, client: ClientId) -> Option<Shown> {
        let tree = self
            .clients
            .get(&client)?
            .boxes
            .shown_tree()?
            .float
            .tree()?;
        Some(Shown::by(tree.options.format()))
    }

    /// Every session, by name, each followed by its windows, by index, each
    /// followed by its panes, in layout order: a tree's rows. No pane's
    /// foreground process or directory is read. A pane's history size and the
    /// time a session was last used are 0 unless `shown` has them, so that a
    /// pane's output scrolling and a client's input change the rows only for a
    /// tree that shows it.
    pub(in crate::state) fn tree_rows(&self, shown: Shown) -> Vec<TreeRow> {
        let attached = self.attached_counts();
        let base = self.config.windows.pane_base_index;
        let mut rows = Vec::new();
        for session in self.sessions_by_name() {
            let mut session_row = session_row(session, &attached);
            if !shown.activity {
                session_row.activity = 0;
            }
            let windows: Vec<_> = by_index(session).collect();
            rows.push(TreeRow::Session(session_row.clone()));
            for window in windows {
                let window_row = window_row(&session_row, session, window);
                let mut panes = pane_rows(&window_row, window, base, PaneFields::NONE, None);
                if !shown.history {
                    for pane in &mut panes {
                        pane.history = 0;
                    }
                }
                rows.push(TreeRow::Window(window_row));
                rows.extend(panes.into_iter().map(TreeRow::Pane));
            }
        }
        rows
    }

    /// The tree on `client`'s screen laid out for this frame, if it shows
    /// one: its view settled on `rows`, the state's rows as they are now,
    /// and the lines on screen drawn in its body.
    pub(in crate::state) fn refresh_tree(
        &mut self,
        client: ClientId,
        rows: &[TreeRow],
    ) -> Option<Panel> {
        if !self.clients.get(&client)?.boxes.shows_tree() {
            return None;
        }
        let nodes = tree_nodes(rows);
        let boxes = &mut self.clients.get_mut(&client)?.boxes;
        let panel = boxes.shown_tree()?.panel.clone();
        let size = panel.body_size();
        let view = &mut boxes.shown_tree_mut()?.view;
        let lines = view.settle(&nodes, size);
        let (top, at) = (view.top(), view.selected_at());
        let tree = self
            .clients
            .get(&client)?
            .boxes
            .shown_tree()?
            .float
            .tree()?;
        let format = tree.options.format();
        let draw = Drawing {
            glyphs: Glyphs::for_lines(self.config.look.lines),
            format,
            fields: PaneFields::written_by(Some(format)),
            cols: size.cols,
            label_cols: label_cols(lines.len()),
        };
        let by_item: HashMap<Item, &TreeRow> = rows.iter().map(|row| (row.item(), row)).collect();
        let mut budget = Budget::new(TREE_STEPS);
        let body = lines
            .iter()
            .enumerate()
            .skip(top)
            .take(usize::from(size.rows))
            .filter_map(|(index, line)| {
                let row = by_item.get(&line.node.item)?;
                Some(self.tree_line(&draw, index, row, line, index == at, &mut budget))
            })
            .collect();
        Some(panel.with_body(body))
    }

    /// The cells of line `index` of a tree, `line`, which lists `row`:
    /// its shortcut label, its branches and fold mark, the row's name, and
    /// the format's expansion, or the error that stopped it, taken out of
    /// `budget`.
    fn tree_line(
        &self,
        draw: &Drawing<'_>,
        index: usize,
        row: &TreeRow,
        line: &Line,
        selected: bool,
        budget: &mut Budget,
    ) -> Vec<Cell> {
        let label = shortcut_label(index).unwrap_or_default();
        let prefix = format!(
            "{label:<width$}{}{}: ",
            line.prefix(&draw.glyphs),
            row.name(),
            width = draw.label_cols
        );
        let base = if selected {
            MESSAGE_STYLE
        } else {
            BorderStyle::default()
        };
        let filled;
        let fields = match row {
            TreeRow::Pane(pane) if draw.fields != PaneFields::NONE => {
                filled = self.with_costly(pane, draw.fields);
                &filled
            }
            _ => row.fields(),
        };
        let ctx = Context {
            row: fields,
            user: self.user_values(row.session_id()),
        };
        let spans = draw
            .format
            .expand_styled_within(&ctx, base, budget)
            .unwrap_or_else(|err| {
                vec![Span {
                    style: base,
                    text: err.to_string(),
                }]
            });
        line_cells(&prefix, spans, draw.cols, selected)
    }

    /// `pane` with its costly `fields` read: its foreground process, its
    /// directory or both.
    fn with_costly(&self, pane: &PaneRow, fields: PaneFields) -> PaneRow {
        let mut filled = pane.clone();
        fill_costly(&mut filled, self.probe(pane.id), fields);
        filled
    }
}

/// The columns of the widest shortcut label a tree of `lines` lines shows.
fn label_cols(lines: usize) -> usize {
    (0..lines)
        .map_while(shortcut_label)
        .map(|label| label.len())
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
