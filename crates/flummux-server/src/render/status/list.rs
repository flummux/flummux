//! Fitting the status bar's window list into its columns.

use std::ops::Range;

use flummux_protocol::{Cell, CellWidth};

use crate::render::BorderStyle;

/// What goes between two entries of the window list.
#[derive(Debug, Clone, Copy)]
pub(super) struct Separators<'a> {
    /// The cells of a separator left of the current entry.
    pub(super) before: &'a [Cell],
    /// The cells of a separator right of it, or of every separator when no
    /// entry is current.
    pub(super) after: &'a [Cell],
}

/// The window list laid out.
pub(super) struct List {
    /// Its cells, at most the list's width.
    pub(super) cells: Vec<Cell>,
    /// For each entry, in order, the columns of `cells` it shows in: empty
    /// when none does. Markers and the cells they blank are in no entry.
    pub(super) entries: Vec<Range<u16>>,
}

/// The window list: `entries` joined by `separators`, in at most `cols`
/// cells. When it is wider, it is shifted left just far enough that the
/// `current` entry ends at the last column (or starts at the first, when it
/// is wider than the list), and a `<` in `style` takes the first cell when
/// something is hidden on the left and a `>` the last when something is
/// hidden on the right. A wide character cut at an edge is a space in
/// `style`.
pub(super) fn list_cells(
    entries: &[Vec<Cell>],
    separators: Separators<'_>,
    current: Option<usize>,
    cols: u16,
    style: BorderStyle,
) -> List {
    let cols = usize::from(cols);
    if cols == 0 {
        return List {
            cells: Vec::new(),
            entries: vec![0..0; entries.len()],
        };
    }
    let mut all = Vec::new();
    let mut spans = Vec::with_capacity(entries.len());
    let mut shown = 0..0;
    for (index, entry) in entries.iter().enumerate() {
        if index > 0 {
            let before = current.is_some_and(|current| index <= current);
            all.extend_from_slice(if before {
                separators.before
            } else {
                separators.after
            });
        }
        spans.push(all.len()..all.len() + entry.len());
        if current == Some(index) {
            shown = all.len()..all.len() + entry.len();
        }
        all.extend_from_slice(entry);
    }
    if all.len() <= cols {
        return List {
            entries: spans
                .into_iter()
                .map(|span| clip(span, 0, 0..cols))
                .collect(),
            cells: all,
        };
    }
    let offset = if shown.len() > cols {
        shown.start
    } else {
        shown.end.saturating_sub(cols)
    };
    let mut cells = all[offset..offset + cols].to_vec();
    let mut usable = 0..cols;
    if offset > 0 {
        usable.start = mark(&mut cells, 0, '<', style).end;
    }
    if offset + cols < all.len() {
        usable.end = mark(&mut cells, cols - 1, '>', style).start;
    }
    let blank = style.cell(' ');
    if cells
        .first()
        .is_some_and(|c| c.width == CellWidth::WideSpacer)
    {
        cells[0] = blank.clone();
        usable.start = usable.start.max(1);
    }
    if cells.last().is_some_and(|c| c.width == CellWidth::Wide) {
        cells[cols - 1] = blank;
        usable.end = usable.end.min(cols - 1);
    }
    List {
        entries: spans
            .into_iter()
            .map(|span| clip(span, offset, usable.clone()))
            .collect(),
        cells,
    }
}

/// The columns of the list that `span`, a range of the unshifted list, takes
/// once the list is shifted left by `offset`, within `usable`; `0..0` when
/// none.
fn clip(span: Range<usize>, offset: usize, usable: Range<usize>) -> Range<u16> {
    let start = span.start.saturating_sub(offset).max(usable.start);
    let end = span.end.saturating_sub(offset).min(usable.end);
    match (u16::try_from(start), u16::try_from(end)) {
        (Ok(start), Ok(end)) if start < end => start..end,
        _ => 0..0,
    }
}

/// Puts `ch` in `style` at `at` in `cells`, and a space in `style` in place
/// of the other half of a wide character it cuts. Returns the columns it
/// wrote.
fn mark(cells: &mut [Cell], at: usize, ch: char, style: BorderStyle) -> Range<usize> {
    let partner = match cells[at].width {
        CellWidth::Wide => at.checked_add(1),
        CellWidth::WideSpacer => at.checked_sub(1),
        CellWidth::Normal => None,
    };
    let mut written = at..at + 1;
    if let Some(partner) = partner.filter(|&p| p < cells.len()) {
        cells[partner] = style.cell(' ');
        written = at.min(partner)..at.max(partner) + 1;
    }
    cells[at] = style.cell(ch);
    written
}

