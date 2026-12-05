//! Printing characters: wrapping, wide characters and combining marks.

use flummux_protocol::{Cell, CellWidth, MAX_ZEROWIDTH};

use crate::cell::{clear_wide, printed, push_mark};
use crate::grid::End;
use crate::terminal::Emulator;
use crate::width::printable_width;
use crate::{charset, edit};

/// What a wide character becomes in a screen too narrow to hold it.
pub(crate) const TOO_WIDE: char = '?';

/// Prints `c` at the cursor. A control character prints nothing; a
/// zero-width one joins the cell before the cursor as a mark.
pub(crate) fn input(emu: &mut Emulator, c: char) {
    match printable_width(c) {
        None => {}
        Some(0) => add_mark(emu, c),
        Some(1) => print_narrow(emu, charset::map(emu, c)),
        Some(_) if emu.grid.cols() < 2 => print_narrow(emu, TOO_WIDE),
        Some(_) => print_wide(emu, c),
    }
}

/// Adds `mark` to the cell a mark printed now belongs to: the one before
/// the cursor, or the cursor's own while a wrap is pending (the cursor then
/// stays on the cell it just printed), and the wide character itself if that
/// cell is its spacer. At column 0 with no wrap pending it is the cursor's
/// own cell, so the mark lands on whatever is there.
fn add_mark(emu: &mut Emulator, mark: char) {
    let row = emu.cursor.row;
    let mut col = emu.cursor.col;
    if !emu.cursor.pending_wrap {
        col = col.saturating_sub(1);
    }
    if emu
        .grid
        .cell(row, col)
        .is_some_and(|cell| cell.width == CellWidth::WideSpacer)
    {
        col = col.saturating_sub(1);
    }
    if let Some(cell) = emu.grid.cell_mut(row, col) {
        push_mark(cell, mark);
    }
}

fn print_narrow(emu: &mut Emulator, c: char) {
    if emu.cursor.pending_wrap {
        wrap_line(emu);
    }
    make_room(emu, 1);
    write(emu, c, CellWidth::Normal);
    advance(emu);
}

/// Prints a two-column character. One that would not fit before the end of
/// the row leaves a blank there and goes on the next row.
fn print_wide(emu: &mut Emulator, c: char) {
    if emu.cursor.pending_wrap {
        wrap_line(emu);
    }
    make_room(emu, 2);
    if emu.cursor.col + 1 >= emu.grid.cols() {
        if !emu.dec.wrap {
            emu.cursor.pending_wrap = true;
            return;
        }
        write(emu, ' ', CellWidth::Normal);
        let col = emu.cursor.col;
        if let Some(row) = emu.grid.row_mut(emu.cursor.row) {
            row.set(col, End::Padding);
        }
        wrap_line(emu);
    }
    write(emu, c, CellWidth::Wide);
    emu.cursor.col += 1;
    write(emu, ' ', CellWidth::WideSpacer);
    advance(emu);
}

/// In insert mode, makes room for a character `width` columns wide at the
/// cursor.
fn make_room(emu: &mut Emulator, width: usize) {
    if emu.insert {
        shift_tail(emu, width);
    }
}

/// Moves the cells from the cursor on right by `cells`, dropping those
/// pushed off the end of the row and blanking the cells it opens. A wide
/// character split by the move, at the cursor or at the end of the row, is
/// blanked whole, so what is printed next prints as on blanks. Nothing moves
/// unless at least one cell is left after the opened ones.
fn shift_tail(emu: &mut Emulator, cells: usize) {
    let col = usize::from(emu.cursor.col);
    if cells == 0 || col + cells >= usize::from(emu.grid.cols()) {
        return;
    }
    let Some(line) = emu.grid.row_mut(emu.cursor.row) else {
        return;
    };
    let Some(tail) = line.cells.get_mut(col..) else {
        return;
    };
    tail.rotate_right(cells);
    tail[..cells].fill(Cell::default());
    let moved = tail.len();
    line.shift_ends(col, cells, true);
    let fixed = line.blank_orphans();
    emu.wrote(moved + fixed);
}

