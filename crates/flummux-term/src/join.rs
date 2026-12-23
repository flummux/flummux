//! Joining a character to the cell before the cursor, and widening that cell
//! when the characters in it then take two columns (X43).

use std::iter::once;

use flummux_protocol::CellWidth;

use crate::cell::{push_mark, spacer_after};
use crate::print::{advance, make_room, write_cell};
use crate::terminal::Emulator;
use crate::width::{EMOJI_SELECTOR, char_width, joined_width};

/// Adds `c` to the cell before the cursor if it joins what that cell holds.
/// Returns whether `c` is dealt with, so that it is not to be printed.
///
/// While a wrap is pending the cell is taken as the last of its row and gets no
/// wider, since the row has no column for a second half: [`EMOJI_SELECTOR`]
/// is then left out, and anything else that would widen it is left to be
/// printed.
pub(crate) fn join(emu: &mut Emulator, c: char) -> bool {
    let row = emu.cursor.row;
    let Some(col) = column_before_cursor(emu, c) else {
        return false;
    };
    let Some(cell) = emu.grid.cell(row, col) else {
        return false;
    };
    let width = if cell.width == CellWidth::Wide { 2 } else { 1 };
    let held = once(cell.ch).chain(cell.zerowidth.iter().copied());
    let Some(joined) = joined_width(held, width, c) else {
        return false;
    };
    if joined > width {
        if emu.cursor.pending_wrap {
            return c == EMOJI_SELECTOR;
        }
        widen(emu, col);
    }
    if let Some(cell) = emu.grid.cell_mut(row, col) {
        push_mark(cell, c);
    }
    true
}

/// The column of the cell `c` may join: the one before the cursor, or the
/// cursor's own while a wrap is pending (the cursor then stays on the cell it
/// just printed), and the wide character itself if that cell is its spacer.
/// There is none at column 0 with no wrap pending, nor, for a character that
/// takes columns, with the cursor in the middle of a wide character.
fn column_before_cursor(emu: &Emulator, c: char) -> Option<u16> {
    let is_spacer = |col| {
        emu.grid
            .cell(emu.cursor.row, col)
            .is_some_and(|cell| cell.width == CellWidth::WideSpacer)
    };
    let mut col = emu.cursor.col;
    if !emu.cursor.pending_wrap {
        if char_width(c) > 0 && is_spacer(col) {
            return None;
        }
        col = col.checked_sub(1)?;
    }
    Some(if is_spacer(col) {
        col.saturating_sub(1)
    } else {
        col
    })
}

/// Makes the narrow cell at `col`, straight before the cursor, take the
/// cursor's column too. Its spacer has its colours and attributes, whatever
/// the pen's are now.
fn widen(emu: &mut Emulator, col: u16) {
    make_room(emu, 1);
    let Some(cell) = emu.grid.cell_mut(emu.cursor.row, col) else {
        return;
    };
    cell.width = CellWidth::Wide;
    let spacer = spacer_after(cell);
    write_cell(emu, spacer);
    advance(emu);
}

#[cfg(test)]
mod tests {
    use std::iter::once;

    use flummux_protocol::{Cell, CellWidth, Color};

    use crate::testing::{CONFIG, at, cell, rows, term, text};
    use crate::{Size, Terminal};

    /// X43: alacritty gives each character with columns a cell of its own.
    #[test]
    fn x43_an_emoji_of_several_characters_is_one_wide_cell() {
        for emoji in [
            "\u{2764}\u{fe0f}",
            "\u{26a0}\u{fe0f}",
            "1\u{fe0f}\u{20e3}",
            "👨\u{200d}👩\u{200d}👧",
            "👍🏽",
            "✊🏽",
            "\u{261d}🏽",
            "🇫🇷",
            "\u{2764}\u{200d}🔥",
            "🏴\u{e0067}\u{e0062}\u{e007f}",
            "🧑🏻\u{200d}\u{2764}\u{fe0f}\u{200d}💋\u{200d}🧑🏿",
        ] {
            let t = term(10, 2, format!("{emoji}X").as_bytes());
            let first = cell(&t, 0, 0);
            let held: String = once(first.ch)
                .chain(first.zerowidth.iter().copied())
                .collect();
            assert_eq!(held, emoji);
            assert_eq!(first.width, CellWidth::Wide, "{emoji:?}");
            assert_eq!(cell(&t, 0, 1).width, CellWidth::WideSpacer, "{emoji:?}");
            assert_eq!(cell(&t, 0, 2).ch, 'X', "{emoji:?}");
            assert_eq!(at(&t), (0, 3), "{emoji:?}");
        }
    }

    #[test]
    fn x43_a_cluster_is_the_same_however_the_output_is_split() {
        let output = "\u{26a0}\u{fe0f}👨\u{200d}👩🇫🇷👍🏽".as_bytes();
        let whole = term(12, 2, output);
        let mut split = Terminal::new(Size::new(12, 2), CONFIG);
        for byte in output {
            split.feed(&[*byte]);
        }
        assert_eq!(split.view_row(0), whole.view_row(0));
        assert_eq!((at(&split), at(&whole)), ((0, 8), (0, 8)));
    }

    #[test]
    fn x43_the_spacer_takes_the_colours_of_the_character_it_widens() {
        let t = term(6, 1, "\x1b[41m\u{26a0}\x1b[42m\u{fe0f}".as_bytes());
        assert_eq!(cell(&t, 0, 0).width, CellWidth::Wide);
        assert_eq!(cell(&t, 0, 1).width, CellWidth::WideSpacer);
        assert_eq!(cell(&t, 0, 0).bg, Color::Indexed(1));
        assert_eq!(cell(&t, 0, 1).bg, Color::Indexed(1));
    }

