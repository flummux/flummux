//! Line feeds, scrolling, erasing, and inserting and deleting cells and
//! rows.
//!
//! Every count is clamped to the screen before any work is done, so a
//! sequence costs O(screen area), save ED 3, which drops the history and
//! costs O(history). Erased cells take
//! the pen's background. An edit that cuts a wide character in half blanks
//! the other half.

use flummux_protocol::Cell;

use crate::cell::blank_with_bg;
use crate::cursor;
use crate::terminal::{CursorState, Emulator, Region};

/// LF: one row down, scrolling the region when the cursor is on its bottom
/// row. Below the region the cursor stops at the bottom of the screen. A
/// pending wrap stays pending.
pub(crate) fn linefeed(emu: &mut Emulator) {
    if emu.cursor.row + 1 == emu.region.bottom {
        cut_wrap(emu, emu.region.bottom);
    }
    wrap_down(emu);
}

/// The line feed of a line that wraps: moves as [`linefeed`] does, but the
/// line goes on on the next row, so it is not cut (X48).
pub(crate) fn wrap_down(emu: &mut Emulator) {
    let next = emu.cursor.row + 1;
    if next == emu.region.bottom {
        scroll_region(emu, 1, true);
    } else if next < emu.grid.rows() {
        emu.cursor.row = next;
    }
}

/// SU: moves the scroll region's rows up by `lines`, filling the bottom with
/// blank rows in the pen's background.
pub(crate) fn scroll_up(emu: &mut Emulator, lines: u16) {
    cut_wrap(emu, emu.region.bottom);
    scroll_region(emu, lines, true);
}

/// SD, and the scroll of a reverse index: moves the scroll region's rows
/// down by `lines`, filling the top with blank rows in the pen's
/// background.
pub(crate) fn scroll_down(emu: &mut Emulator, lines: u16) {
    scroll_region(emu, lines, false);
}

/// Scrolls the region by `lines`, at most its height, up or down.
fn scroll_region(emu: &mut Emulator, lines: u16, up: bool) {
    let region = emu.region;
    let lines = lines.min(region.bottom - region.top);
    if up {
        lift(emu, region.top, region.bottom, lines, Lifted::Scrolled);
    } else {
        lower(emu, region.top, region.bottom, lines);
    }
    emu.wrote(usize::from(lines) * usize::from(emu.grid.cols()));
}

/// Why [`lift`] takes rows off the top, which decides whether they are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lifted {
    /// Output scrolled away, or the screen was cleared.
    Scrolled,
    /// A program deleted them.
    Deleted,
}

/// Moves rows `top..bottom` up by `lines`, filling the bottom with blank
/// rows in the pen's background. On the primary screen, rows
/// [`Lifted::Scrolled`] off the top go to history, whatever the region
/// (X49). Those from below the top row go between the lines there and the
/// screen, which ends the line of history that went on on the top row, and
/// ends one whose rest is still in the region until that follows. Any others
/// are dropped. Unless rows went to history from the top row, the line that
/// wrapped onto the first row lifted ends.
fn lift(emu: &mut Emulator, top: u16, bottom: u16, lines: u16, lifted: Lifted) {
    let blank = blank(emu);
    if lifted == Lifted::Deleted || emu.modes.alt_screen {
        emu.grid.scroll_up(top, bottom, lines, &blank, drop);
        cut_wrap(emu, top);
        return;
    }
    let below_top_row = top > 0;
    let history = &mut emu.history;
    if below_top_row && let Some(next) = emu.grid.row(top) {
        history.rejoin(next);
    }
    emu.grid
        .scroll_up(top, bottom, lines, &blank, |row| history.push(row));
    if below_top_row {
        if let Some(rest) = emu.grid.shared_rows().nth(usize::from(top)) {
            history.part(rest);
        }
        cut_wrap(emu, top);
    }
}

/// Moves rows `top..bottom` down by `lines`, dropping the bottom ones and
/// filling the top with blank rows in the pen's background.
fn lower(emu: &mut Emulator, top: u16, bottom: u16, lines: u16) {
    let blank = blank(emu);
    emu.grid.scroll_down(top, bottom, lines, &blank);
    if lines == 0 {
        return;
    }
    cut_wrap(emu, top);
    let bottom = bottom.min(emu.grid.rows());
    let first_dropped = if lines < bottom.saturating_sub(top) {
        bottom
    } else {
        top
    };
    cut_wrap(emu, first_dropped);
}

/// X17, X36: the row the line above `row` wrapped onto was scrolled away,
/// deleted or cleared, so that line no longer wraps, and a later, unrelated
/// row never joins it on a resize. Or the line's own rows are about to
/// scroll away from `row`, which stays where it is (X48).
/// Its padding goes too, where alacritty keeps it and narrowing then wraps
/// the line again (X31).
fn cut_wrap(emu: &mut Emulator, row: u16) {
    if let Some(line) = emu.line_before(row) {
        line.clear_continuation();
    }
}

/// RI: one row up, scrolling the region down when the cursor is on its top
/// row. A pending wrap stays pending.
pub(crate) fn reverse_index(emu: &mut Emulator) {
    if emu.cursor.row == emu.region.top {
        scroll_down(emu, 1);
    } else {
        emu.cursor.row = emu.cursor.row.saturating_sub(1);
    }
}

