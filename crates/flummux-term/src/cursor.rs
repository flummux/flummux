//! Cursor motion, tab stops, and saving and restoring the cursor.
//!
//! Relative moves up and down stop at the scroll margins. Other moves are
//! clamped to the screen, or to the scroll region in origin mode. Every move
//! but CHT cancels a pending wrap. Tab counts are clamped to the columns
//! before looping.

use flummux_protocol::CellWidth;

use crate::cell::Pen;
use crate::charset::Charset;
use crate::terminal::{CursorState, Emulator};

/// What DECSC saves and DECRC restores: the cursor and whether a wrap is
/// pending, the pen, the character sets, which one is shifted to, and
/// origin mode.
#[derive(Debug, Clone, Default)]
pub(crate) struct Saved {
    /// `None` when nothing was saved: a restore then goes home, wherever
    /// lines have moved since (X51).
    pub(crate) cursor: Option<CursorState>,
    pen: Pen,
    charsets: [Charset; 4],
    shifted_to: usize,
    origin: bool,
}

/// DECSC and `CSI s`: saves the cursor.
pub(crate) fn save(emu: &mut Emulator) {
    emu.saved = Saved {
        cursor: Some(emu.cursor),
        pen: emu.pen,
        charsets: emu.charsets,
        shifted_to: emu.shifted_to,
        origin: emu.dec.origin,
    };
}

/// DECRC and `CSI u`: restores what was saved. With nothing saved it homes
/// the cursor and resets the pen and the character sets.
pub(crate) fn restore(emu: &mut Emulator) {
    let saved = emu.saved.clone();
    emu.cursor = saved.cursor.unwrap_or_default();
    emu.pen = saved.pen;
    emu.charsets = saved.charsets;
    emu.shifted_to = saved.shifted_to;
    emu.dec.origin = saved.origin;
}

/// Restores only the origin mode and shift that were saved, leaving the
/// cursor, pen and character sets as they are.
pub(crate) fn restore_modes(emu: &mut Emulator) {
    emu.shifted_to = emu.saved.shifted_to;
    emu.dec.origin = emu.saved.origin;
}

/// The column that erasing, inserting and deleting to the right, HT, CBT, BS
/// and CUB start from: the cursor's, or the one after it while a wrap is
/// pending and wrap mode is on. In the last column that is past the end of the
/// row, so, as in tmux and not in alacritty, they leave the row alone (X42).
/// BS and CUB step back from there, so one step from a full row lands on the
/// last column. A cursor restored after the pane was widened can have a wrap
/// pending left of the last column: they then start right of the character
/// printed there, which for a wide character printed in one column is after
/// its spacer (X2).
///
/// With wrap mode off the cursor is on the cell it last printed, which the
/// next character overwrites. Unlike in tmux, the wrap mode in force now
/// decides, not the one when the row was printed, and a wrap that a restored
/// cursor brings back counts.
pub(crate) fn effective_col(emu: &Emulator) -> u16 {
    let CursorState {
        row,
        col,
        pending_wrap,
    } = emu.cursor;
    if !pending_wrap || !emu.dec.wrap {
        return col;
    }
    let next = emu.grid.cell(row, col + 1);
    let on_wide = next.is_some_and(|cell| cell.width == CellWidth::WideSpacer);
    col + 1 + u16::from(on_wide)
}

/// BS: one column left of the [effective column](effective_col), stopping at
/// the first, cancelling a pending wrap (X42).
pub(crate) fn backspace(emu: &mut Emulator) {
    emu.cursor.col = effective_col(emu).saturating_sub(1);
    emu.cursor.pending_wrap = false;
}

/// CR: to the first column.
pub(crate) fn carriage_return(emu: &mut Emulator) {
    emu.cursor.col = 0;
    emu.cursor.pending_wrap = false;
}

/// The first and last row an addressed or sideways move can end on: the
/// region's in origin mode, the screen's otherwise.
fn row_limits(emu: &Emulator) -> (u16, u16) {
    let last = emu.grid.rows() - 1;
    if emu.dec.origin {
        let bottom = emu.region.bottom.saturating_sub(1).min(last);
        (emu.region.top.min(bottom), bottom)
    } else {
        (0, last)
    }
}

