//! Drawing `choose-tree`'s tree: the rows it lists, read fresh from the
//! state on every frame, and the lines they make.

use std::collections::HashMap;

use flummux_protocol::Cell;

use crate::command::{InSession, PaneFields, PaneRow, SessionRow, WindowRow};
use crate::floating::tree::{Item, Line, Node, nodes, shortcut_label};
use crate::format::{Budget, Context, Fields, Format, Span, Variable};
use crate::model::{ClientId, SessionId};
use crate::pty::ProcessProbe;
use crate::render::{BorderStyle, Glyphs, MESSAGE_STYLE, Panel, line_cells};
use crate::state::State;
use crate::state::reads::{by_index, pane_rows, session_row, window_row};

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
    nodes(&items)
}

/// Which values that change on their own the trees on show read. The others
/// are left out of a tree's rows, so that they do not have it drawn again.
/// The default reads neither.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::state) struct Shown {
    /// The panes' history sizes.
    history: bool,
    /// The time each session was last used.
    activity: bool,
}

/// What every line of one frame of a tree is drawn with.
struct Drawing<'a> {
    /// The branches' glyphs.
    glyphs: Glyphs,
    /// The text after each line's name.
    format: &'a Format,
    /// Whether the format reads a pane's foreground process.
    current_command: bool,
    /// The columns a line has.
    cols: u16,
    /// The columns every shortcut label is padded to.
    label_cols: usize,
}

impl State {
    /// The rows the trees on show are drawn from, if any client shows a
    /// tree: [`State::tree_rows`], with history sizes and with the time each
    /// session was last used, each when the format of any of them may read it.
    pub(in crate::state) fn rows_on_show(&self) -> Option<Vec<TreeRow>> {
        let formats: Vec<&Format> = self
            .clients
            .values()
            .filter_map(|entry| entry.boxes.shown_tree()?.float.tree())
            .map(|tree| tree.options.format())
            .collect();
        if formats.is_empty() {
            return None;
        }
        let uses = |var| formats.iter().any(|format| format.uses(var));
        Some(self.tree_rows(Shown {
            history: uses(Variable::HistorySize),
            activity: uses(Variable::SessionActivity),
        }))
    }

    /// Every session, by name, each followed by its windows, by index, each
    /// followed by its panes, in layout order: a tree's rows. No pane's
    /// foreground process is read. A pane's history size and the time a
    /// session was last used are 0 unless `shown` has them, so that a pane's
    /// output scrolling and a client's input change the rows only for a tree
    /// that shows it.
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
        let lines = view.settle(&nodes, usize::from(size.rows));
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
            current_command: format.uses(Variable::PaneCurrentCommand),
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
            TreeRow::Pane(pane) if draw.current_command => {
                filled = self.with_command(pane);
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

    /// `pane` with its foreground process read.
    fn with_command(&self, pane: &PaneRow) -> PaneRow {
        let probe = self.pane(pane.id).and_then(|p| p.handle.probe.as_deref());
        PaneRow {
            command: probe.and_then(ProcessProbe::command),
            ..pane.clone()
        }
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