/// DECSTBM: sets the scroll region to rows `top` to `bottom`, counted from
/// 1 and inclusive, and homes the cursor. Rows past the screen are cut to
/// it, and a region that, once cut, spans fewer than two rows is ignored,
/// leaving the margins and the cursor as they are (X23).
pub(crate) fn set_region(emu: &mut Emulator, top: u16, bottom: u16) {
    let rows = emu.grid.rows();
    let region = Region {
        top: top.saturating_sub(1).min(rows),
        bottom: bottom.min(rows),
    };
    if region.bottom.saturating_sub(region.top) < 2 {
        return;
    }
    emu.region = region;
    cursor::goto_origin(emu, 0, 0);
}

/// DECALN: fills the screen with `E` in the default colours, resets the
/// scroll region to the whole screen and homes the cursor. Origin mode is
/// left as it is.
pub(crate) fn align_test(emu: &mut Emulator) {
    let fill = Cell {
        ch: 'E',
        ..Cell::default()
    };
    let area = emu.grid.fill_rows(0..emu.grid.rows(), &fill);
    emu.wrote(area);
    emu.region = Region::full(emu.grid.rows());
    cursor::goto_origin(emu, 0, 0);
}

/// DECCOLM: resets the scroll region to the whole screen, homes the cursor,
/// cancelling a pending wrap, and clears the screen, whatever its height
/// (X28). The width stays as it is.
pub(crate) fn column_mode(emu: &mut Emulator) {
    emu.region = Region::full(emu.grid.rows());
    cursor::goto_origin(emu, 0, 0);
    reset_rows(emu, 0, emu.grid.rows());
}

/// IL: inserts `count` blank rows at the cursor's, pushing the rows below
/// it down and off the bottom of the region. Outside the region it does
/// nothing.
pub(crate) fn insert_lines(emu: &mut Emulator, count: u16) {
    shift_lines(emu, count, true);
}

/// DL: deletes `count` rows from the cursor's down, pulling the rows below
/// them up and filling the bottom of the region with blank rows. Outside
/// the region it does nothing. The deleted rows never go to history, as in
/// tmux and not in alacritty (X44).
pub(crate) fn delete_lines(emu: &mut Emulator, count: u16) {
    shift_lines(emu, count, false);
}

/// Moves the rows from the cursor's to the bottom of the region by
/// `count`, at most the rows there are, down when `insert` and up
/// otherwise, and blanks the rows left behind.
fn shift_lines(emu: &mut Emulator, count: u16, insert: bool) {
    let (row, region) = (emu.cursor.row, emu.region);
    if !region.contains(row) {
        return;
    }
    let lines = count.min(region.bottom - row);
    if insert {
        lower(emu, row, region.bottom, lines);
    } else {
        cut_wrap(emu, region.bottom);
        lift(emu, row, region.bottom, lines, Lifted::Deleted);
    }
    emu.wrote(usize::from(lines) * usize::from(emu.grid.cols()));
}

/// ICH: inserts `count` blank cells at the cursor's
/// [effective column](cursor::effective_col), pushing the rest of the row
/// right and off its end. Past the last column it does nothing.
pub(crate) fn insert_blank(emu: &mut Emulator, count: u16) {
    shift_cells(emu, count, true);
}

/// DCH: deletes `count` cells from the cursor's
/// [effective column](cursor::effective_col) on, pulling the rest of the row
/// left and filling its end with blanks. Past the last column it does nothing.
pub(crate) fn delete_chars(emu: &mut Emulator, count: u16) {
    shift_cells(emu, count, false);
}

/// Moves the cells from the cursor's [effective column](cursor::effective_col)
/// to the end of the row by `count`, at most the cells there are, right when
/// `insert` and left otherwise, and blanks the cells left behind. The row's
/// last cell is replaced, so the row no longer wraps. Deleting every cell of
/// the row also ends the line that wrapped onto it (X36); as in tmux,
/// inserting does so only where the row is one cell. Past the last column it
/// does nothing.
fn shift_cells(emu: &mut Emulator, count: u16, insert: bool) {
    let blank = blank(emu);
    let col = usize::from(cursor::effective_col(emu));
    let Some(line) = emu.grid.row_mut(emu.cursor.row) else {
        return;
    };
    let Some(tail) = line.cells.get_mut(col..) else {
        return;
    };
    let count = usize::from(count).min(tail.len());
    let vacated = if insert {
        tail.rotate_right(count);
        0..count
    } else {
        tail.rotate_left(count);
        tail.len() - count..tail.len()
    };
    tail[vacated].fill(blank);
    let moved = tail.len();
    let whole_row = col == 0 && count == moved && (!insert || moved == 1);
    line.shift_ends(col, count, insert);
    let fixed = line.blank_orphans();
    emu.wrote(moved + fixed);
    if whole_row {
        cut_wrap(emu, emu.cursor.row);
    }
}

/// ECH: blanks `count` cells from the cursor's
/// [effective column](cursor::effective_col) on, stopping at the end of the
/// row. Past the last column it does nothing.
pub(crate) fn erase_chars(emu: &mut Emulator, count: u16) {
    let col = usize::from(cursor::effective_col(emu));
    erase_cells(emu, emu.cursor.row, col, col + usize::from(count));
}