/// Moves to (`row`, `col`), clamped to the screen, or in origin mode to
/// the region's rows. `row` counts from the top of the screen.
pub(crate) fn goto(emu: &mut Emulator, row: u16, col: u16) {
    let (first, last) = row_limits(emu);
    emu.cursor = CursorState {
        row: row.clamp(first, last),
        col: col.min(emu.grid.cols() - 1),
        pending_wrap: false,
    };
}

/// Moves to (`row`, `col`), counted from the region's top row in origin
/// mode and from the screen's otherwise.
pub(crate) fn goto_origin(emu: &mut Emulator, row: u16, col: u16) {
    goto(emu, row.saturating_add(origin_row(emu)), col);
}

/// CUP and HVP: moves to (`row`, `col`) as [`goto_origin`] does, and notes
/// whether that is the top left.
pub(crate) fn address(emu: &mut Emulator, row: u16, col: u16) {
    goto_origin(emu, row, col);
    let home = emu.cursor == CursorState::default();
    emu.homed_at = home.then_some(emu.cells_written);
}

/// Whether the last CUP or HVP went to the top left and no cell has been
/// written since, as [`Emulator::homed_at`] tells it.
pub(crate) fn wrote_no_cell_since_home(emu: &Emulator) -> bool {
    emu.homed_at == Some(emu.cells_written)
}

/// The row that row numbers count from: the scroll region's top in origin
/// mode, the screen's first row otherwise.
pub(crate) fn origin_row(emu: &Emulator) -> u16 {
    if emu.dec.origin { emu.region.top } else { 0 }
}

/// The last row the cursor can reach without scrolling: the bottom of the
/// region if the cursor is above it, otherwise the bottom of the screen.
pub(crate) fn last_reachable_row(emu: &Emulator) -> u16 {
    let end = if emu.cursor.row < emu.region.bottom {
        emu.region.bottom
    } else {
        emu.grid.rows()
    };
    end - 1
}

/// CUU: `count` rows up. It stops at the top margin from there or below, and
/// at the screen's first row from above it, whatever origin mode is (X45).
pub(crate) fn up(emu: &mut Emulator, count: u16) {
    let row = emu.cursor.row;
    let first = if row < emu.region.top {
        0
    } else {
        emu.region.top
    };
    emu.cursor.row = row.saturating_sub(count).max(first);
    emu.cursor.pending_wrap = false;
}

/// CUD and VPR: `count` rows down. It stops at the bottom margin from there
/// or above, and at the screen's last row from below it, whatever origin mode
/// is (X45).
pub(crate) fn down(emu: &mut Emulator, count: u16) {
    let row = emu.cursor.row.saturating_add(count);
    emu.cursor.row = row.min(last_reachable_row(emu));
    emu.cursor.pending_wrap = false;
}

/// CUF and HPR: `count` columns right.
pub(crate) fn forward(emu: &mut Emulator, count: u16) {
    let CursorState { row, col, .. } = emu.cursor;
    goto(emu, row, col.saturating_add(count));
}

/// CUB: `count` columns left of the [effective column](effective_col) (X42).
pub(crate) fn backward(emu: &mut Emulator, count: u16) {
    let col = effective_col(emu).saturating_sub(count);
    goto(emu, emu.cursor.row, col);
}

/// CNL: to the first column, `count` rows down as [`down`] goes.
pub(crate) fn next_line(emu: &mut Emulator, count: u16) {
    down(emu, count);
    carriage_return(emu);
}

/// CPL: to the first column, `count` rows up as [`up`] goes.
pub(crate) fn previous_line(emu: &mut Emulator, count: u16) {
    up(emu, count);
    carriage_return(emu);
}

/// CHA and HPA: to column `col` of the cursor's row.
pub(crate) fn to_col(emu: &mut Emulator, col: u16) {
    goto(emu, emu.cursor.row, col);
}

/// VPA: to row `row`, keeping the column.
pub(crate) fn to_row(emu: &mut Emulator, row: u16) {
    goto_origin(emu, row, emu.cursor.col);
}

