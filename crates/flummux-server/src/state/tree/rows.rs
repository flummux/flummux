//! Drawing `choose-tree`'s tree or, with `-A`, its list of agents: the rows
//! it lists, read fresh from the state on every frame, and the lines they make.

use std::collections::{HashMap, HashSet};

use flummux_protocol::{Cell, Size, Style};

use super::preview::previewed;

use crate::command::{
    CommandError, InSession, PaneFields, PaneRow, SessionRow, TreeOptions, WindowRow,
};
use crate::floating::tree::preview::Split;
use crate::floating::tree::{Item, Line, Node, Tree, nodes, shortcut_label};
use crate::format::{Budget, Context, Fields, Format, Span, Variable};
use crate::model::{ClientId, SessionId};
use crate::render::{Glyphs, MESSAGE_STYLE, Panel, line_cells};
use crate::state::State;
use crate::state::reads::{by_index, fill_costly, pane_rows, session_row, window_row};

/// The steps the lines of one tree may take, together, to expand its line
/// format for one frame.
const TREE_STEPS: usize = 1 << 19;

/// One row of a tree or of a list of agents: a session, a window or a pane,
/// as a listing describes it.
#[derive(PartialEq)]
pub(crate) enum TreeRow {
    /// A session.
    Session(SessionRow),
    /// A window.
    Window(WindowRow),
    /// A pane.
    Pane(PaneRow),
    /// A pane in a list of agents.
    Agent(PaneRow),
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
            TreeRow::Pane(row) | TreeRow::Agent(row) => Item::Pane(row.id),
        }
    }

    /// The item the row's item hangs off, `None` for a session and for a pane
    /// in a list of agents.
    pub(crate) fn parent(&self) -> Option<Item> {
        match self {
            TreeRow::Session(_) | TreeRow::Agent(_) => None,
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
            TreeRow::Pane(row) | TreeRow::Agent(row) => row.active,
        }
    }

    /// The row as a format reads it.
    pub(crate) fn fields(&self) -> &dyn SessionFields {
        match self {
            TreeRow::Session(row) => row,
            TreeRow::Window(row) => row,
            TreeRow::Pane(row) | TreeRow::Agent(row) => row,
        }
    }

    /// The name the divider of the preview shows, and in a tree its line too:
    /// the session's name, the window's index or the pane's index, or for a
    /// pane in a list of agents `SESSION:WINDOW.PANE`.
    pub(crate) fn name(&self) -> String {
        match self {
            TreeRow::Session(row) => row.name.clone(),
            TreeRow::Window(row) => row.index.to_string(),
            TreeRow::Pane(row) => row.index.to_string(),
            TreeRow::Agent(row) => {
                let window = &row.window;
                format!("{}:{}.{}", window.session.name, window.index, row.index)
            }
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

/// What the rows of a tree hold: which of the values that change on their own
/// its format may read, and whether they are only the panes with an agent. The
/// values not read are left out, so that they do not have it drawn again. The
/// default is a tree whose format reads none of them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(in crate::state) struct Shown {
    /// The panes' history sizes.
    history: bool,
    /// The time each session was last used.
    activity: bool,
    /// The agents in the panes and their states.
    agents: Agents,
}

/// What the rows of a tree hold of the agents in the panes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Agents {
    /// The agents are left out of the rows.
    #[default]
    Unread,
    /// They are in the rows.
    Read,
    /// They are in the rows, and only the panes with one are listed.
    Only,
}

impl Shown {
    /// What the rows of a tree with `options` hold.
    pub(in crate::state) fn by(options: &TreeOptions) -> Shown {
        let format = &options.format;
        let mut of_an_agent = Variable::OF_AN_AGENT.iter();
        let agents = if options.agents {
            Agents::Only
        } else if of_an_agent.any(|&variable| format.uses(variable)) {
            Agents::Read
        } else {
            Agents::Unread
        };
        Shown {
            history: format.uses(Variable::HistorySize),
            activity: format.uses(Variable::SessionActivity),
            agents,
        }
    }
}

