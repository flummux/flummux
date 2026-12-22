//! Drawing `choose-tree`'s lines: the glyphs that hang an item off its
//! parent, and the cells of a line.

use flummux_config::BorderLines;
use flummux_protocol::Cell;

use super::message::MESSAGE_STYLE;
use super::style::BorderStyle;
use super::text::styled_cells;
use crate::format::Span;

/// The pieces of text that draw a tree's branches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Glyphs {
    /// An item with a later sibling.
    pub(crate) tee: &'static str,
    /// An item with no later sibling.
    pub(crate) corner: &'static str,
    /// Under an ancestor with a later sibling.
    pub(crate) rail: &'static str,
    /// Under an ancestor with no later sibling.
    pub(crate) gap: &'static str,
}

impl Glyphs {
    /// The glyphs for a set of border lines: ASCII for
    /// [`BorderLines::Simple`], thin lines for every other set.
    pub(crate) fn for_lines(lines: BorderLines) -> Glyphs {
        match lines {
            BorderLines::Simple => Glyphs {
                tee: "|-> ",
                corner: "`-> ",
                rail: "|   ",
                gap: "    ",
            },
            BorderLines::Single | BorderLines::Double | BorderLines::Heavy => Glyphs {
                tee: "├─> ",
                corner: "└─> ",
                rail: "│   ",
                gap: "    ",
            },
        }
    }
}

/// The cells of a tree's line on a row of `cols` columns: `prefix`, then
/// `spans`, padded to the width. `prefix` and the padding are in the default
/// style, or in [`MESSAGE_STYLE`] when the line is `selected`, so the
/// selected line is reverse across the row.
pub(crate) fn line_cells(prefix: &str, spans: Vec<Span>, cols: u16, selected: bool) -> Vec<Cell> {
    let base = if selected {
        MESSAGE_STYLE
    } else {
        BorderStyle::default()
    };
    let head = Span {
        style: base,
        text: prefix.to_owned(),
    };
    let mut cells = styled_cells(&[vec![head], spans].concat(), cols);
    let pad = Cell {
        fg: base.fg,
        bg: base.bg,
        attrs: base.attrs,
        ..Cell::blank()
    };
    cells.resize(usize::from(cols), pad);
    cells
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{Attrs, Cell, Color};

    use super::line_cells;
    use crate::format::Span;
    use crate::render::{BorderStyle, MESSAGE_STYLE};

    fn text(cells: &[Cell]) -> String {
        cells.iter().map(|cell| cell.ch).collect()
    }

    #[test]
    fn a_line_is_its_prefix_then_its_spans_padded_to_the_width() {
        let red = BorderStyle {
            fg: Color::Indexed(1),
            ..BorderStyle::default()
        };
        let spans = vec![Span {
            style: red,
            text: "x".to_owned(),
        }];
        let cells = line_cells("ab", spans, 5, false);
        assert_eq!(text(&cells), "abx  ");
        assert_eq!((cells[0].ch, cells[0].attrs), ('a', Attrs::EMPTY));
        assert_eq!(cells[2].fg, Color::Indexed(1));
        assert_eq!(cells[4], Cell::blank());
    }

    #[test]
    fn a_selected_line_is_reverse_to_its_end() {
        let spans = vec![Span {
            style: MESSAGE_STYLE,
            text: "x".to_owned(),
        }];
        let cells = line_cells("ab", spans, 6, true);
        assert_eq!(cells.len(), 6);
        assert!(cells.iter().all(|cell| cell.attrs.contains(Attrs::REVERSE)));
    }

    #[test]
    fn a_line_too_long_is_cut_at_the_width() {
        let spans = vec![Span {
            style: BorderStyle::default(),
            text: "cdef".to_owned(),
        }];
        assert_eq!(text(&line_cells("ab", spans, 3, false)), "abc");
    }
}