/// EL: blanks the cursor's row from the cursor to the end (0), from the
/// start to the cursor (1) or all of it (2). Erasing to the end starts from
/// the [effective column](cursor::effective_col), so past the last column it
/// does nothing. Other modes do nothing.
pub(crate) fn clear_line(emu: &mut Emulator, mode: u16) {
    let (row, col) = (emu.cursor.row, usize::from(emu.cursor.col));
    let cols = usize::from(emu.grid.cols());
    match mode {
        0 => erase_cells(emu, row, usize::from(cursor::effective_col(emu)), cols),
        1 => erase_cells(emu, row, 0, col + 1),
        2 => erase_cells(emu, row, 0, cols),
        _ => {}
    }
}

/// ED: blanks the screen from the cursor to the end (0), from the start to
/// the cursor (1) or all of it (2), or drops the primary screen's history
/// (3). Other modes do nothing. Past the last column, 0 clears only the rows
/// below. On the primary screen, 2 and a 0 that [`clears_from_home`] move the
/// rows in use into history first.
pub(crate) fn clear_screen(emu: &mut Emulator, mode: u16) {
    let (row, col) = (emu.cursor.row, usize::from(emu.cursor.col));
    let rows = emu.grid.rows();
    match mode {
        0 if clears_from_home(emu) => retire_screen(emu),
        0 if (row, cursor::effective_col(emu)) == (0, 0) => reset_rows(emu, 0, rows),
        0 => {
            clear_line(emu, 0);
            reset_rows(emu, row + 1, rows);
        }
        1 if col + 1 >= usize::from(emu.grid.cols()) => reset_rows(emu, 0, row + 1),
        1 => {
            reset_rows(emu, 0, row);
            erase_cells(emu, row, 0, col + 1);
        }
        2 if emu.modes.alt_screen => reset_rows(emu, 0, rows),
        2 => retire_screen(emu),
        3 if !emu.modes.alt_screen => emu.history.clear(),
        _ => {}
    }
}

/// Whether ED 0 is a clear of the primary screen: the cursor is at its top
/// left, with no wrap pending, and CUP or HVP put it there with no cell written
/// since ([`Emulator::homed_at`]). As in tmux, and not in alacritty, that
/// keeps the screen in history as ED 2 does (X41), because `ESC [ H ESC [ J`
/// is how the `tmux-256color` and `screen-256color` terminal types clear.
/// zsh, drawing its prompt again on the top row as at every resize, gets there
/// by CR or a relative move after writing cells: tmux takes that for a clear
/// too, and adds a copy of the prompt to history each time.
fn clears_from_home(emu: &Emulator) -> bool {
    !emu.modes.alt_screen
        && emu.cursor == CursorState::default()
        && cursor::wrote_no_cell_since_home(emu)
}

/// What RIS, and on the primary screen ED 2 and an ED 0 that
/// [`clears_from_home`], do to that screen, which must be on show. The rows
/// from the top down to the last that shows something move into history,
/// blank ones among them too; the blank rows below stay out, so they never
/// push older lines out of it (X38). The screen is then blanked, which ends
/// the line that wrapped onto its top row (X36). Every line then in history
/// is settled, whether or not a row moved: it stays there when the pane
/// grows (X39). It is charged one screen of cell writes.
pub(crate) fn retire_screen(emu: &mut Emulator) {
    let rows = emu.grid.rows();
    lift(emu, 0, rows, emu.grid.rows_in_use(), Lifted::Scrolled);
    reset_rows(emu, 0, rows);
    emu.history.settle(emu.history.len());
}

/// Blanks columns `from..to` of row `row`, cut at the end of the row.
/// Blanking all of them also ends the line that wrapped onto the row (X36).
fn erase_cells(emu: &mut Emulator, row: u16, from: usize, to: usize) {
    let blank = blank(emu);
    let Some(line) = emu.grid.row_mut(row) else {
        return;
    };
    let to = to.min(line.cells.len());
    let Some(cells) = line.cells.get_mut(from..to) else {
        return;
    };
    cells.fill(blank);
    line.clear_ends(from, to);
    let fixed = line.blank_orphans();
    let whole_row = from == 0 && to == line.cells.len();
    emu.wrote(to - from + fixed);
    if whole_row {
        cut_wrap(emu, row);
    }
}

/// Replaces rows `from..to` with blank rows, which ends the line that
/// wrapped onto the first of them (X36). On the primary screen, doing so from
/// the top row also ends for good a line half scrolled out of a region (X49).
fn reset_rows(emu: &mut Emulator, from: u16, to: u16) {
    let blank = blank(emu);
    let area = emu.grid.fill_rows(from..to, &blank);
    emu.wrote(area);
    if area == 0 {
        return;
    }
    cut_wrap(emu, from);
    if from == 0 && !emu.modes.alt_screen {
        emu.history.end_parted();
    }
}

/// What erased cells become: a blank in the pen's background.
fn blank(emu: &Emulator) -> Cell {
    blank_with_bg(emu.pen.bg)
}

#[cfg(test)]
mod tests {
    use flummux_protocol::CellWidth;

    use crate::testing::{at, cell, pads, restored_after_widening, rows, term, text};
    use crate::{Size, Terminal};