/// Those of `rows` that are a pane with an agent, as a list of agents has
/// them: by state, the most urgent first, then the one whose state began
/// first, then the lower pane id.
fn agent_rows(rows: Vec<TreeRow>) -> Vec<TreeRow> {
    let mut listed: Vec<_> = rows
        .into_iter()
        .filter_map(|row| {
            let TreeRow::Pane(pane) = row else {
                return None;
            };
            let agent = pane.agent.as_ref()?;
            Some(((agent.state, agent.since, pane.id), pane))
        })
        .collect();
    listed.sort_unstable_by_key(|&(place, _)| place);
    listed
        .into_iter()
        .map(|(_, pane)| TreeRow::Agent(pane))
        .collect()
}

/// The rows of the trees and the lists of agents on show, by what they hold:
/// empty while no client shows one.
pub(in crate::state) type Listings = HashMap<Shown, Vec<TreeRow>>;

/// What every line of one frame of a tree is drawn with.
struct Drawing<'a> {
    /// The branches' glyphs.
    glyphs: Glyphs,
    /// The text after each line's name, or the whole line in a list of
    /// agents.
    format: &'a Format,
    /// Which of a pane's foreground process and its directory the format
    /// may show.
    fields: PaneFields,
    /// The columns a line has.
    cols: u16,
    /// The columns every shortcut label is padded to.
    label_cols: usize,
}

/// A tree's view settled for one frame.
struct Settled {
    /// Every line the tree shows, on screen or not.
    lines: Vec<Line>,
    /// How the rows of its body are shared.
    split: Split,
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

    /// What the rows of the tree on `client`'s screen hold, `None` if it shows
    /// none, or shows what agents did in place of its rows.
    pub(in crate::state) fn tree_reads(&self, client: ClientId) -> Option<Shown> {
        let tree = self.tree_on(client)?;
        tree.activity.is_none().then(|| Shown::by(&tree.options))
    }

    /// Every session, by name, each followed by its windows, by index, each
    /// followed by its panes, in layout order: a tree's rows. No pane's
    /// foreground process or directory is read. A pane's history size and the
    /// time a session was last used are 0, and the agents of the panes and the
    /// windows are left out, unless `shown` has them, so that a pane's output
    /// scrolling, a client's input and an agent's state change the rows only
    /// for a tree that shows it. For a list of agents, only the panes with an
    /// agent, in the order of the list.
    pub(in crate::state) fn tree_rows(&self, shown: Shown) -> Vec<TreeRow> {
        let attached = self.attached_counts();
        let base = self.config.windows.pane_base_index;
        let no_agents = shown.agents == Agents::Unread;
        let mut rows = Vec::new();
        for session in self.sessions_by_name() {
            let mut session_row = session_row(session, &attached);
            if !shown.activity {
                session_row.activity = 0;
            }
            let windows: Vec<_> = by_index(session).collect();
            rows.push(TreeRow::Session(session_row.clone()));
            for window in windows {
                let mut window_row = window_row(&session_row, session, window);
                if no_agents {
                    window_row.agent_state = None;
                }
                let mut panes = pane_rows(&window_row, window, base, PaneFields::NONE, None);
                for pane in &mut panes {
                    if !shown.history {
                        pane.history = 0;
                    }
                    if no_agents {
                        pane.agent = None;
                    }
                }
                rows.push(TreeRow::Window(window_row));
                rows.extend(panes.into_iter().map(TreeRow::Pane));
            }
        }
        if shown.agents == Agents::Only {
            return agent_rows(rows);
        }
        rows
    }

    /// The tree on `client`'s screen laid out for this frame, if it shows
    /// one: its view settled on `rows`, the state's rows as they are now,
    /// the lines on screen drawn in its body, and under them the preview, if
    /// one is on show. A list of agents without a row says only that there is
    /// no agent.
    pub(in crate::state) fn refresh_tree(
        &mut self,
        client: ClientId,
        rows: &[TreeRow],
    ) -> Option<Panel> {
        let panel = self.clients.get(&client)?.boxes.shown_tree()?.panel.clone();
        let nodes = tree_nodes(rows);
        let settled = self.settle_tree(client, &nodes, panel.body_size())?;
        if rows.is_empty() {
            let line = no_agent_line(panel.body_size().cols);
            return Some(panel.with_body(vec![line]));
        }
        let tree = self.tree_on(client)?;
        let mut body = self.tree_lines(tree, rows, &settled, panel.body_size().cols);
        let Some(size) = settled.split.preview else {
            return Some(panel.with_body(body));
        };
        let selected = tree.view.selected();
        let strip = tree.view.strip(&nodes, size.cols);
        let items = previewed(rows, selected);
        let preview = self.draw_preview(size, &strip, &items);
        let revisions = self.revisions(&strip, &items);
        let row = rows.iter().find(|row| row.item() == selected);
        let name = row.map(TreeRow::name).unwrap_or_default();
        let divider = settled.split.list;
        body.resize(divider + 1, Vec::new());
        body.extend(preview);
        self.clients
            .get_mut(&client)?
            .boxes
            .shown_tree_mut()?
            .previewed = revisions;
        Some(panel.with_body(body).with_divider(divider, &name))
    }

