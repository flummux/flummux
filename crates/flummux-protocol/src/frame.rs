//! Screen updates sent from the server to a client.

use flummux_types::{Cell, Cursor, Size};
use serde::{Deserialize, Serialize};

/// Terminal modes the client sets on its host terminal, which encodes the
/// keys and pastes it sends by them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermModes {
    /// Application cursor keys.
    pub app_cursor: bool,
    /// Application keypad.
    pub app_keypad: bool,
    /// Bracketed paste.
    pub bracketed_paste: bool,
}

/// A horizontal run of changed cells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellRun {
    /// Zero-based row of the first cell.
    pub row: u16,
    /// Zero-based column of the first cell.
    pub col: u16,
    /// The cells, left to right.
    pub cells: Vec<Cell>,
}

/// A screen update for one client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameUpdate {
    /// Size of the screen the runs apply to.
    pub size: Size,
    /// Whether the runs replace the whole screen rather than patch it.
    pub full: bool,
    /// Changed cells.
    pub runs: Vec<CellRun>,
    /// Cursor state.
    pub cursor: Cursor,
    /// Terminal modes.
    pub modes: TermModes,
}

/// A wide `ch` with two combining marks, bold reverse, a true-colour
/// foreground and a palette background: a cell that uses every field.
#[cfg(test)]
pub(crate) fn fully_marked(ch: char) -> Cell {
    use crate::{Attrs, CellWidth, Color};

    Cell {
        ch,
        zerowidth: vec!['\u{301}', '\u{302}'].into(),
        width: CellWidth::Wide,
        fg: Color::Rgb(1, 2, 3),
        bg: Color::Indexed(4),
        attrs: Attrs::BOLD | Attrs::REVERSE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Attrs, CellWidth, Color, CursorShape, CursorStyle, MAX_COLS, MAX_ROWS, MAX_ZEROWIDTH, Marks,
    };

    #[test]
    fn a_wire_size_out_of_range_decodes_clamped_as_size_new_clamps() {
        let sizes = [
            (0, 0),
            (u16::MAX, u16::MAX),
            (MAX_COLS + 1, 0),
            (0, MAX_ROWS + 1),
            (80, 24),
        ];
        for (cols, rows) in sizes {
            let wire = postcard::to_stdvec(&Size { cols, rows }).unwrap();
            let decoded: Size = postcard::from_bytes(&wire).unwrap();
            assert_eq!(decoded, Size::new(cols, rows));

            let message =
                postcard::to_stdvec(&crate::ClientMessage::Resize(Size { cols, rows })).unwrap();
            let decoded: crate::ClientMessage = postcard::from_bytes(&message).unwrap();
            assert_eq!(decoded, crate::ClientMessage::Resize(Size::new(cols, rows)));
        }
    }

    #[test]
    fn cell_encoding_is_unchanged() {
        let marked = fully_marked('e');
        for (cell, bytes) in [
            (Cell::blank(), &[1, 32, 0, 0, 0, 0, 0][..]),
            (
                marked,
                &[1, 101, 2, 2, 204, 129, 2, 204, 130, 1, 2, 1, 2, 3, 1, 4, 33],
            ),
        ] {
            assert_eq!(postcard::to_stdvec(&cell).unwrap(), bytes);
            assert_eq!(postcard::from_bytes::<Cell>(bytes).unwrap(), cell);
        }
    }

    #[test]
    fn cursor_encoding_is_unchanged() {
        let shaped = |shape, blinking| CursorStyle::Shaped { shape, blinking };
        for (style, bytes) in [
            (CursorStyle::Default, &[1, 2, 1, 0][..]),
            (
                CursorStyle::DefaultShape { blinking: true },
                &[1, 2, 1, 1, 1],
            ),
            (shaped(CursorShape::Block, false), &[1, 2, 1, 2, 0, 0]),
            (shaped(CursorShape::Underline, true), &[1, 2, 1, 2, 1, 1]),
            (shaped(CursorShape::Bar, false), &[1, 2, 1, 2, 2, 0]),
        ] {
            let cursor = Cursor {
                row: 1,
                col: 2,
                visible: true,
                style,
            };
            assert_eq!(postcard::to_stdvec(&cursor).unwrap(), bytes, "{style:?}");
        }
    }

    #[test]
    fn decoding_rejects_more_marks_than_the_cap() {
        let at_cap = Marks::from(vec!['\u{301}'; MAX_ZEROWIDTH]);
        let bytes = postcard::to_stdvec(&at_cap).unwrap();
        assert_eq!(postcard::from_bytes::<Marks>(&bytes).unwrap(), at_cap);
        let over = Marks::from(vec!['\u{301}'; MAX_ZEROWIDTH + 1]);
        let bytes = postcard::to_stdvec(&over).unwrap();
        assert!(postcard::from_bytes::<Marks>(&bytes).is_err());
    }

    #[test]
    fn full_frame_of_worst_case_cells_at_the_cap_fits_one_message() {
        let every_bit: Attrs =
            postcard::from_bytes(&postcard::to_stdvec(&u16::MAX).unwrap()).unwrap();
        let worst = Cell {
            ch: char::MAX,
            zerowidth: vec![char::MAX; MAX_ZEROWIDTH].into(),
            width: CellWidth::WideSpacer,
            fg: Color::Rgb(255, 255, 255),
            bg: Color::Rgb(255, 255, 255),
            attrs: every_bit,
        };
        let size = Size::new(u16::MAX, u16::MAX);
        let runs = (0..size.rows)
            .map(|row| CellRun {
                row,
                col: 0,
                cells: vec![worst.clone(); usize::from(size.cols)],
            })
            .collect();
        let frame = FrameUpdate {
            size,
            full: true,
            runs,
            cursor: Cursor {
                row: u16::MAX,
                col: u16::MAX,
                visible: true,
                style: CursorStyle::default(),
            },
            modes: TermModes::default(),
        };
        let len = postcard::to_stdvec(&frame).unwrap().len();
        assert!(len < crate::MAX_MESSAGE_LEN as usize, "{len} bytes");
    }
}
