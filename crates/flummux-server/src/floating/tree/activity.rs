//! The view of what the agents of a pane did, which `choose-tree -A` shows in
//! place of its list. Pure: the state gives it the entries.

use super::{Action, Move, Press, action};
use crate::floating::BoxMouse;
use crate::keys::{Key, KeyCode, Mods};
use crate::local_time::Zone;
use crate::model::PaneId;
use crate::render::{Wrap, wrap};

/// The columns that the further rows of an entry are indented by, so that no
/// text of an agent's starts a row as an entry does.
const INDENT: &str = "  ";

/// The view of what the agents of one pane did, open over a list of agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActivityView {
    /// The pane.
    pub(crate) pane: PaneId,
    /// The time zone its times are written in; `None` until it has been read.
    pub(crate) zone: Option<Zone>,
    /// Whether it shows only what was denied or refused.
    pub(crate) refused: bool,
    /// What [`AgentHistory::changes`](crate::state::AgentHistory::changes) was
    /// when the view was last drawn.
    pub(crate) drawn: u64,
    /// The serial number of the entry on the first row and which of its rows
    /// that is; `None` at the newest entry, where the view follows new ones.
    place: Option<(u64, usize)>,
    /// The place that showing everything again goes back to, while the view
    /// shows only what was denied and does so from the newest entry.
    aside: Option<(u64, usize)>,
}

impl ActivityView {
    /// A view of what the agents of `pane` did, at the newest entry.
    pub(crate) fn new(pane: PaneId) -> ActivityView {
        ActivityView {
            pane,
            zone: None,
            refused: false,
            drawn: 0,
            place: None,
            aside: None,
        }
    }

    /// Acts on `key`, typed into the view in a body of `rows` rows. `lines`
    /// makes every line of the view; it is called only to scroll or to show
    /// only what was denied, since an agent's entries can be many.
    pub(crate) fn press(
        &mut self,
        key: Key,
        rows: usize,
        lines: impl FnOnce(&ActivityView) -> Vec<ActivityLine>,
    ) -> Press {
        match action(key) {
            _ if key.code == KeyCode::Char('d') && key.mods == Mods::default() => {
                self.filter(rows, lines);
                Press::Redraw
            }
            Some(Action::Quit) => Press::Quit,
            Some(Action::Move(to)) => self.scroll(to, rows, &lines(self)),
            _ => Press::Ignored,
        }
    }

    /// Acts on `input`, the mouse in the view, as [`ActivityView::press`] does
    /// on a key: a turn of the wheel scrolls a line, and a press does nothing.
    pub(crate) fn point(
        &mut self,
        input: BoxMouse,
        rows: usize,
        lines: impl FnOnce(&ActivityView) -> Vec<ActivityLine>,
    ) -> Press {
        let to = match input {
            BoxMouse::Wheel { back: true } => Move::Up,
            BoxMouse::Wheel { back: false } => Move::Down,
            BoxMouse::Press { .. } => return Press::Ignored,
        };
        self.scroll(to, rows, &lines(self))
    }

    /// Changes between everything and only what was denied, at the same place.
    /// Where that shows the newest denial on the first row, the view follows
    /// new ones, and keeps its place aside for when it shows everything again.
    fn filter(&mut self, rows: usize, lines: impl FnOnce(&ActivityView) -> Vec<ActivityLine>) {
        self.refused = !self.refused;
        if !self.refused {
            self.place = self.aside.take().or(self.place);
        } else if self.top(&lines(self), rows) == 0 {
            self.aside = self.place.take();
        }
    }

    /// Which of `lines`, every line of the view, to draw on the first of its
    /// `rows` rows. If that is the newest entry's first, as it can be after a
    /// resize, the view follows new ones from now on.
    pub(crate) fn settle(&mut self, lines: &[ActivityLine], rows: usize) -> usize {
        let top = self.top(lines, rows);
        if top == 0 {
            self.place = None;
        }
        top
    }

    /// Which of `lines`, every line of the view, is on the first of its `rows`
    /// rows: the one at its place or, once that entry is gone, the first of the
    /// next older one, but never so far down that a row is left empty.
    fn top(&self, lines: &[ActivityLine], rows: usize) -> usize {
        let Some((serial, row)) = self.place else {
            return 0;
        };
        let first = first_of(lines, serial);
        let of_entry = lines[first..].iter().take_while(|l| l.serial == serial);
        let row = row.min(of_entry.count().saturating_sub(1));
        (first + row).min(lines.len().saturating_sub(rows))
    }

    /// Scrolls by `to`, stopping at the ends. A move that ends on the line
    /// already on top leaves the place alone, as it may lie further down than
    /// `lines` reach; only a move to the first line always goes back to
    /// following the newest entry.
    fn scroll(&mut self, to: Move, rows: usize, lines: &[ActivityLine]) -> Press {
        let from = self.top(lines, rows);
        let at = to.stopping(from, lines.len().saturating_sub(rows), rows);
        if at == from && to != Move::First {
            return Press::Ignored;
        }
        self.aside = None;
        let line = lines.get(at).filter(|_| at > 0);
        let place = line.map(|line| (line.serial, at - first_of(lines, line.serial)));
        if place == self.place {
            return Press::Ignored;
        }
        self.place = place;
        Press::Redraw
    }
}

/// The first of `lines` that is of the entry `serial` or of an older one.
fn first_of(lines: &[ActivityLine], serial: u64) -> usize {
    lines.partition_point(|line| line.serial > serial)
}

/// A row of an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActivityLine {
    /// The serial number of the entry; 0 for a line that is of none, which
    /// comes after all entries.
    pub(crate) serial: u64,
    /// What the row says.
    pub(crate) text: String,
}

/// The rows of `entries`, each a serial number and a text, newest first, in a
/// body `cols` columns wide. Each row of an entry but the first is indented.
pub(crate) fn lines(
    entries: impl IntoIterator<Item = (u64, String)>,
    cols: u16,
) -> Vec<ActivityLine> {
    let indent = u16::try_from(INDENT.len()).unwrap_or(u16::MAX);
    let cols = cols.saturating_sub(indent);
    let rows_of = |(serial, entry): (u64, String)| {
        let rows = wrap(&entry, cols, Wrap::Words).into_iter().enumerate();
        rows.map(move |(at, row)| {
            let indent = if at == 0 { "" } else { INDENT };
            let text = format!("{indent}{row}");
            ActivityLine { serial, text }
        })
    };
    entries.into_iter().flat_map(rows_of).collect()
}

#[cfg(test)]
mod tests;
