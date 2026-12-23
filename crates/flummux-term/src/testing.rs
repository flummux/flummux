//! Helpers shared by the unit tests.

use flummux_protocol::Cell;

use crate::grid::End;
use crate::{Config, Size, Terminal};

/// The configuration tests use unless they test a limit.
pub(crate) const CONFIG: Config = Config { history: 100 };

/// A `cols` x `rows` terminal fed `bytes`.
pub(crate) fn term(cols: u16, rows: u16, bytes: &[u8]) -> Terminal {
    let mut t = Terminal::new(Size::new(cols, rows), CONFIG);
    t.feed(bytes);
    t
}

/// A terminal of `cols.0` columns and 3 rows fed `before`, widened to
/// `cols.1` columns with the cursor `before` saved, then restored and fed
/// `after`.
pub(crate) fn restored_after_widening(cols: (u16, u16), before: &str, after: &str) -> Terminal {
    let mut t = term(cols.0, 3, before.as_bytes());
    t.resize(Size::new(cols.1, 3));
    t.feed(format!("\x1b[H\x1b8{after}").as_bytes());
    t
}

/// A 6 x 2 terminal keeping 3 lines of history, its view back one line
/// to show `top` and `uvwxyz`, under two lines that fill their rows.
/// Narrowed to 3 columns, the history limit drops those two.
pub(crate) fn scrolled_back_under_two_full_lines() -> Terminal {
    let mut t = Terminal::new(Size::new(6, 2), Config { history: 3 });
    t.feed(b"aaaaaa\r\nbbbbbb\r\ntop\r\nuvwxyz\r\nn");
    t.scroll(1);
    t
}

/// The base characters of view row `row`, trailing spaces trimmed.
pub(crate) fn text(t: &Terminal, row: u16) -> String {
    let line: String = t.view_row(row).iter().map(|c| c.ch).collect();
    line.trim_end_matches(' ').to_owned()
}

/// View cell (`row`, `col`). Any cell past the end of the view row reads as
/// a default blank, so an index past the screen does not fail here.
pub(crate) fn cell(t: &Terminal, row: u16, col: u16) -> &Cell {
    static BLANK: Cell = Cell::blank();
    t.view_row(row).get(usize::from(col)).unwrap_or(&BLANK)
}

/// Whether the last cell of screen row `row` of `t` is padding for a
/// wide character on the row below.
pub(crate) fn pads(t: &Terminal, row: u16) -> bool {
    let last = t.size().cols - 1;
    let grid = &t.emulator().grid;
    grid.row(row)
        .is_some_and(|line| line.has(last, End::Padding))
}

/// The cursor's (row, column).
pub(crate) fn at(t: &Terminal) -> (u16, u16) {
    let c = t.cursor();
    (c.row, c.col)
}

/// The text of every view row, trailing spaces trimmed.
pub(crate) fn rows(t: &Terminal) -> Vec<String> {
    (0..t.size().rows).map(|row| text(t, row)).collect()
}

/// What a `cols` x `rows` terminal writes back when fed `bytes`.
pub(crate) fn replies(cols: u16, rows: u16, bytes: &[u8]) -> String {
    let mut t = Terminal::new(Size::new(cols, rows), CONFIG);
    String::from_utf8_lossy(&t.feed(bytes)).into_owned()
}