    #[test]
    fn x43_widening_over_half_of_a_wide_char_blanks_the_rest_of_it() {
        let t = term(6, 1, "\u{26a0}中b\x1b[1;2H\u{fe0f}".as_bytes());
        assert_eq!(cell(&t, 0, 1).width, CellWidth::WideSpacer);
        assert_eq!(cell(&t, 0, 2), &Cell::default());
        assert_eq!(cell(&t, 0, 3).ch, 'b');
        assert_eq!(at(&t), (0, 2));
    }

    #[test]
    fn x43_widening_in_insert_mode_moves_the_row() {
        let t = term(6, 1, "xy\r\x1b[4h\u{26a0}\u{fe0f}Z".as_bytes());
        assert_eq!(text(&t, 0), "\u{26a0} Zxy");
        assert_eq!(at(&t), (0, 3));
    }

    /// X43: half a wide character cannot be shown, so in the last column
    /// what would widen the character there does not.
    #[test]
    fn x43_nothing_widens_in_the_last_column() {
        let t = term(4, 2, "abc\u{26a0}\u{fe0f}".as_bytes());
        assert_eq!(cell(&t, 0, 3).width, CellWidth::Normal);
        assert_eq!(cell(&t, 0, 3).zerowidth.len(), 0);
        assert_eq!(at(&t), (0, 3));
        for (output, shown, cursor) in [
            ("abc\u{26a0}\u{fe0f}X", ["abc\u{26a0}", "X"], (1, 1)),
            ("abc🇫🇷X", ["abc🇫", "🇷X"], (1, 2)),
            ("abc\u{2764}\u{200d}🔥X", ["abc\u{2764}", "🔥 X"], (1, 3)),
            ("ab👨\u{200d}👩X", ["ab👨", "X"], (1, 1)),
        ] {
            let t = term(4, 2, output.as_bytes());
            assert_eq!(rows(&t), shown, "{output:?}");
            assert_eq!(at(&t), cursor, "{output:?}");
        }
        let t = term(4, 2, "\x1b[?7labc\u{26a0}\u{fe0f}X".as_bytes());
        assert_eq!(rows(&t), ["abcX", ""]);
    }

    #[test]
    fn x43_a_selector_with_nothing_before_it_is_dropped() {
        let t = term(4, 1, "a\r\u{fe0f}".as_bytes());
        assert_eq!(cell(&t, 0, 0).zerowidth.len(), 0);
        assert_eq!(at(&t), (0, 0));
    }

    #[test]
    fn x43_a_character_joins_the_cell_the_cursor_was_moved_after() {
        let t = term(8, 2, "👍\x1b[2;1Hx\x1b[1;3H🏽".as_bytes());
        assert_eq!(cell(&t, 0, 0).zerowidth.as_slice(), ['🏽']);
        assert_eq!(at(&t), (0, 2));
    }

    #[test]
    fn x43_nothing_with_columns_joins_from_the_middle_of_a_wide_character() {
        for (output, printed) in [("👍\x1b[1;2H🏽X", '🏽'), ("👨\u{200d}\x1b[1;2H👩X", '👩')]
        {
            let t = term(8, 1, output.as_bytes());
            assert_eq!(cell(&t, 0, 0), &Cell::default(), "{output:?}");
            assert_eq!(cell(&t, 0, 1).ch, printed);
            assert_eq!(cell(&t, 0, 1).width, CellWidth::Wide);
            assert_eq!(cell(&t, 0, 1).zerowidth.len(), 0);
            assert_eq!(cell(&t, 0, 3).ch, 'X');
            assert_eq!(at(&t), (0, 4));
        }
        let t = term(8, 1, "👍\x1b[1;2H\u{fe0f}".as_bytes());
        assert_eq!(cell(&t, 0, 0).zerowidth.as_slice(), ['\u{fe0f}']);
        assert_eq!(at(&t), (0, 1));
    }

    #[test]
    fn x43_nothing_widens_in_one_column() {
        let t = term(1, 3, "\u{26a0}\u{fe0f}🇫🇷".as_bytes());
        assert_eq!(rows(&t), ["\u{26a0}", "🇫", "🇷"]);
        assert_eq!(cell(&t, 0, 0).zerowidth.len(), 0);
    }

    /// X43 with X2: an emoji too wide for the screen is still one cell, and
    /// is whole once the screen is wide enough.
    #[test]
    fn x43_a_wide_emoji_is_joined_in_one_column() {
        let mut t = term(1, 3, "👍🏽👨\u{200d}👩".as_bytes());
        for (row, marks) in [(0, &['🏽'][..]), (1, &['\u{200d}', '👩'])] {
            assert_eq!(cell(&t, row, 0).zerowidth.as_slice(), marks);
            assert_eq!(cell(&t, row, 0).width, CellWidth::Wide);
        }
        t.resize(Size::new(4, 3));
        assert_eq!(rows(&t)[0], "👍 👨");
        assert_eq!(cell(&t, 0, 0).zerowidth.as_slice(), ['🏽']);
        assert_eq!(cell(&t, 0, 1).width, CellWidth::WideSpacer);
        assert_eq!(cell(&t, 0, 2).zerowidth.as_slice(), ['\u{200d}', '👩']);
    }
}