/// REP: prints the last character that reached the printer `count` more
/// times, but never so many that printing would scroll. A combining mark
/// repeats at most as many times as a cell keeps marks ([`MAX_ZEROWIDTH`]).
pub(crate) fn repeat(emu: &mut Emulator, count: u16) {
    let Some(c) = emu.preceding else {
        return;
    };
    let count = usize::from(count);
    let width = match printable_width(c) {
        None => return,
        Some(0) => {
            for _ in 0..count.min(MAX_ZEROWIDTH) {
                add_mark(emu, c);
            }
            return;
        }
        Some(_) if emu.grid.cols() < 2 => 1,
        Some(width) => width,
    };
    let copies = count.min(cells_left(emu) / width);
    if emu.insert {
        emu.insert = false;
        insert_copies(emu, c, width, copies);
        emu.insert = true;
    } else {
        print_copies(emu, c, width, copies);
    }
}

/// Prints up to `copies` of `c`, stopping before one that would scroll.
fn print_copies(emu: &mut Emulator, c: char, width: usize, copies: usize) {
    for _ in 0..copies {
        if !fits(emu, width) {
            break;
        }
        input(emu, c);
    }
}

/// Prints `copies` of `c`, `width` columns each, as insert mode would, with
/// insert mode off. Each row's cells move once for all the copies that land
/// on it, instead of once per copy, so the work stays within a few screens of
/// cells. As when inserting one at a time, the copy that ends on the last
/// column, and a wide copy that has to wrap, move nothing.
fn insert_copies(emu: &mut Emulator, c: char, width: usize, mut copies: usize) {
    let cols = usize::from(emu.grid.cols());
    while copies > 0 && fits(emu, width) {
        if emu.cursor.pending_wrap {
            wrap_line(emu);
        }
        let col = usize::from(emu.cursor.col);
        let on_row = copies.min((cols - col) / width).max(1);
        let ends_at_edge = col + on_row * width == cols;
        shift_tail(emu, (on_row - usize::from(ends_at_edge)) * width);
        print_copies(emu, c, width, on_row);
        copies -= on_row;
    }
}

/// The last row printing can reach from the cursor without scrolling: the
/// bottom of the region if the cursor is above it, otherwise the bottom of
/// the screen.
fn last_reachable_row(emu: &Emulator) -> usize {
    let bottom = if emu.cursor.row < emu.region.bottom {
        emu.region.bottom
    } else {
        emu.grid.rows()
    };
    usize::from(bottom) - 1
}

/// The cells from the cursor to the end of the last row printing can reach
/// without scrolling. While a wrap is pending they start on the next row.
fn cells_left(emu: &Emulator) -> usize {
    let cols = usize::from(emu.grid.cols());
    let (row, col) = (usize::from(emu.cursor.row), usize::from(emu.cursor.col));
    let on_row = if emu.cursor.pending_wrap {
        0
    } else {
        cols - col
    };
    on_row + (last_reachable_row(emu) - row) * cols
}

/// Whether a character `width` columns wide prints without scrolling.
fn fits(emu: &Emulator, width: usize) -> bool {
    let row = usize::from(emu.cursor.row);
    let on_last_row = row >= last_reachable_row(emu);
    if emu.cursor.pending_wrap {
        return !on_last_row;
    }
    usize::from(emu.cursor.col) + width <= usize::from(emu.grid.cols()) || !on_last_row
}

/// Moves past the cell just written, or leaves a wrap pending at the last
/// column.
fn advance(emu: &mut Emulator) {
    if emu.cursor.col + 1 < emu.grid.cols() {
        emu.cursor.col += 1;
    } else {
        emu.cursor.pending_wrap = true;
    }
}

