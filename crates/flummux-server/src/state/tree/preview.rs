//! What the preview under a tree's list shows: the panes of the selected
//! item, read and never changed.

use flummux_protocol::{Cell, Size};

use super::rows::TreeRow;
use crate::floating::tree::Item;
use crate::floating::tree::preview::Strip;
use crate::model::{ClientId, PaneId};
use crate::render::{Column, preview_rows};
use crate::state::State;

/// A pane a tree previews, with its label.
pub(super) struct Previewed {
    /// The pane.
    pane: PaneId,
    /// What its label says; `None` for a selected pane, which has none.
    label: Option<String>,
    /// Whether it stands for the active one among those beside it.
    active: bool,
}

/// The panes a preview of `selected` could show, in the order of the tree's
/// `rows`: a pane itself, a window's panes, or the active pane of each window
/// of a session.
pub(super) fn previewed(rows: &[TreeRow], selected: Item) -> Vec<Previewed> {
    let panes = rows.iter().filter_map(|row| match row {
        TreeRow::Pane(pane) | TreeRow::Agent(pane) => Some(pane),
        TreeRow::Session(_) | TreeRow::Window(_) => None,
    });
    panes
        .filter_map(|pane| {
            let window = &pane.window;
            let (label, active) = match selected {
                Item::Pane(id) if pane.id == id => (None, true),
                Item::Window(id) if window.id == id => {
                    (Some(numbered(pane.index, &pane.title)), pane.active)
                }
                Item::Session(id) if window.session.id == id && pane.active => {
                    (Some(numbered(window.index, &window.name)), window.active)
                }
                Item::Pane(_) | Item::Window(_) | Item::Session(_) => return None,
            };
            Some(Previewed {
                pane: pane.id,
                label,
                active,
            })
        })
        .collect()
}

/// The label of the item numbered `index`, called `name` if it has a name.
fn numbered(index: u32, name: &str) -> String {
    if name.is_empty() {
        index.to_string()
    } else {
        format!("{index}:{name}")
    }
}

/// Those of `items` that `strip` shows.
fn shown_of<'a>(strip: &Strip, items: &'a [Previewed]) -> &'a [Previewed] {
    items.get(strip.items.clone()).unwrap_or_default()
}

impl State {
    /// Whether a pane that the tree on `client`'s screen last previewed has
    /// changed since, or is gone. Never while it shows no preview.
    pub(in crate::state) fn preview_is_stale(&self, client: ClientId) -> bool {
        self.tree_on(client).is_some_and(|tree| {
            tree.previewed.iter().any(|&(pane, revision)| {
                self.pane(pane)
                    .is_none_or(|found| found.revision != revision)
            })
        })
    }

    /// The panes of `items` that `strip` shows, each with its revision now.
    pub(super) fn revisions(&self, strip: &Strip, items: &[Previewed]) -> Vec<(PaneId, u64)> {
        shown_of(strip, items)
            .iter()
            .filter_map(|item| Some((item.pane, self.pane(item.pane)?.revision)))
            .collect()
    }

    /// The rows of a preview of `size` showing those of `items` that `strip`
    /// does, each pane's live screen as it is now.
    pub(super) fn draw_preview(
        &self,
        size: Size,
        strip: &Strip,
        items: &[Previewed],
    ) -> Vec<Vec<Cell>> {
        let columns: Vec<Column<'_>> = shown_of(strip, items)
            .iter()
            .filter_map(|item| {
                Some(Column {
                    screen: self.pane(item.pane)?.screen.as_ref(),
                    label: item.label.clone(),
                    active: item.active,
                })
            })
            .collect();
        preview_rows(size, strip, &columns, &self.config.look, self.config.picker)
    }
}
