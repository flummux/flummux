//! Fitting the status bar's window list into its columns.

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
) -> Vec<Cell> {
    let cols = usize::from(cols);
    if cols == 0 {
        return Vec::new();
    }
    let mut all = Vec::new();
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
        if current == Some(index) {
            shown = all.len()..all.len() + entry.len();
        }
        all.extend_from_slice(entry);
    }
    if all.len() <= cols {
        return all;
    }
    let offset = if shown.len() > cols {
        shown.start
    } else {
        shown.end.saturating_sub(cols)
    };
    let mut cells = all[offset..offset + cols].to_vec();
    if offset > 0 {
        mark(&mut cells, 0, '<', style);
    }
    if offset + cols < all.len() {
        mark(&mut cells, cols - 1, '>', style);
    }
    let blank = style.cell(' ');
    if cells
        .first()
        .is_some_and(|c| c.width == CellWidth::WideSpacer)
    {
        cells[0] = blank.clone();
    }
    if cells.last().is_some_and(|c| c.width == CellWidth::Wide) {
        cells[cols - 1] = blank;
    }
    cells
}

/// Puts `ch` in `style` at `at` in `cells`, and a space in `style` in place
/// of the other half of a wide character it cuts.
fn mark(cells: &mut [Cell], at: usize, ch: char, style: BorderStyle) {
    let partner = match cells[at].width {
        CellWidth::Wide => at.checked_add(1),
        CellWidth::WideSpacer => at.checked_sub(1),
        CellWidth::Normal => None,
    };
    if let Some(cell) = partner.and_then(|p| cells.get_mut(p)) {
        *cell = style.cell(' ');
    }
    cells[at] = style.cell(ch);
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
        let cells = list_cells(&entries, both(&entry(" ")), Some(0), 20, STYLE);
        assert_eq!(chars(&cells), "0:sh* 1:vi-");
    }

    #[test]
    fn a_long_list_keeps_the_current_window_in_view() {
        let cells = list_cells(&ten_windows(), both(&[]), Some(8), 20, STYLE);
        assert_eq!(cells.len(), 20);
        assert_eq!(chars(&cells), "< 6:win 7:win 8:win>");
        assert_eq!(cells[0].bg, STYLE.bg);
        assert_eq!(cells[19].bg, STYLE.bg);

        let last = list_cells(&ten_windows(), both(&[]), Some(9), 20, STYLE);
        assert_eq!(chars(&last), "< 7:win 8:win 9:win ");
    }

    #[test]
    fn nothing_hidden_on_the_left_has_no_marker() {
        let cells = list_cells(&ten_windows(), both(&[]), Some(1), 20, STYLE);
        assert_eq!(chars(&cells), "0:win 1:win 2:win 3>");
    }

    #[test]
    fn a_current_entry_wider_than_the_list_starts_it() {
        let entries = [entry("0:a"), entry("1:abcdefghij"), entry("2:b")];
        let cells = list_cells(&entries, both(&[]), Some(1), 6, STYLE);
        assert_eq!(chars(&cells), "<:abc>");
    }

    #[test]
    fn a_wide_character_cut_at_the_list_edge_is_a_space() {
        let entries = [entry("世世世世"), entry("1:x")];
        let cells = list_cells(&entries, both(&[]), Some(1), 7, STYLE);
        assert_eq!(chars(&cells), "< 世 1:x");
        assert_eq!(cells[1].width, CellWidth::Normal);
        assert_eq!(cells[1].bg, STYLE.bg);

        let entries = [entry("0:a"), entry("世世")];
        let cells = list_cells(&entries, both(&[]), Some(0), 5, STYLE);
        assert_eq!(chars(&cells), "0:a >");
        assert_eq!(cells[3].width, CellWidth::Normal);
        assert_eq!(cells[3].bg, STYLE.bg);
    }

    #[test]
    fn no_columns_is_no_cells() {
        assert_eq!(list_cells(&ten_windows(), both(&[]), Some(3), 0, STYLE), []);
    }
}