    /// Settles the view of the tree on `client`'s screen on `nodes` in a
    /// panel body of size `body`, with no pane previewed yet. A list of agents
    /// keeps `nodes` as the ones it is drawn from, and does nothing with keys
    /// for a moment if its selected line has gone, since a key may have been
    /// meant for that one. `None` if it shows no tree.
    fn settle_tree(&mut self, client: ClientId, nodes: &[Node], body: Size) -> Option<Settled> {
        let boxes = &mut self.clients.get_mut(&client)?.boxes;
        let tree = boxes.shown_tree_mut()?;
        tree.previewed.clear();
        let agents = tree.options.agents;
        if agents {
            tree.drawn = nodes.to_vec();
        }
        let view = &mut tree.view;
        let before = view.selected();
        let lines = view.settle(nodes, body);
        let split = view.split(lines.len(), body);
        if agents && view.selected() != before {
            boxes.pause_tree(self.clock.now());
        }
        Some(Settled { lines, split })
    }

    /// The cells of the lines of `tree` on screen, `cols` columns wide, from
    /// `rows`, which its view has `settled` on.
    fn tree_lines(
        &self,
        tree: &Tree,
        rows: &[TreeRow],
        settled: &Settled,
        cols: u16,
    ) -> Vec<Vec<Cell>> {
        let format = &tree.options.format;
        let draw = Drawing {
            glyphs: Glyphs::for_lines(self.config.look.lines),
            format,
            fields: PaneFields::written_by(Some(format)),
            cols,
            label_cols: label_cols(settled.lines.len()),
        };
        let by_item: HashMap<Item, &TreeRow> = rows.iter().map(|row| (row.item(), row)).collect();
        let mut budget = Budget::new(TREE_STEPS);
        let at = tree.view.selected_at();
        settled
            .lines
            .iter()
            .enumerate()
            .skip(tree.view.top())
            .take(settled.split.list)
            .filter_map(|(index, line)| {
                let row = by_item.get(&line.node.item)?;
                Some(self.tree_line(&draw, index, row, line, index == at, &mut budget))
            })
            .collect()
    }

    /// The cells of line `index` of a tree, `line`, which lists `row`:
    /// its shortcut label, its branches and fold mark, the row's name, which a
    /// list of agents leaves out, and the format's expansion, or the error
    /// that stopped it, taken out of `budget`.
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
        let name = match row {
            TreeRow::Agent(_) => String::new(),
            _ => format!("{}: ", row.name()),
        };
        let prefix = format!(
            "{label:<width$}{}{name}",
            line.prefix(&draw.glyphs),
            width = draw.label_cols
        );
        let base = if selected {
            MESSAGE_STYLE
        } else {
            Style::DEFAULT
        };
        let filled;
        let fields = match row {
            TreeRow::Pane(pane) | TreeRow::Agent(pane) if draw.fields != PaneFields::NONE => {
                filled = self.with_costly(pane, draw.fields);
                &filled
            }
            _ => row.fields(),
        };
        let ctx = Context {
            row: fields,
            user: self.user_values(row.session_id()),
            now: self.unix_seconds(),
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

/// The one line, `cols` columns wide, of a list of agents that has none.
fn no_agent_line(cols: u16) -> Vec<Cell> {
    let said = Span {
        style: Style::DEFAULT,
        text: CommandError::NoAgentRunning.to_string(),
    };
    line_cells("", vec![said], cols, false)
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