/// Moves the cursor to the start of the next row, scrolling at the bottom
/// of the region, and marks the cell it leaves as wrapped onto the next. With
/// wrap mode off it does nothing.
pub(crate) fn wrap_line(emu: &mut Emulator) {
    if !emu.dec.wrap {
        return;
    }
    let col = emu.cursor.col;
    if let Some(row) = emu.grid.row_mut(emu.cursor.row) {
        row.set(col, End::Wrap);
    }
    if emu.cursor.row + 1 >= emu.region.bottom {
        edit::linefeed(emu);
    } else {
        emu.cursor.row += 1;
    }
    emu.cursor.col = 0;
    emu.cursor.pending_wrap = false;
}

/// Replaces the cell at the cursor with `c` in the pen's colours. A wide
/// character it overwrites half of loses its other half. The cell loses
/// what it carried: written in the last column, it ends the row until a
/// wrap sets it again. Overwriting half of a wide character in the first
/// two columns takes the padding from the end of the line above, unless the
/// row still starts with a wide character, which keeps it (X29).
fn write(emu: &mut Emulator, c: char, width: CellWidth) {
    let (row, col) = (emu.cursor.row, emu.cursor.col);
    let last = emu.grid.cols() - 1;
    let old = emu
        .grid
        .cell(row, col)
        .map_or(CellWidth::Normal, |cell| cell.width);
    let cell = printed(c, width, &emu.pen);
    let Some(line) = emu.grid.row_mut(row) else {
        return;
    };
    let col = usize::from(col);
    match old {
        CellWidth::Wide if col < usize::from(last) => {
            if let Some(spacer) = line.cells.get_mut(col + 1) {
                spacer.width = CellWidth::Normal;
            }
        }
        CellWidth::Wide | CellWidth::WideSpacer if col > 0 => {
            if let Some(wide) = line.cells.get_mut(col - 1) {
                clear_wide(wide);
            }
        }
        _ => {}
    }
    line.clear_ends(col, col + 1);
    if let Some(target) = line.cells.get_mut(col) {
        *target = cell;
    }
    let starts_wide = line
        .cells
        .first()
        .is_some_and(|first| first.width == CellWidth::Wide);
    emu.wrote(1);
    if old != CellWidth::Normal
        && col <= 1
        && !starts_wide
        && let Some(above) = emu.line_before(row)
    {
        above.unset(last, End::Padding);
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{Cell, CellWidth, Color, MAX_ZEROWIDTH};

    use crate::grid::End;
    use crate::testing::{at, cell, rows, term, text};
    use crate::{Config, Size, Terminal};

    #[test]
    fn wide_char_takes_two_cells() {
        let t = term(10, 2, "中".as_bytes());
        assert_eq!(cell(&t, 0, 0).ch, '中');
        assert_eq!(cell(&t, 0, 0).width, CellWidth::Wide);
        assert_eq!(cell(&t, 0, 1).width, CellWidth::WideSpacer);
        assert_eq!(at(&t), (0, 2));
    }

    #[test]
    fn wide_char_at_the_last_column_wraps_and_pads() {
        let t = term(3, 2, "ab中".as_bytes());
        assert_eq!(cell(&t, 0, 2), &Cell::default());
        assert_eq!(cell(&t, 1, 0).width, CellWidth::Wide);
        assert_eq!(cell(&t, 1, 1).width, CellWidth::WideSpacer);
        assert_eq!(at(&t), (1, 2));
    }

    #[test]
    fn a_wide_char_ending_on_the_last_column_leaves_a_wrap_pending() {
        let t = term(4, 2, "ab中x".as_bytes());
        assert_eq!(text(&t, 0), "ab中");
        assert_eq!(text(&t, 1), "x");
    }

    #[test]
    fn a_wide_char_in_one_column_is_a_question_mark() {
        let t = term(1, 2, "中é".as_bytes());
        assert_eq!(cell(&t, 0, 0).ch, '?');
        assert_eq!(cell(&t, 0, 0).width, CellWidth::Normal);
        assert_eq!(text(&t, 1), "é");
    }

    #[test]
    fn combining_mark_joins_the_previous_cell() {
        let t = term(10, 2, "e\u{301}".as_bytes());
        assert_eq!(cell(&t, 0, 0).zerowidth.as_slice(), ['\u{301}']);
        assert_eq!(at(&t), (0, 1));
    }

    #[test]
    fn marks_beyond_the_cap_are_dropped() {
        let config = Config { history: 0 };
        let mut t = Terminal::new(Size::new(10, 2), config);
        t.feed(format!("e{}", "\u{301}".repeat(100)).as_bytes());
        assert_eq!(cell(&t, 0, 0).zerowidth.len(), MAX_ZEROWIDTH);
    }

    #[test]
    fn a_mark_after_a_wide_char_joins_the_wide_cell() {
        let t = term(10, 2, "中\u{301}".as_bytes());
        assert_eq!(cell(&t, 0, 0).zerowidth.as_slice(), ['\u{301}']);
        assert_eq!(cell(&t, 0, 1).zerowidth.len(), 0);
    }

    #[test]
    fn a_mark_at_column_zero_with_nothing_before_is_kept_on_column_zero() {
        let t = term(10, 2, "\u{301}".as_bytes());
        assert_eq!(cell(&t, 0, 0).ch, ' ');
        assert_eq!(cell(&t, 0, 0).zerowidth.as_slice(), ['\u{301}']);
        assert_eq!(at(&t), (0, 0));
    }

    #[test]
    fn a_mark_with_a_wrap_pending_joins_the_last_cell() {
        let t = term(5, 2, "abcde\u{301}".as_bytes());
        assert_eq!(cell(&t, 0, 4).zerowidth.as_slice(), ['\u{301}']);
        assert_eq!(text(&t, 1), "");
    }

    #[test]
    fn printing_over_a_cell_drops_its_marks() {
        let t = term(10, 2, "e\u{301}\rx".as_bytes());
        assert_eq!(cell(&t, 0, 0).ch, 'x');
        assert_eq!(cell(&t, 0, 0).zerowidth.len(), 0);
    }

    #[test]
    fn overwriting_the_spacer_blanks_the_wide_half() {
        let t = term(10, 2, "中\u{301}\x08x".as_bytes());
        assert_eq!(cell(&t, 0, 0), &Cell::default());
        assert_eq!(cell(&t, 0, 1).ch, 'x');
        assert_eq!(cell(&t, 0, 1).width, CellWidth::Normal);
    }

    #[test]
    fn overwriting_the_wide_half_frees_the_spacer() {
        let t = term(10, 2, "中\rx".as_bytes());
        assert_eq!(cell(&t, 0, 0).ch, 'x');
        assert_eq!(cell(&t, 0, 1), &Cell::default());
    }

    #[test]
    fn a_control_char_that_reaches_print_is_dropped() {
        let t = term(10, 2, b"a\x7fb");
        assert_eq!(text(&t, 0), "ab");
    }

    /// X10: alacritty rotates the spacer of the row-end wide char under the
    /// cursor, and overwriting it blanks the char left of the cursor.
    #[test]
    fn x10_insert_mode_drops_a_wide_char_pushed_off_the_row() {
        let t = term(4, 2, "xa中\x1b[3G\x1b[4hb".as_bytes());
        assert_eq!(text(&t, 0), "xab");
        assert_eq!(cell(&t, 0, 3), &Cell::default());
        assert_eq!(at(&t), (0, 3));
    }

    #[test]
    fn insert_mode_shifts_the_rest_of_the_row() {
        let t = term(10, 2, "ab中cd\x1b[2G\x1b[4hxy".as_bytes());
        assert_eq!(text(&t, 0), "axyb中 cd");
        assert_eq!(cell(&t, 0, 4).width, CellWidth::Wide);
    }

    #[test]
    fn rep_in_insert_mode_shifts_the_row() {
        let t = term(6, 2, b"abc\x1b[1G\x1b[4hx\x1b[2b");
        assert_eq!(text(&t, 0), "xxxabc");
        assert_eq!(at(&t), (0, 3));
    }

    /// Each case's REP prints every copy it asks for, so it must leave the
    /// screen exactly as printing the copies one by one does.
    #[test]
    fn rep_in_insert_mode_matches_printing_the_copies() {
        let cases: [(u16, u16, &str, &str, usize); 5] = [
            (4, 2, "abcd\x1b[2;1Hefgh\x1b[1;3H\x1b[4h", "x", 3),
            (
                10,
                3,
                "abcdefghij\x1b[2;1Hklmnopqrst\x1b[1;4H\x1b[4h",
                "y",
                12,
            ),
            (10, 2, "ab中文字体\x1b[1;2H\x1b[4h", "z", 6),
            (5, 2, "ab中\x1b[2;1H中中\x1b[1;2H\x1b[4h", "中", 3),
            (7, 2, "a中b中\x1b[1;3H\x1b[4h", "中", 2),
        ];
        for case in cases {
            assert_rep_prints_the_copies(case);
        }
    }

    /// Asserts that, after `setup` on a `cols` x `rows` screen, `ch` and a REP
    /// of `copies` leave the screen as printing `copies + 1` of `ch` does.
    fn assert_rep_prints_the_copies(
        (cols, rows, setup, ch, copies): (u16, u16, &str, &str, usize),
    ) {
        let rep = term(cols, rows, format!("{setup}{ch}\x1b[{copies}b").as_bytes());
        let one_by_one = term(
            cols,
            rows,
            format!("{setup}{}", ch.repeat(copies + 1)).as_bytes(),
        );
        for row in 0..rows {
            assert_eq!(
                rep.view_row(row),
                one_by_one.view_row(row),
                "{setup:?} row {row}"
            );
        }
        assert_eq!(at(&rep), at(&one_by_one), "{setup:?}");
    }

    #[test]
    fn rep_with_a_pending_wrap_above_the_last_row_wraps() {
        let cases: [(u16, u16, &str, &str, usize); 5] = [
            (3, 2, "ab", "c", 1),
            (3, 3, "ab", "c", 6),
            (4, 2, "ab", "中", 2),
            (3, 2, "\x1b[2;1Hxyz\x1b[1;1H\x1b[4hab", "c", 1),
            (3, 2, "\x1b[?7lab", "c", 4),
        ];
        for case in cases {
            assert_rep_prints_the_copies(case);
        }
    }

    #[test]
    fn rep_repeats_the_last_char() {
        let t = term(10, 2, b"a\x1b[3b");
        assert_eq!(text(&t, 0), "aaaa");
    }

    #[test]
    fn rep_is_capped_at_the_cells_left() {
        let t = term(4, 2, b"\x1b[2;3Ha\x1b[9b");
        assert_eq!(text(&t, 0), "");
        assert_eq!(text(&t, 1), "  aa");
    }

    #[test]
    fn rep_of_a_wide_char_is_capped_by_width() {
        let t = term(6, 1, "中\x1b[9b".as_bytes());
        assert_eq!(text(&t, 0), "中 中 中");
        assert_eq!(cell(&t, 0, 4).width, CellWidth::Wide);
    }

    #[test]
    fn rep_with_a_pending_wrap_does_nothing() {
        let t = term(3, 1, b"abc\x1b[5b");
        assert_eq!(text(&t, 0), "abc");
    }

    #[test]
    fn rep_of_a_wide_char_stops_before_it_would_scroll() {
        let t = term(5, 2, "\x1b[3G中\x1b[9b".as_bytes());
        assert_eq!(cell(&t, 0, 2).ch, '中');
        assert_eq!(cell(&t, 1, 0).ch, '中');
        assert_eq!(cell(&t, 1, 2).ch, '中');
        assert_eq!(cell(&t, 1, 4), &Cell::default());
    }

    #[test]
    fn rep_remembers_the_char_across_other_sequences() {
        let t = term(10, 2, b"a\x1b[2C\x1b[2;1H\x1b[K\x1b[b");
        assert_eq!(text(&t, 1), "a");
    }

    #[test]
    fn rep_of_a_mark_is_capped_by_the_mark_limit() {
        let t = term(10, 2, "e\u{301}\x1b[99b".as_bytes());
        assert_eq!(cell(&t, 0, 0).zerowidth.len(), MAX_ZEROWIDTH);
    }

    #[test]
    fn rep_with_nothing_printed_does_nothing() {
        let t = term(10, 2, b"\x1b[3b");
        assert_eq!(text(&t, 0), "");
        assert_eq!(at(&t), (0, 0));
    }

    /// Whether the last cell of screen row `row` of `t` is padding for a
    /// wide character on the row below.
    fn pads(t: &Terminal, row: u16) -> bool {
        let last = t.size().cols - 1;
        let grid = &t.emulator().grid;
        grid.row(row)
            .is_some_and(|line| line.has(last, End::Padding))
    }

    /// X29: alacritty takes the padding from the row above whenever a
    /// character is written over either half of the wide character that
    /// starts a wrapped row, a wide one included, so widening counts the
    /// padding as a blank and the new character stays on its row.
    /// flummux-term keeps it while the row still starts with a wide
    /// character.
    #[test]
    fn x29_a_wide_char_over_the_one_that_wrapped_keeps_the_padding() {
        let mut t = term(4, 3, "abc界\x1b[2;1H中".as_bytes());
        assert_eq!(rows(&t), ["abc", "中", ""]);
        assert!(pads(&t, 0));
        t.resize(Size::new(5, 3));
        assert_eq!(rows(&t), ["abc中", "", ""]);
        let mut t = term(4, 3, "abc界\x1b[2;1H\x1b[31m中".as_bytes());
        t.resize(Size::new(5, 3));
        assert_eq!(rows(&t), ["abc中", "", ""]);
        assert_eq!(cell(&t, 0, 3).fg, Color::Indexed(1));
        assert_eq!(cell(&t, 0, 3).width, CellWidth::Wide);
        let mut t = term(4, 1, "abc界\r中".as_bytes());
        t.resize(Size::new(5, 1));
        assert_eq!(rows(&t), ["abc中"]);
        let t = term(4, 3, "\x1b[?1049habc界\x1b[2;1H中".as_bytes());
        assert!(pads(&t, 0));
    }

    /// X29: once the row no longer starts with a wide character, the
    /// padding goes, as it does in alacritty.
    #[test]
    fn x29_the_padding_goes_when_the_row_no_longer_starts_wide() {
        for (overwrite, widened) in [
            ("\x1b[2;1Hx", "abc x"),
            ("\x1b[2;2Hx", "abc  x"),
            ("\x1b[2;2H中", "abc  中"),
        ] {
            let mut t = term(4, 3, format!("abc界{overwrite}").as_bytes());
            assert!(!pads(&t, 0), "{overwrite:?}");
            t.resize(Size::new(8, 3));
            assert_eq!(rows(&t), [widened, "", ""], "{overwrite:?}");
        }
        let mut t = term(4, 3, "abc\r\n界\x1b[2;1H中".as_bytes());
        assert!(!pads(&t, 0));
        t.resize(Size::new(8, 3));
        assert_eq!(rows(&t), ["abc", "中", ""]);
    }

    /// X29: after the overwrite the screen reflows, narrowing and widening,
    /// as one that printed the new character in the first place does.
    #[test]
    fn x29_the_overwritten_screen_reflows_like_one_printed_directly() {
        let mut over = term(4, 4, "abc界de\x1b[2;1H中".as_bytes());
        let mut direct = term(4, 4, "abc中de\x1b[2;3H".as_bytes());
        for cols in [8, 4, 3, 2, 5, 4] {
            over.resize(Size::new(cols, 4));
            direct.resize(Size::new(cols, 4));
            for row in 0..4 {
                assert_eq!(over.view_row(row), direct.view_row(row), "{cols} columns");
            }
            assert_eq!(at(&over), at(&direct), "{cols} columns");
            assert_eq!(
                over.scroll_position(),
                direct.scroll_position(),
                "{cols} columns"
            );
        }
    }
}