/// HT: from the [effective column](effective_col) to the next tab stop, or
/// the last column if there is none, cancelling a pending wrap. A blank cell
/// the tab starts from takes a tab character, unless it is the last. With the
/// cursor in the last column it does nothing, whether or not a wrap is
/// pending, as in tmux (X42).
pub(crate) fn tab(emu: &mut Emulator) {
    let last = emu.grid.cols() - 1;
    if emu.cursor.col == last {
        return;
    }
    let start = effective_col(emu);
    if start < last
        && let Some(cell) = emu.grid.cell_mut(emu.cursor.row, start)
        && cell.ch == ' '
    {
        cell.ch = '\t';
        emu.wrote(1);
    }
    emu.cursor.col = next_stop(emu, start);
    emu.cursor.pending_wrap = false;
}

/// CHT: `count` tab stops right, stopping at the last column. Unlike HT it
/// marks no cell, counts from the cursor's own column and keeps a pending
/// wrap.
pub(crate) fn forward_tabs(emu: &mut Emulator, count: u16) {
    let last = emu.grid.cols() - 1;
    for _ in 0..count.min(emu.grid.cols()) {
        if emu.cursor.col == last {
            break;
        }
        emu.cursor.col = next_stop(emu, emu.cursor.col);
    }
}

/// CBT: `count` tab stops left. With no stop to the left the cursor goes
/// to the first column (X21). It counts from the
/// [effective column](effective_col), at most the last, and cancels a pending
/// wrap, as in tmux (X42).
pub(crate) fn backward_tabs(emu: &mut Emulator, count: u16) {
    emu.cursor.col = effective_col(emu).min(emu.grid.cols() - 1);
    emu.cursor.pending_wrap = false;
    for _ in 0..count.min(emu.grid.cols()) {
        let col = emu.cursor.col;
        if col == 0 {
            break;
        }
        emu.cursor.col = (0..col).rev().find(|&c| is_stop(emu, c)).unwrap_or(0);
    }
}

/// HTS: makes the cursor's column a tab stop.
pub(crate) fn set_tab_stop(emu: &mut Emulator) {
    if let Some(stop) = emu.tabs.get_mut(usize::from(emu.cursor.col)) {
        *stop = true;
    }
}

/// TBC: clears the cursor column's tab stop (0) or every stop (3). Other
/// modes do nothing.
pub(crate) fn clear_tab_stops(emu: &mut Emulator, mode: u16) {
    match mode {
        0 => {
            if let Some(stop) = emu.tabs.get_mut(usize::from(emu.cursor.col)) {
                *stop = false;
            }
        }
        3 => emu.tabs.fill(false),
        _ => {}
    }
}

/// The first tab stop right of `col`, or the last column if there is none.
fn next_stop(emu: &Emulator, col: u16) -> u16 {
    let last = emu.grid.cols() - 1;
    (col + 1..last).find(|&c| is_stop(emu, c)).unwrap_or(last)
}