    /// Five full rows of ten columns, `a` to `e`, with no wrap pending.
    const FIVE_ROWS: &[u8] = b"\x1b[1;1Haaaaaaaaaa\x1b[2;1Hbbbbbbbbbb\x1b[3;1Hcccccccccc\
\x1b[4;1Hdddddddddd\x1b[5;1Heeeeeeeeee";

    /// X7: alacritty leaves row 0 alone when the cursor is on row 1.
    #[test]
    fn x7_ed_above_on_the_second_row_clears_the_first() {
        let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;5H\x1b[1J"].concat());
        assert_eq!(text(&t, 0), "");
        assert_eq!(text(&t, 1), "     bbbbb");
        assert_eq!(text(&t, 2), "cccccccccc");
    }

    /// X8: alacritty blanks cells left of the cursor when the count runs past
    /// the end of the row.
    #[test]
    fn x8_dch_past_the_edge_keeps_the_cells_before_the_cursor() {
        let t = term(10, 2, b"abcdefghij\x1b[1;5H\x1b[99P");
        assert_eq!(text(&t, 0), "abcd");
        assert_eq!(at(&t), (0, 4));
    }

    /// X9: alacritty keeps the erased half's spacer as hidden state, and
    /// printing over it later blanks the cell before it.
    #[test]
    fn x9_printing_over_a_half_erased_wide_char_is_printing_on_blanks() {
        let t = term(10, 2, "中\x1b[1G\x1b[Xxy".as_bytes());
        assert_eq!(text(&t, 0), "xy");
        assert_eq!(cell(&t, 0, 1).width, CellWidth::Normal);
    }

    #[test]
    fn erasing_half_a_wide_char_blanks_both_halves() {
        for half in [2, 3] {
            let t = term(10, 2, format!("a中\x1b[{half}G\x1b[X").as_bytes());
            assert_eq!(text(&t, 0), "a");
            assert_eq!(cell(&t, 0, 1).width, CellWidth::Normal);
            assert_eq!(cell(&t, 0, 2).width, CellWidth::Normal);
        }
    }

    #[test]
    fn ich_and_dch_clamp_to_the_row() {
        let t = term(
            10,
            2,
            b"abcdefghij\x1b[1;5H\x1b[99@\x1b[2;1Habcdefghij\x1b[2;5H\x1b[3P",
        );
        assert_eq!(text(&t, 0), "abcd");
        assert_eq!(text(&t, 1), "abcdhij");
    }

    #[test]
    fn decstbm_sets_the_region_and_homes_the_cursor() {
        let t = term(10, 5, &[FIVE_ROWS, b"\x1b[3;5H\x1b[2;4r\x1b[Sx"].concat());
        assert_eq!(
            rows(&t),
            ["xaaaaaaaaa", "cccccccccc", "dddddddddd", "", "eeeeeeeeee"]
        );
        assert_eq!(at(&t), (0, 1));
    }

    #[test]
    fn decstbm_ignores_a_region_of_fewer_than_two_rows() {
        let t = term(10, 5, b"\x1b[2;4r\x1b[3;3r\x1b[4;2r\x1b[3;5H\x1b[Sx");
        assert_eq!(at(&t), (2, 5));
        let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;4r\x1b[3;3r\x1b[S"].concat());
        assert_eq!(text(&t, 0), "aaaaaaaaaa");
        assert_eq!(text(&t, 1), "cccccccccc");
    }

    #[test]
    fn decstbm_clamps_the_bottom_to_the_screen_and_defaults_to_all_of_it() {
        let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;99r\x1b[S"].concat());
        assert_eq!(text(&t, 0), "aaaaaaaaaa");
        assert_eq!(text(&t, 3), "eeeeeeeeee");
        assert_eq!(text(&t, 4), "");
        let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;4r\x1b[r\x1b[S"].concat());
        assert_eq!(text(&t, 0), "bbbbbbbbbb");
        assert_eq!(text(&t, 4), "");
        let t = term(10, 5, &[FIVE_ROWS, b"\x1b[3;5H\x1b[4;9r\x1b[Sx"].concat());
        assert_eq!(
            rows(&t),
            ["xaaaaaaaaa", "bbbbbbbbbb", "cccccccccc", "eeeeeeeeee", ""]
        );
        assert_eq!(at(&t), (0, 1));
    }

    /// X23: alacritty checks the margins before cutting them to the screen,
    /// so margins past the last row set an empty or one-row region and home
    /// the cursor.
    #[test]
    fn x23_decstbm_that_cuts_to_fewer_than_two_rows_is_ignored() {
        for request in [&b"\x1b[9;10r"[..], b"\x1b[5;9r", b"\x1b[65535;65535r"] {
            let t = term(
                10,
                5,
                &[FIVE_ROWS, b"\x1b[2;4r\x1b[3;5H", request, b"\x1b[Sx"].concat(),
            );
            assert_eq!(
                rows(&t),
                ["aaaaaaaaaa", "cccccccccc", "ddddxddddd", "", "eeeeeeeeee"],
                "{request:?}"
            );
            assert_eq!(at(&t), (2, 5), "{request:?}");
        }
        let t = term(10, 5, b"\x1b[2;4r\x1b[?6h\x1b[9;10r\x1b[2;3Hx");
        assert_eq!(text(&t, 2), "  x");
        let t = term(
            10,
            5,
            &[FIVE_ROWS, b"\x1b[2;4r\x1b[9;10r\x1b[r\x1b[S"].concat(),
        );
        assert_eq!(
            rows(&t),
            ["bbbbbbbbbb", "cccccccccc", "dddddddddd", "eeeeeeeeee", ""]
        );
        let t = term(10, 1, b"abc\x1b[1;2r");
        assert_eq!(at(&t), (0, 3));
        let t = term(10, 1, b"abc\x1b[1;2rx");
        assert_eq!(rows(&t), ["abcx"]);
    }

    #[test]
    fn a_line_feed_scrolls_only_the_region() {
        let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;4r\x1b[4;1H\n"].concat());
        assert_eq!(
            rows(&t),
            ["aaaaaaaaaa", "cccccccccc", "dddddddddd", "", "eeeeeeeeee"]
        );
        assert_eq!(at(&t), (3, 0));
    }

    #[test]
    fn index_below_the_region_stops_at_the_screen_bottom() {
        let t = term(10, 5, b"\x1b[2;3r\x1b[5;1H\x1bD\x1bD");
        assert_eq!(at(&t), (4, 0));
    }

    #[test]
    fn reverse_index_at_the_region_top_scrolls_down() {
        let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;4r\x1b[2;1H\x1bM"].concat());
        assert_eq!(text(&t, 1), "");
        assert_eq!(text(&t, 2), "bbbbbbbbbb");
        assert_eq!(text(&t, 3), "cccccccccc");
        assert_eq!(text(&t, 4), "eeeeeeeeee");
    }

    #[test]
    fn reverse_index_elsewhere_moves_up_and_stops_at_the_first_row() {
        let t = term(10, 5, b"\x1b[2;4r\x1b[3;1H\x1bM");
        assert_eq!(at(&t), (1, 0));
        let t = term(10, 5, b"\x1b[2;4r\x1b[1;1H\x1bM");
        assert_eq!(at(&t), (0, 0));
    }

    #[test]
    fn next_line_is_a_line_feed_and_a_carriage_return() {
        let t = term(10, 3, b"ab\x1bEc");
        assert_eq!(text(&t, 1), "c");
    }

    #[test]
    fn su_and_sd_clamp_their_counts_to_the_region() {
        let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;4r\x1b[99S"].concat());
        assert_eq!(text(&t, 0), "aaaaaaaaaa");
        assert_eq!(text(&t, 1), "");
        assert_eq!(text(&t, 3), "");
        assert_eq!(text(&t, 4), "eeeeeeeeee");
        let t = term(10, 5, &[FIVE_ROWS, b"\x1b[2;4r\x1b[2T"].concat());
        assert_eq!(text(&t, 1), "");
        assert_eq!(text(&t, 2), "");
        assert_eq!(text(&t, 3), "bbbbbbbbbb");
    }

    #[test]
    fn decaln_fills_the_screen_with_e() {
        let t = term(4, 3, "中ab\x1b[2;3H\x1b#8".as_bytes());
        assert_eq!(rows(&t), ["EEEE", "EEEE", "EEEE"]);
    }

    /// X13: alacritty leaves the margins and the cursor alone.
    #[test]
    fn x13_decaln_resets_the_region_and_homes_the_cursor() {
        let t = term(4, 4, b"\x1b[2;3r\x1b[3;3H\x1b#8");
        assert_eq!(at(&t), (0, 0));
        let t = term(4, 4, b"\x1b[2;3r\x1b[3;3H\x1b#8\x1b[4;1H\n");
        assert_eq!(rows(&t), ["EEEE", "EEEE", "EEEE", ""]);
        let t = term(4, 4, b"\x1b[2;3r\x1b[?6h\x1b#8\x1b[2;2Hx");
        assert_eq!(text(&t, 1), "ExEE");
    }

    /// The sequences that act from the cursor on along its row.
    const TO_THE_RIGHT: [&str; 8] = [
        "\x1b[J", "\x1b[K", "\x1b[X", "\x1b[9X", "\x1b[@", "\x1b[9@", "\x1b[P", "\x1b[9P",
    ];

    /// X42: alacritty erases or moves the character in the last column.
    #[test]
    fn x42_with_a_wrap_pending_nothing_on_the_row_is_erased_or_moved() {
        for seq in TO_THE_RIGHT {
            for (cols, row) in [(5, "abcde"), (5, "abc中"), (1, "a")] {
                let t = term(cols, 3, format!("{row}{seq}x").as_bytes());
                assert_eq!(rows(&t), [row, "x", ""], "{row} {seq:?}");
            }
        }
    }

    #[test]
    fn x42_ed_0_with_a_wrap_pending_still_clears_the_rows_below() {
        let t = term(5, 3, b"old\r\nold\r\nold\x1b[H+---+\x1b[J");
        assert_eq!(rows(&t), ["+---+", "", ""]);
        let t = term(5, 3, b"a\r\nb\r\n+---+\x1b[J");
        assert_eq!(rows(&t), ["a", "b", "+---+"]);
        assert_eq!(t.scroll_position(), (0, 0));
    }

    #[test]
    fn x42_with_wrap_mode_off_the_last_character_is_erased() {
        for seq in TO_THE_RIGHT {
            for (row, left) in [("abcde", "abcd"), ("abc中", "abc")] {
                let t = term(5, 3, format!("\x1b[?7l{row}{seq}").as_bytes());
                assert_eq!(rows(&t), [left, "", ""], "{row} {seq:?}");
            }
        }
    }

    /// tmux goes by the mode in force when the row was printed.
    #[test]
    fn x42_the_wrap_mode_at_the_erase_decides() {
        for seq in TO_THE_RIGHT {
            for (feed, row) in [
                ("abcde\x1b[?7l", "abcd"),
                ("\x1b[?7labcde\x1b[?7h", "abcde"),
            ] {
                let t = term(5, 3, format!("{feed}{seq}").as_bytes());
                assert_eq!(rows(&t), [row, "", ""], "{feed:?} {seq:?}");
            }
        }
    }

    /// tmux puts the restored cursor on the last column.
    #[test]
    fn x42_a_restored_pending_wrap_keeps_the_row_too() {
        for restored in [
            "\x1b7\x1b[H\x1b8",
            "\x1b[s\x1b[H\x1b[u",
            "\x1b[?1049h\x1b[?1049l",
            "\x1b[?47h\x1b[?47l",
            "\x1b[?1047h\x1b[?1047l",
        ] {
            for seq in TO_THE_RIGHT {
                let t = term(5, 3, format!("abcde{restored}{seq}x").as_bytes());
                assert_eq!(rows(&t), ["abcde", "x", ""], "{restored:?} {seq:?}");
            }
        }
    }

    /// Widening puts a cursor saved with a wrap pending on the column after
    /// its character (X50). As in tmux, what is right of that character is
    /// still erased and moved, and the character stays.
    #[test]
    fn x42_a_wrap_restored_after_widening_acts_on_what_is_right_of_it() {
        for (seq, row) in [
            ("\x1b[J", "abcde"),
            ("\x1b[K", "abcde"),
            ("\x1b[9X", "abcde"),
            ("\x1b[X", "abcde gh"),
            ("\x1b[2@", "abcde  fgh"),
            ("\x1b[2P", "abcdeh"),
        ] {
            let t = restored_after_widening((5, 20), "abcde\x1b7fgh", seq);
            assert_eq!(rows(&t), [row, "", ""], "{seq:?}");
        }
    }

    /// A wide character printed in one column is two columns wide after
    /// widening (X2). A cursor saved behind it is restored behind both, so
    /// the character stays whole.
    #[test]
    fn x2_a_wrap_restored_after_widening_keeps_a_wide_character() {
        for cols in [2, 5] {
            for seq in TO_THE_RIGHT {
                let t = restored_after_widening((1, cols), "中\x1b7", seq);
                assert_eq!(rows(&t), ["中", "", ""], "{cols} {seq:?}");
            }
        }
    }

    /// Each scrolls `abcd` up a row and leaves the `e` it wrapped onto, below
    /// the region, where it is.
    const X48_SCROLLS: [&str; 8] = [
        "\x1b[1;3r\x1b[H\x1b[M",
        "\x1b[1;3r\x1b[S",
        "\x1b[1;3r\x1b[3;1H\n",
        "\x1b[1;3r\x1b[3;1H\x1bD",
        "\x1b[1;3r\x1b[3;1H\x1bE",
        "\x1b[2;3r\x1b[2;1H\x1b[M",
        "\x1b[2;3r\x1b[S",
        "\x1b[2;3r\x1b[3;1H\n",
    ];

    /// X48: alacritty keeps the wrap, so widening joins the blank row to
    /// `abcd` and it disappears.
    #[test]
    fn x48_scrolling_a_region_up_ends_the_line_that_wrapped_out_of_it() {
        for scroll in X48_SCROLLS {
            for (typed, third) in [("", ""), ("\x1b[3;1Hxy", "xy")] {
                let bytes = format!("\r\n\r\nabcde{scroll}\x1b[r{typed}");
                let mut t = term(4, 4, bytes.as_bytes());
                for cols in [4, 8] {
                    t.resize(Size::new(cols, 4));
                    assert_eq!(rows(&t), ["", "abcd", third, "e"], "{bytes:?} at {cols}");
                }
            }
        }
    }

    /// X48 where the whole region scrolls away: `abcd` is then the newest line
    /// of history, and does not come back to join the blank top row.
    #[test]
    fn x48_scrolling_a_whole_region_away_ends_the_line_it_leaves_in_history() {
        let mut t = term(4, 4, b"\r\n\r\nabcde\x1b[1;3r\x1b[3S\x1b[r");
        t.resize(Size::new(8, 4));
        assert_eq!(rows(&t), ["", "", "", "e"]);
        t.scroll(1);
        assert_eq!(rows(&t), ["abcd", "", "", ""]);
    }

    /// X48 with X31: the padding a wide character left goes with the wrap.
    #[test]
    fn x48_the_padding_goes_with_the_wrap() {
        for scroll in X48_SCROLLS {
            let mut t = term(4, 4, format!("\r\n\r\nabc界{scroll}\x1b[r").as_bytes());
            assert!(!pads(&t, 1), "{scroll:?}");
            for cols in [3, 8] {
                t.resize(Size::new(cols, 4));
                assert_eq!(rows(&t), ["", "abc", "", "界"], "{scroll:?} at {cols}");
            }
        }
    }

    /// X48 on the alternate screen, which does not reflow, as copy mode sees it.
    #[test]
    fn x48_the_alternate_screen_ends_the_line_too() {
        for scroll in X48_SCROLLS {
            let bytes = format!("\x1b[?1049h\x1b[H\r\n\r\nabcde{scroll}");
            let t = term(4, 4, bytes.as_bytes());
            assert_eq!(rows(&t), ["", "abcd", "", "e"], "{scroll:?}");
            assert!(!t.scrollback().wraps(1), "{scroll:?}");
        }
    }

    /// The line that wraps at the bottom of a region goes on on the row its own
    /// scroll blanks, so X48 leaves it joined.
    #[test]
    fn a_line_that_wraps_at_the_bottom_of_a_region_stays_joined() {
        for line in ["abcde", "abc界"] {
            let bytes = format!("\x1b[4;1Hz\x1b[1;3r\x1b[3;1H{line}\x1b[r");
            let mut t = term(4, 4, bytes.as_bytes());
            t.resize(Size::new(8, 4));
            assert_eq!(rows(&t), ["", "", line, "z"], "{line:?}");
        }
    }

    /// X48 for a line that wrapped on the last row, below a region: no row was
    /// there to go on on, and the one a line feed scrolls in is not it.
    #[test]
    fn x48_a_line_feed_on_the_last_row_ends_a_line_that_wrapped_there() {
        let mut t = term(4, 4, b"\x1b[1;2r\x1b[4;1Habcdef\x1b[r\x1b[4;1H\n");
        for cols in [4, 8] {
            t.resize(Size::new(cols, 4));
            assert_eq!(rows(&t), ["", "", "efcd", ""], "at {cols}");
        }
    }

    /// The text of every line of `t`, history first, as copy mode reads it:
    /// rows joined where one wraps onto the next.
    fn lines(t: &Terminal) -> Vec<String> {
        let copy = t.scrollback();
        let mut lines = vec![String::new()];
        for row in 0..copy.len() {
            let cells = copy.cells(row).iter();
            let shown = cells.filter(|cell| cell.width != CellWidth::WideSpacer);
            let line = lines.last_mut().unwrap();
            line.extend(shown.map(|cell| cell.ch));
            if !copy.wraps(row) && row + 1 < copy.len() {
                lines.push(String::new());
            }
        }
        lines
            .iter()
            .map(|line| line.trim_end().to_owned())
            .collect()
    }

    /// X49: a line whose rows leave the region one by one is one line in
    /// history, as in tmux.
    #[test]
    fn x49_a_line_scrolled_out_of_a_region_a_row_at_a_time_stays_whole() {
        for line in ["abcdef", "abc界", "abcdefghijklmnopqr"] {
            for scroll in ["\x1b[3S", "\x1b[S\x1b[S\x1b[S", "\x1b[4;1H\n\n\n"] {
                let bytes = format!("hd\x1b[2;4r\x1b[2;1H{line}{scroll}");
                let t = term(4, 4, bytes.as_bytes());
                assert_eq!(lines(&t)[0], line, "{bytes:?}");
                assert!(lines(&t).contains(&"hd".to_owned()), "{bytes:?}");
            }
        }
    }

    /// X49: tmux joins `abcd` to the row above the region.
    #[test]
    fn x49_a_line_half_scrolled_out_of_a_region_does_not_join_the_rows_above_it() {
        for head in ["hd", ""] {
            let bytes = format!("{head}\r\nabcdef\r\ng\x1b[2;4r\x1b[S\x1b[r");
            let mut t = term(4, 4, bytes.as_bytes());
            for cols in [4, 8] {
                t.resize(Size::new(cols, 4));
                assert_eq!(
                    lines(&t),
                    ["abcd", head, "ef", "g", ""],
                    "{head:?} at {cols}"
                );
            }
        }
    }

    /// X49: the row that `abcd` went on on is another by the time it follows,
    /// even when only its colours have changed.
    #[test]
    fn x49_a_line_does_not_join_a_row_drawn_over_its_rest() {
        for (drawn, rest) in [("\x1b[2Kxy", "xy"), ("\x1b[31mef\x1b[m", "ef")] {
            let bytes = format!("hd\r\nabcdef\r\ng\x1b[2;4r\x1b[S\x1b[2;1H{drawn}\x1b[S");
            let t = term(4, 4, bytes.as_bytes());
            assert_eq!(lines(&t), ["abcd", rest, "hd", "g", "", ""], "{bytes:?}");
        }
    }

    /// X49: tmux joins `abcd` to `i`, which comes between it and `efgh`.
    #[test]
    fn x49_a_line_that_goes_on_on_the_top_row_ends_when_a_region_puts_a_row_between() {
        let t = term(4, 3, b"abcdefgh\r\ni\r\nj\x1b[2;3r\x1b[S");
        assert_eq!(lines(&t), ["abcd", "i", "efgh", "j", ""]);
    }

    /// X49: an edit of the row below the rest of a line does not split it,
    /// even one that ends the line there, as clearing `ij` does.
    #[test]
    fn x49_an_edit_below_the_rest_of_a_line_leaves_the_line_whole() {
        for edit in ["\x1b[K", "\x1b[2K", "\x1b[J", "\x1b[M", "\x1b[L"] {
            for (printed, whole) in [("abcdef\r\ng", "abcdef"), ("abcdefghij", "abcdefgh")] {
                let bytes = format!("hd\r\n{printed}\x1b[2;4r\x1b[S\x1b[3;1H{edit}z\x1b[S");
                let t = term(4, 4, bytes.as_bytes());
                assert_eq!(lines(&t)[..3], [whole, "hd", "z"], "{bytes:?}");
            }
        }
    }

    /// X49: a resize ends a half-scrolled line for good, and its marks go to
    /// no other line: `x` is the newest line once the taller pane has taken
    /// `abcd` back.
    #[test]
    fn x49_a_resize_ends_a_line_half_scrolled_out_of_a_region() {
        let half = b"x\r\nhd\r\nabcdef\r\ng\x1b[2;4r\x1b[S";
        for (size, region, expected) in [
            (Size::new(5, 4), "2;4", ["x", "abcd", "ef", "hd", "g"]),
            (Size::new(4, 5), "3;5", ["x", "ef", "abcd", "hd", "g"]),
        ] {
            let mut t = term(4, 4, half);
            t.resize(size);
            t.feed(format!("\x1b[{region}r\x1b[S").as_bytes());
            assert_eq!(lines(&t)[..5], expected, "{size:?}");
        }
    }

    /// X49: a row from above the region ends a half-scrolled line for good,
    /// even one that reads like its rest, and does not take its marks.
    #[test]
    fn x49_a_half_scrolled_line_ends_when_a_row_from_above_the_region_follows_it() {
        let bytes = b"ef\r\nhd\r\nabcdef\r\ng\x1b[3;5r\x1b[S\x1b[r\x1b[5;1H\n\x1b[2;4r\x1b[S";
        let t = term(4, 5, bytes);
        assert_eq!(lines(&t)[..5], ["abcd", "ef", "ef", "hd", "g"]);
    }

    /// X49: a clear ends a half-scrolled line for good, even one that moves no
    /// row into history. The rest of `abcd` is a space, which reads like the
    /// row printed after the clear.
    #[test]
    fn x49_a_clear_ends_a_line_half_scrolled_out_of_a_region() {
        for clear in [
            "\x1b[2J",
            "\x1b[H\x1b[J",
            "\x1bc",
            "\x1b[?3h",
            "\x1b[1;2H\r\x1b[J",
            "\x1b[4;4H\x1b[1J",
        ] {
            let bytes = format!(
                "\x1b[2;1Habcd \x1b[2;4r\x1b[S{clear}\x1b[2;4r\x1b[2;1H    zz\x1b[2S\x1b[r"
            );
            let mut t = term(4, 4, bytes.as_bytes());
            for cols in [4, 12] {
                t.resize(Size::new(cols, 4));
                assert_eq!(lines(&t)[..2], ["abcd", "    zz"], "{clear:?} at {cols}");
            }
        }
    }

    /// What `clear` leaves of `abcdef`, whose first row left a region before
    /// it, once the same screen is drawn again and its rest follows.
    fn redrawn_after(clear: &str) -> Terminal {
        let bytes = format!(
            "hd\r\nabcdef\r\ng\x1b[2;4r\x1b[S\x1b[r{clear}\x1b[Hhd\r\nef\r\nnew\x1b[2;4r\x1b[S\x1b[r"
        );
        term(4, 4, bytes.as_bytes())
    }

    /// X49: a clear that keeps no row in history, of the whole screen or by
    /// ED 1 of at least the whole top row, ends the line too. The `ef` drawn
    /// after it is not the rest of `abcd`.
    #[test]
    fn x49_a_clear_from_the_top_row_ends_a_half_scrolled_line() {
        for clear in [
            "\x1b[?3h",
            "\x1b[1;2H\r\x1b[J",
            "\x1b[4;4H\x1b[1J",
            "\x1b[3;1H\x1b[1J",
            "\x1b[3;1H\x1b[1J\x1b[J",
            "\x1b[3;1H\x1b[J\x1b[1J",
            "\x1b[1;4H\x1b[1J",
            "\x1b[1;4H\x1b[1J\x1b[J",
        ] {
            let mut t = redrawn_after(clear);
            for cols in [4, 8] {
                t.resize(Size::new(cols, 4));
                let expected = ["abcd", "ef", "hd", "new"];
                assert_eq!(lines(&t)[..4], expected, "{clear:?} at {cols}");
            }
        }
    }

    /// X49: clearing the row above the region leaves the line whole, where
    /// tmux splits it. So does a clear of part of that row, of the rows below
    /// it or of the alternate screen.
    #[test]
    fn x49_other_clears_leave_a_half_scrolled_line_to_be_joined() {
        for clear in [
            "\x1b[H\x1b[2K",
            "\x1b[2;1H\x1b[J",
            "\x1b[1;2H\x1b[1J",
            "\x1b[?1049h\x1b[2J\x1b[4;4H\x1b[1J\x1b[?3h\x1b[?1049l",
        ] {
            let t = redrawn_after(clear);
            assert_eq!(lines(&t)[..3], ["abcdef", "hd", "new"], "{clear:?}");
        }
    }
}
