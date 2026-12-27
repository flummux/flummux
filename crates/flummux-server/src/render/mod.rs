//! Per-client frame composition and cell diffing.
//!
//! A client sees its session's window: panes joined by borders, composed into
//! one [`Grid`]. The server keeps the last grid it offered to each client and
//! ships only what changed, or a full frame to a client that has not taken
//! the previous one.

mod compose;
mod floating;
mod glyphs;
mod highlight;
mod message;
mod numbers;
mod preview;
mod question;
mod ripple;
mod scroll_marker;
mod status;
mod style;
mod text;
mod tree;

use flummux_protocol::{Cell, CellRun, CellWidth, FrameUpdate};

use crate::screen::Snapshot;

pub(crate) use compose::{PaneView, View, compose, compose_window, fit_window};
pub(crate) use floating::{
    NoticeLabels, Panel, draw_panel, full_panel, lay_out, lay_out_notice, overlay_float,
};
pub(crate) use highlight::{Cue, PULSE_TICKS, Pulse, PulseOptions, TICK_MS, ticks_for};
pub(crate) use message::{MESSAGE_STYLE, overlay_message, overlay_message_at};
pub(crate) use numbers::{Numbered, overlay_pane_numbers};
pub(crate) use preview::{Column, preview_rows};
pub(crate) use question::{lay_out_question, lay_out_summary};
pub(crate) use ripple::MAX_RIPPLE_DEPTH;
pub(crate) use status::{Bar, StatusLine, bar_row, frame_with_status, status_row, window_area};
pub(crate) use style::BorderStyle;
pub(crate) use style::Look;
pub(crate) use style::parse_colour;
pub(crate) use style::{StyleWord, apply_style, parse_style, parse_style_words, restyle};
pub(crate) use text::{Cluster, Wrap, clusters, styled_cells, text_width};
pub(crate) use tree::{Glyphs, line_cells};

/// A client-sized picture of what that client's terminal should show.
///
/// It has the same shape as a pane [`Snapshot`], so it is an alias rather than
/// a second copy of the struct.
pub(crate) type Grid = Snapshot;

/// The cells of one row of `grid`.
fn row_of(grid: &Grid, row: usize) -> &[Cell] {
    let cols = usize::from(grid.size.cols);
    &grid.cells[row * cols..(row + 1) * cols]
}

/// Describes how to get from `prev` to `next`.
///
/// Sends everything when there is no previous grid or the size changed;
/// otherwise one run per maximal span of changed cells per row. Spans are
/// widened so a `Wide` cell and its `WideSpacer` always travel together.
pub(crate) fn diff(prev: Option<&Grid>, next: &Grid) -> FrameUpdate {
    let prev = prev.filter(|p| p.size == next.size);
    let mut runs = Vec::new();
    for row in 0..usize::from(next.size.rows) {
        let new_row = row_of(next, row);
        match prev {
            None => runs.push(run(row, 0, new_row)),
            Some(p) => changed_runs(row, row_of(p, row), new_row, &mut runs),
        }
    }
    FrameUpdate {
        size: next.size,
        full: prev.is_none(),
        runs,
        cursor: next.cursor,
        modes: next.modes,
    }
}

/// Builds a run from `cells` starting at `col`.
fn run(row: usize, col: usize, cells: &[Cell]) -> CellRun {
    CellRun {
        // Indices come from a grid whose dimensions fit in `u16`.
        row: u16::try_from(row).unwrap_or(u16::MAX),
        col: u16::try_from(col).unwrap_or(u16::MAX),
        cells: cells.to_vec(),
    }
}

/// Appends one run per maximal changed span of a row. The partner of a
/// changed half of a wide character counts as changed too, so a `Wide` cell
/// and its `WideSpacer` are always sent together.
fn changed_runs(row: usize, old: &[Cell], new: &[Cell], runs: &mut Vec<CellRun>) {
    let changed = |col: usize| old[col] != new[col];
    let half_changed =
        |col: usize, half| new.get(col).is_some_and(|c| c.width == half) && changed(col);
    let dirty = |col: usize| {
        changed(col)
            || (col > 0 && half_changed(col - 1, CellWidth::Wide))
            || half_changed(col + 1, CellWidth::WideSpacer)
    };
    let mut col = 0;
    while col < new.len() {
        if !dirty(col) {
            col += 1;
            continue;
        }
        let start = col;
        while col < new.len() && dirty(col) {
            col += 1;
        }
        runs.push(run(row, start, &new[start..col]));
    }
}

#[cfg(test)]
mod tests;