fn is_stop(emu: &Emulator, col: u16) -> bool {
    emu.tabs.get(usize::from(col)).copied().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use crate::Size;
    use crate::testing::{at, cell, restored_after_widening, rows, term, text};

    /// X42: alacritty wraps to the next row.
    #[test]
    fn x42_a_tab_with_a_wrap_pending_does_nothing() {
        for (cols, row) in [(5, "abcde"), (1, "a")] {
            for after in ["\tx", "\t\r\nx", "\t\t\tx"] {
                let t = term(cols, 3, format!("{row}{after}").as_bytes());
                assert_eq!(rows(&t), [row, "x", ""], "{row} {after:?}");
            }
        }
    }

    /// X42: alacritty puts a tab character in the blank cell.
    #[test]
    fn x42_a_tab_on_the_last_column_leaves_its_blank() {
        let t = term(5, 2, b"\x1b[1;5H\t");
        assert_eq!(at(&t), (0, 4));
        assert_eq!(cell(&t, 0, 4).ch, ' ');
    }

    /// X42: alacritty keeps the wrap pending, so the next character goes to
    /// the next row.
    #[test]
    fn x42_cbt_cancels_a_pending_wrap() {
        for (cols, bytes, row) in [
            (5, "abcde\x1b[Zx", "xbcde"),
            (9, "abcdefghi\x1b[Zx", "xbcdefghi"),
            (17, "abcdefghijklmnopq\x1b[Zx", "abcdefghxjklmnopq"),
            (1, "a\x1b[Zx", "x"),
        ] {
            let t = term(cols, 2, bytes.as_bytes());
            assert_eq!(rows(&t), [row, ""], "{bytes:?}");
        }
    }

    #[test]
    fn x42_tab_counts_and_cleared_stops() {
        let t = term(
            20,
            3,
            b"\x1b[20Ga\x1b[Zb\x1b[2Zc\x1b[0Zd\x1b[99Ze\r\nabcdefghijklmnopqrst\x1b[Zf",
        );
        assert_eq!(
            rows(&t),
            ["e       d       b  a", "abcdefghijklmnopfrst", ""]
        );
        let t = term(
            20,
            3,
            b"\x1b[9G\x1b[0g\r\ta\x1b[17G\x1b[g\r\n\tb\x1b[3g\x1b[5g\x1b[1g\r\n\tc\x1b[Zd",
        );
        assert_eq!(
            rows(&t),
            [
                "\t               a",
                "\t                  b",
                "d                  c"
            ]
        );
        let t = term(12, 2, b"\t\t\tx\r\n\x1b[5I\x1b[5Iy\x1b[Z\x1b[Zz");
        assert_eq!(rows(&t), ["\t       \t  x", "z          y"]);
    }

    /// Widening leaves the wrap of a saved cursor pending, in what is then
    /// the middle of the row. As in tmux, HT and CBT count from the column
    /// after it, and the next character stays on the row.
    #[test]
    fn x42_a_tab_from_a_wrap_restored_after_widening_cancels_it() {
        for (cols, before, after, row) in [
            ((5, 20), "abcde\x1b7fgh", "\tx", "abcdefghx"),
            ((5, 20), "abcde\x1b7", "\tx", "abcde\t  x"),
            ((5, 6), "abcde\x1b7", "\t", "abcde"),
            ((5, 6), "abcde\x1b7", "\tx", "abcdex"),
            ((8, 20), "abcdefgh\x1b7ij", "\tx", "abcdefghij      x"),
            ((9, 20), "abcdefghi\x1b7jk", "\x1b[Zx", "abcdefghxjk"),
        ] {
            let t = restored_after_widening(cols, before, after);
            assert_eq!(rows(&t), [row, "", ""], "{cols:?} {before:?} {after:?}");
        }
    }

    /// A wrap restored behind a wide character printed in one column is
    /// behind both of its columns after widening (X2).
    #[test]
    fn x2_a_tab_from_a_wrap_restored_after_widening_keeps_a_wide_character() {
        let blank_after = "中 \t     x";
        for (cols, after, row) in [(2, "\t", "中"), (3, "\t", "中"), (20, "\tx", blank_after)] {
            let t = restored_after_widening((1, cols), "中\x1b7", after);
            assert_eq!(rows(&t), [row, "", ""], "{cols} {after:?}");
            assert_eq!(cell(&t, 0, 1).ch, ' ', "{cols} {after:?}");
        }
    }

    /// X42: alacritty steps back from the last column.
    #[test]
    fn x42_bs_and_cub_step_back_from_past_a_full_row() {
        for (cols, row, back, end) in [
            (5, "abcde", "\x08", "abcdx"),
            (5, "abcde", "\x1b[D", "abcdx"),
            (5, "abcde", "\x1b[0D", "abcdx"),
            (5, "abcde", "\x08\x08", "abcxe"),
            (5, "abcde", "\x1b[2D", "abcxe"),
            (5, "abcde", "\x1b[5D", "xbcde"),
            (5, "abcde", "\x1b[65535D", "xbcde"),
            (5, "abc中", "\x08", "abc x"),
            (5, "abc中", "\x1b[D", "abc x"),
            (5, "abc中", "\x08\x08", "abcx"),
            (5, "abc中", "\x1b[2D", "abcx"),
            (1, "a", "\x08", "x"),
            (1, "a", "\x1b[D", "x"),
        ] {
            let t = term(cols, 3, format!("{row}{back}x").as_bytes());
            assert_eq!(rows(&t), [end, "", ""], "{row} {back:?}");
        }
    }

    #[test]
    fn x42_one_step_back_from_a_full_row_is_the_last_column() {
        for back in ["\x08", "\x1b[D"] {
            let t = term(5, 3, format!("abcde{back}").as_bytes());
            assert_eq!(at(&t), (0, 4), "{back:?}");
        }
    }

    /// tmux goes by the mode in force when the row was printed. In one column
    /// the step back does not move, but still cancels the wrap.
    #[test]
    fn x42_the_wrap_mode_at_the_step_back_decides() {
        for back in ["\x08", "\x1b[D"] {
            for (feed, end) in [
                ("\x1b[?7labcde", "abcxe"),
                ("\x1b[?7labc中", "abcx"),
                ("abcde\x1b[?7l", "abcxe"),
                ("\x1b[?7labcde\x1b[?7h", "abcdx"),
            ] {
                let t = term(5, 3, format!("{feed}{back}x").as_bytes());
                assert_eq!(rows(&t), [end, "", ""], "{feed:?} {back:?}");
            }
            let t = term(1, 2, format!("\x1b[?7la{back}\x1b[?7hx").as_bytes());
            assert_eq!(rows(&t), ["x", ""], "{back:?}");
        }
    }

    /// tmux puts a cursor restored at the same width on the last column. After
    /// widening it steps back from the column after the character, as here,
    /// but it prints no wide character in one column (X2), so that row is not
    /// tmux's.
    #[test]
    fn x42_bs_and_cub_step_back_from_a_restored_wrap() {
        for back in ["\x08", "\x1b[D"] {
            let after = format!("{back}x");
            for restored in ["\x1b7\x1b[H\x1b8", "\x1b[?1049h\x1b[?1049l"] {
                let t = term(5, 3, format!("abcde{restored}{after}").as_bytes());
                assert_eq!(rows(&t), ["abcdx", "", ""], "{restored:?} {back:?}");
            }
            for (cols, before, row) in [
                ((5, 20), "abcde\x1b7fgh", "abcdxfgh"),
                ((1, 20), "中\x1b7", " x"),
            ] {
                let t = restored_after_widening(cols, before, &after);
                assert_eq!(rows(&t), [row, "", ""], "{before:?} {back:?}");
            }
        }
    }

    /// The golden cases `backspace at the last column`, `cub` and `motion
    /// cancels a pending wrap`, whose files held alacritty's answers.
    #[test]
    fn x42_moves_from_a_full_row_as_in_the_golden_cases() {
        let t = term(5, 3, b"abcde\x08z\x08\x08y");
        assert_eq!(rows(&t), ["abcyz", "", ""]);
        let t = term(10, 3, b"\x1b[1;10Ha\x1b[Db\x1b[3Dc\x1b[0Dd\x1b[99De");
        assert_eq!(rows(&t), ["e      d b", "", ""]);
        let t = term(
            5,
            3,
            b"abcde\x1b[Cx\x1b[2;1Hfghij\x1b[Dy\x1b[3;1Hklmno\x1b[3Gz",
        );
        assert_eq!(rows(&t), ["abcdx", "fghiy", "klzno"]);
    }

    /// X45: alacritty stops these at the screen's edges.
    #[test]
    fn x45_a_relative_move_from_inside_the_margins_stops_there() {
        for (bytes, end) in [
            ("\x1b[3;5r\x1b[5;4H\x1b[99A", (2, 3)),
            ("\x1b[3;5r\x1b[5;4H\x1b[A", (3, 3)),
            ("\x1b[3;5r\x1b[5;4H\x1b[65535A", (2, 3)),
            ("\x1b[3;5r\x1b[3;4H\x1b[A", (2, 3)),
            ("\x1b[3;5r\x1b[5;4H\x1b[99F", (2, 0)),
            ("\x1b[2;4r\x1b[3;4H\x1b[99B", (3, 3)),
            ("\x1b[2;4r\x1b[2;4H\x1b[B", (2, 3)),
            ("\x1b[2;4r\x1b[2;4H\x1b[0B", (2, 3)),
            ("\x1b[2;4r\x1b[3;4H\x1b[65535B", (3, 3)),
            ("\x1b[2;4r\x1b[4;4H\x1b[B", (3, 3)),
            ("\x1b[2;4r\x1b[3;4H\x1b[99e", (3, 3)),
            ("\x1b[2;4r\x1b[3;4H\x1b[99E", (3, 0)),
        ] {
            assert_eq!(at(&term(10, 6, bytes.as_bytes())), end, "{bytes:?}");
        }
    }

    /// X45: a move into the region stops at its far margin, and one away
    /// from it at the screen's edge. alacritty stops both at the edge.
    #[test]
    fn x45_a_relative_move_from_outside_the_margins() {
        for (bytes, end) in [
            ("\x1b[3;5r\x1b[2;4H\x1b[99A", (0, 3)),
            ("\x1b[3;5r\x1b[1;4H\x1b[99B", (4, 3)),
            ("\x1b[3;5r\x1b[1;4H\x1b[99E", (4, 0)),
            ("\x1b[2;4r\x1b[6;4H\x1b[99A", (1, 3)),
            ("\x1b[2;4r\x1b[6;4H\x1b[99F", (1, 0)),
            ("\x1b[2;4r\x1b[5;4H\x1b[99B", (5, 3)),
        ] {
            assert_eq!(at(&term(10, 6, bytes.as_bytes())), end, "{bytes:?}");
        }
    }

    /// X45: DECRC can bring back origin mode with the cursor outside a
    /// region set since. A relative move then starts from the cursor's row,
    /// as with origin mode off, where alacritty jumps into the region.
    #[test]
    fn x45_a_relative_move_from_outside_the_margins_in_origin_mode() {
        for (row, margins, step, end) in [
            (2, "3;5", "\x1b[A", (0, 3)),
            (2, "3;5", "\x1b[B", (2, 3)),
            (1, "3;5", "\x1b[99E", (4, 0)),
            (6, "2;4", "\x1b[A", (4, 3)),
            (5, "2;4", "\x1b[B", (5, 3)),
            (6, "2;4", "\x1b[99F", (1, 0)),
        ] {
            let bytes = format!("\x1b[?6h\x1b[{row};4H\x1b7\x1b[{margins}r\x1b8{step}");
            assert_eq!(at(&term(10, 6, bytes.as_bytes())), end, "{bytes:?}");
        }
    }

    /// X45: a move the margin stops still cancels a pending wrap, as in tmux.
    #[test]
    fn x45_a_move_stopped_at_a_margin_cancels_a_pending_wrap() {
        for (row, step, line) in [
            (4, "\x1b[B", "abcdX"),
            (2, "\x1b[A", "abcdX"),
            (4, "\x1b[E", "Xbcde"),
            (2, "\x1b[F", "Xbcde"),
        ] {
            let bytes = format!("\x1b[2;4r\x1b[{row};1Habcde{step}X");
            let t = term(5, 6, bytes.as_bytes());
            assert_eq!(text(&t, row - 1), line, "{bytes:?}");
        }
    }

    /// X45: a program run above a row another reserved, as apt does for its
    /// progress bar, stays off that row. alacritty writes over it.
    #[test]
    fn x45_cursor_down_leaves_a_reserved_row_alone() {
        for (step, last) in [("\x1b[B", "lastx"), ("\x1b[E", "xast")] {
            let bytes = format!("\x1b[1;3r\x1b[4;1Hstatus\x1b[3;1Hlast{step}x");
            let t = term(10, 4, bytes.as_bytes());
            assert_eq!(rows(&t), ["", "", last, "status"], "{step:?}");
        }
    }

    /// CUP and VPA still reach rows outside the margins.
    #[test]
    fn addressing_a_row_passes_the_margins_without_origin_mode() {
        for (bytes, end) in [
            ("\x1b[2;4r\x1b[3;4H\x1b[6;4H", (5, 3)),
            ("\x1b[2;4r\x1b[3;4H\x1b[6d", (5, 3)),
            ("\x1b[3;5r\x1b[4;4H\x1b[1d", (0, 3)),
        ] {
            assert_eq!(at(&term(10, 6, bytes.as_bytes())), end, "{bytes:?}");
        }
    }

    /// Once the margins are the whole screen again, relative moves reach its
    /// edges.
    #[test]
    fn relative_moves_reach_the_edges_without_margins() {
        for gone in ["\x1b[r", "\x1bc"] {
            let bytes = format!("\x1b[2;4r{gone}\x1b[3;4H\x1b[99B");
            assert_eq!(at(&term(10, 6, bytes.as_bytes())), (5, 3), "{gone:?}");
        }
        let mut t = term(10, 6, b"\x1b[2;4r");
        t.resize(Size::new(10, 8));
        t.feed(b"\x1b[3;4H\x1b[99B");
        assert_eq!(at(&t), (7, 3));
        t.feed(b"\x1b[99A");
        assert_eq!(at(&t), (0, 3));
        assert_eq!(at(&term(5, 1, b"ab\x1b[99B\x1b[99A")), (0, 2));
    }
}