#[cfg(test)]
mod tests {
    use flummux_protocol::Color;

    use super::*;
    use crate::screen::line_cells;

    const STYLE: BorderStyle = BorderStyle {
        fg: Color::Indexed(0),
        bg: Color::Indexed(2),
        attrs: flummux_protocol::Attrs::EMPTY,
    };

    fn entry(text: &str) -> Vec<Cell> {
        line_cells(text, 100)
            .into_iter()
            .take(crate::screen::text_width(text))
            .collect()
    }

    fn both(cells: &[Cell]) -> Separators<'_> {
        Separators {
            before: cells,
            after: cells,
        }
    }

    fn chars(cells: &[Cell]) -> String {
        cells.iter().map(|c| c.ch).collect()
    }

    fn ten_windows() -> Vec<Vec<Cell>> {
        (0..10).map(|n| entry(&format!("{n}:win "))).collect()
    }

    #[test]
    fn a_list_that_fits_is_whole() {
        let entries = [entry("0:sh*"), entry("1:vi-")];
        let cells = list_cells(&entries, both(&entry(" ")), Some(0), 20, STYLE).cells;
        assert_eq!(chars(&cells), "0:sh* 1:vi-");
    }

    #[test]
    fn a_long_list_keeps_the_current_window_in_view() {
        let cells = list_cells(&ten_windows(), both(&[]), Some(8), 20, STYLE).cells;
        assert_eq!(cells.len(), 20);
        assert_eq!(chars(&cells), "< 6:win 7:win 8:win>");
        assert_eq!(cells[0].bg, STYLE.bg);
        assert_eq!(cells[19].bg, STYLE.bg);

        let last = list_cells(&ten_windows(), both(&[]), Some(9), 20, STYLE).cells;
        assert_eq!(chars(&last), "< 7:win 8:win 9:win ");
    }

    #[test]
    fn nothing_hidden_on_the_left_has_no_marker() {
        let cells = list_cells(&ten_windows(), both(&[]), Some(1), 20, STYLE).cells;
        assert_eq!(chars(&cells), "0:win 1:win 2:win 3>");
    }

    #[test]
    fn a_current_entry_wider_than_the_list_starts_it() {
        let entries = [entry("0:a"), entry("1:abcdefghij"), entry("2:b")];
        let cells = list_cells(&entries, both(&[]), Some(1), 6, STYLE).cells;
        assert_eq!(chars(&cells), "<:abc>");
    }

    #[test]
    fn a_wide_character_cut_at_the_list_edge_is_a_space() {
        let entries = [entry("世世世世"), entry("1:x")];
        let cells = list_cells(&entries, both(&[]), Some(1), 7, STYLE).cells;
        assert_eq!(chars(&cells), "< 世 1:x");
        assert_eq!(cells[1].width, CellWidth::Normal);
        assert_eq!(cells[1].bg, STYLE.bg);

        let entries = [entry("0:a"), entry("世世")];
        let cells = list_cells(&entries, both(&[]), Some(0), 5, STYLE).cells;
        assert_eq!(chars(&cells), "0:a >");
        assert_eq!(cells[3].width, CellWidth::Normal);
        assert_eq!(cells[3].bg, STYLE.bg);
    }

    #[test]
    fn no_columns_is_no_cells() {
        let list = list_cells(&ten_windows(), both(&[]), Some(3), 0, STYLE);
        assert_eq!(list.cells, []);
        assert_eq!(list.entries.len(), 10);
        assert!(list.entries.iter().all(Range::is_empty));
    }

    #[test]
    fn a_list_that_fits_has_each_entry_where_it_is_drawn() {
        let entries = [entry("0:sh*"), entry("1:vi-")];
        let list = list_cells(&entries, both(&entry(" ")), Some(0), 20, STYLE);
        assert_eq!(list.entries, [0..5, 6..11]);
    }

    #[test]
    fn a_shifted_list_leaves_its_markers_out_of_every_entry() {
        let list = list_cells(&ten_windows(), both(&[]), Some(8), 20, STYLE);
        assert_eq!(chars(&list.cells), "< 6:win 7:win 8:win>");
        assert_eq!(list.entries[5..9], [1..2, 2..8, 8..14, 14..19]);
        assert!(
            list.entries[..5]
                .iter()
                .chain(&list.entries[9..])
                .all(Range::is_empty)
        );
    }

    #[test]
    fn a_wide_character_cut_by_a_marker_leaves_its_entry() {
        let entries = [entry("世世世世"), entry("1:x")];
        let list = list_cells(&entries, both(&[]), Some(1), 7, STYLE);
        assert_eq!(list.entries, [2..4, 4..7]);
    }
}
