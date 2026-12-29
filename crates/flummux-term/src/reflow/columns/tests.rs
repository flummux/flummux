use flummux_protocol::{Attrs, Cell, Color, Marks};

use super::*;
use crate::reflow::view_top;
use crate::testing::{at, cell, rows, scrolled_back_under_two_full_lines, term};
use crate::{Config, Size, Terminal};

mod round_trips;

/// A seeded xorshift64 generator, so every run sees the same cases.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number in `0..n`.
    fn below(&mut self, n: usize) -> usize {
        let n = u64::try_from(n).unwrap();
        usize::try_from(self.next() % n).unwrap()
    }

    /// A number in `lo..=hi`.
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.below(hi - lo + 1)
    }
}

const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz";

/// The history limits the generated terminals keep.
const LIMITS: [usize; 5] = [0, 1, 3, 10, 40];

/// Output a program might write to a `cols` x `rows` screen: lines, wide
/// characters that land on row ends and leave padding, coloured blanks,
/// cursor moves that save the cursor, inserted and scrolled lines and erased line ends.
fn output(rng: &mut Rng, cols: usize, rows: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    for _ in 0..rng.range(0, 160) {
        match rng.below(14) {
            0..=2 => bytes.extend_from_slice(b"\r\n"),
            3 => bytes.extend_from_slice("中".as_bytes()),
            4 => bytes.extend_from_slice("a中中中中中中中中中".as_bytes()),
            5..=7 => {
                for _ in 0..rng.range(1, 2 * cols) {
                    bytes.push(LETTERS[rng.below(LETTERS.len())]);
                }
            }
            8 => bytes.resize(bytes.len() + rng.range(1, cols), b' '),
            9 => bytes.extend_from_slice(b"\x1b[44m \x1b[0m"),
            10 => {
                let (row, col) = (rng.range(1, rows), rng.range(1, cols));
                bytes.extend_from_slice(format!("\x1b[{row};{col}H\x1b7").as_bytes());
            }
            11 => bytes.extend_from_slice(b"\x1b[L"),
            12 => bytes.extend_from_slice(b"\x1b[T"),
            _ => bytes.extend_from_slice(b"\x1b[K"),
        }
    }
    bytes
}

fn to_u16(n: usize) -> u16 {
    u16::try_from(n).unwrap()
}

/// A generated terminal, and a narrower width to change it to. Half have
/// lost rows and got them back, which pushes rows into history and clears
/// wraps and their padding (X17, X31); half have printed at other widths
/// since, which can leave rows lent (X52); a third have their view scrolled
/// back.
fn generated(rng: &mut Rng) -> (Terminal, u16) {
    let cols = rng.range(2, 41);
    let rows = rng.range(1, 12);
    let history = LIMITS[rng.below(LIMITS.len())];
    let size = Size::new(to_u16(cols), to_u16(rows));
    let mut t = Terminal::new(size, Config { history });
    t.feed(&output(rng, cols, rows));
    if rng.below(2) == 0 {
        t.resize(Size::new(size.cols, to_u16(rng.range(1, 12))));
        t.resize(size);
    }
    let mut width = cols;
    if rng.below(2) == 0 {
        for _ in 0..rng.range(1, 3) {
            width = rng.range(2, 41);
            t.resize(Size::new(to_u16(width), size.rows));
            t.feed(&output(rng, width, rows));
        }
    }
    if rng.below(3) == 0 {
        t.scroll(i32::try_from(rng.below(20)).unwrap());
    }
    (t, to_u16(rng.range(1, width - 1)))
}

/// What narrowing a copy of `t`'s primary screen to `to` columns works
/// on.
fn prepared(t: &Terminal, to: u16) -> (Width, Vec<Vec<Slot>>) {
    let emu = t.emulator();
    let mut grid = emu.grid.clone();
    let mut cursor = emu.cursor;
    let mut saved = emu.saved.cursor;
    let mut history = emu.history.clone();
    let top = view_top(&history);
    let mut screen = Screen {
        grid: &mut grid,
        cursor: &mut cursor,
        saved: &mut saved,
        history: &mut history,
        reflow: true,
    };
    prepare(&mut screen, to, top)
}

/// The states narrowing `lines` leaves, skipping the lines the limit drops
/// and splitting every line, after asserting both give the same rows.
fn narrowed_both_ways(state: Width, lines: Vec<Vec<Slot>>) -> (Width, Width) {
    let (mut bounded, mut reference) = (state, state);
    assert_eq!(
        shrink(&mut bounded, lines.clone()),
        shrink_from(&mut reference, lines, 0)
    );
    (bounded, reference)
}

#[test]
fn skipping_lines_the_limit_drops_changes_nothing() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let cases = 5000;
    let (mut skipped, mut skipped_lent) = (0, 0);
    for case in 0..cases {
        let (t, to) = generated(&mut rng);
        let (state, lines) = prepared(&t, to);
        if first_kept(&state, &lines) > 0 {
            skipped += 1;
            skipped_lent += usize::from(state.lent.lines > 0);
        }
        let (mut bounded, mut reference) = (state, state);
        let a = shrink(&mut bounded, lines.clone());
        let b = shrink_from(&mut reference, lines, 0);
        assert_eq!(a, b, "rows, case {case}");
        assert_eq!(bounded.cursor, reference.cursor, "cursor, case {case}");
        assert_eq!(bounded.offset, reference.offset, "offset, case {case}");
        assert_eq!(bounded.restored, reference.restored, "saved, case {case}");
        let history = a.len() - bounded.rows;
        let lent = |state: &Width| {
            let Lent {
                blank,
                lines,
                col,
                cols,
            } = state.lent;
            // With all of history lent no line comes before that text, and
            // the column does not count.
            (blank, lines, (lines < history).then_some(col), cols)
        };
        assert_eq!(lent(&bounded), lent(&reference), "lent, case {case}");
        assert_eq!(bounded.floor, reference.floor, "floor, case {case}");
    }
    assert!(
        skipped * 5 >= cases,
        "only {skipped} of {cases} cases skipped any line"
    );
    assert!(
        skipped_lent * 20 >= cases,
        "only {skipped_lent} of them had lines lent"
    );
}

#[test]
fn first_kept_counts_no_cells_after_the_cursor() {
    let mut t = Terminal::new(Size::new(6, 3), Config { history: 8 });
    for _ in 0..10 {
        t.feed(b"abcdef\r\n");
    }
    t.feed(b"abcdef");
    // The 11 rows kept at 2 columns take more than 20 cells. From the bottom
    // row they are lines 7 to 10. On the top row, line 8, the cells from the
    // cursor on do not count.
    for (goto, first) in [("3;6", 7), ("1;1", 4), ("1;4", 5)] {
        t.feed(format!("\x1b[{goto}H").as_bytes());
        let (state, lines) = prepared(&t, 2);
        assert_eq!(lines.len(), 11);
        assert_eq!(first_kept(&state, &lines), first, "{goto}");
        let whole = Width {
            reflow: false,
            ..state
        };
        assert_eq!(first_kept(&whole, &lines), 0);
        let (bounded, reference) = narrowed_both_ways(state, lines);
        assert_eq!(bounded.cursor, reference.cursor, "{goto}");
    }
}

#[test]
fn skipping_lines_above_the_view_top_anchors_as_the_full_narrowing_does() {
    let t = scrolled_back_under_two_full_lines();
    let (state, lines) = prepared(&t, 3);
    assert_eq!(first_kept(&state, &lines), 1);
    let (bounded, reference) = narrowed_both_ways(state, lines);
    assert_eq!(bounded.offset, 2);
    assert_eq!(reference.offset, 2);
}

/// X27: alacritty clamps the cursor onto the screen before it places the
/// row the cursor's line joins, so widening a one-row screen leaves
/// `ABCDE` in history, a blank row on screen and the cursor at the left.
#[test]
fn x27_widening_one_row_brings_the_joined_line_back() {
    let mut t = term(4, 1, b"ABCDE");
    assert_eq!(rows(&t), ["E"]);
    t.resize(Size::new(6, 1));
    assert_eq!(rows(&t), ["ABCDE"]);
    assert_eq!(at(&t), (0, 5));
    assert_eq!(t.scroll_position(), (0, 0));
    t.feed(b"X");
    assert_eq!(rows(&t), ["ABCDEX"]);
}

/// X27: a cursor after the last cell of a joined row that its line fills
/// waits there to wrap; alacritty leaves it on a blank row.
#[test]
fn x27_a_cursor_after_a_full_joined_row_waits_there_to_wrap() {
    let mut t = term(4, 1, b"ABCDEF");
    t.resize(Size::new(6, 1));
    assert_eq!(rows(&t), ["ABCDEF"]);
    assert_eq!(at(&t), (0, 5));
    t.feed(b"X");
    assert_eq!(rows(&t), ["X"]);
    t.scroll(1);
    assert_eq!(rows(&t), ["ABCDEF"]);
}

/// X27: on any height, a cursor on the top row whose line continues the
/// newest line of history follows its character into it, and that line
/// comes back onto the top row whatever is under it; alacritty leaves it
/// in history.
#[test]
fn x27_the_top_row_takes_back_the_line_its_cursor_joined() {
    for (under, bottom) in [(&b""[..], ""), (&b"zz"[..], "zz")] {
        let mut t = term(
            4,
            2,
            &[&b"h\r\nABCDE\r\n"[..], under, b"\x1b[1;2H"].concat(),
        );
        assert_eq!(rows(&t), ["E", bottom]);
        t.resize(Size::new(6, 2));
        assert_eq!(rows(&t), ["ABCDE", bottom]);
        assert_eq!(at(&t), (0, 5));
        assert_eq!(t.scroll_position(), (0, 1));
    }
}

/// X27: a cursor in the middle of its line follows its character into the
/// line of history it joins, and a blank row under it goes to bring that
/// line down; alacritty puts the cursor at the left of what is left.
#[test]
fn x27_a_cursor_mid_line_follows_its_character_back_onto_the_screen() {
    let mut t = term(4, 2, b"h\r\nABCDEFG\r\n\x1b[1;1H");
    assert_eq!(rows(&t), ["EFG", ""]);
    t.resize(Size::new(6, 2));
    assert_eq!(rows(&t), ["ABCDEF", "G"]);
    assert_eq!(at(&t), (0, 4));
    t.feed(b"X");
    assert_eq!(rows(&t), ["ABCDXF", "G"]);
}

/// X27 ends where the rest of the cursor's line keeps cells and no blank
/// row at the bottom of the screen can go to make room, even with a blank
/// row under the cursor: its character stays in history and the cursor goes
/// to the top left, as in alacritty.
#[test]
fn x27_a_cursor_whose_character_stays_in_history_goes_to_the_top_left() {
    let mut t = term(4, 1, b"ABCDEFG\x1b[1;1H");
    t.resize(Size::new(6, 1));
    assert_eq!(rows(&t), ["G"]);
    assert_eq!(at(&t), (0, 0));
    t.scroll(1);
    assert_eq!(rows(&t), ["ABCDEF"]);

    let mut t = term(4, 2, b"h\r\nABCDEFG\r\nzz\x1b[1;1H");
    t.resize(Size::new(6, 2));
    assert_eq!(rows(&t), ["G", "zz"]);
    assert_eq!(at(&t), (0, 0));

    let mut t = term(4, 3, b"h\r\nABCDEFG\r\n\r\nzz\x1b[1;1H");
    t.resize(Size::new(6, 3));
    assert_eq!(rows(&t), ["G", "", "zz"]);
    assert_eq!(at(&t), (0, 0));
}

/// X27: a wide character the cursor follows into the line of history
/// comes back with it; one that does not fit there stays on the cursor's
/// row, with the cursor.
#[test]
fn x27_a_wide_character_at_the_join_comes_back_with_the_cursor() {
    let mut t = term(4, 1, "ABC中".as_bytes());
    assert_eq!(rows(&t), ["中"]);
    t.resize(Size::new(6, 1));
    assert_eq!(rows(&t), ["ABC中"]);
    assert_eq!(at(&t), (0, 5));
    t.feed(b"X");
    assert_eq!(cell(&t, 0, 3).ch, '中');
    assert_eq!(cell(&t, 0, 5).ch, 'X');

    let mut t = term(4, 1, "ABCD中".as_bytes());
    t.resize(Size::new(5, 1));
    assert_eq!(rows(&t), ["中"]);
    assert_eq!(at(&t), (0, 2));
    t.scroll(1);
    assert_eq!(rows(&t), ["ABCD"]);
}

/// X27: with the history full, the newest line comes back onto the
/// screen and the history keeps the rest.
#[test]
fn x27_a_full_history_gives_back_its_newest_line() {
    let mut t = Terminal::new(Size::new(4, 1), Config { history: 2 });
    t.feed(b"old1\r\nold2\r\nABCDE");
    assert_eq!(t.scroll_position(), (0, 2));
    t.resize(Size::new(6, 1));
    assert_eq!(rows(&t), ["ABCDE"]);
    assert_eq!(at(&t), (0, 5));
    assert_eq!(t.scroll_position(), (0, 1));
    t.scroll(1);
    assert_eq!(rows(&t), ["old2"]);
}

/// X27 needs a line of history to join: with none kept, the start of the
/// wrapped line is gone and the cursor's line stays as it is.
#[test]
fn x27_with_no_history_the_cursor_line_has_nothing_to_join() {
    let mut t = Terminal::new(Size::new(4, 1), Config { history: 0 });
    t.feed(b"ABCDE");
    t.resize(Size::new(6, 1));
    assert_eq!(rows(&t), ["E"]);
    assert_eq!(at(&t), (0, 1));
    t.feed(b"X");
    assert_eq!(rows(&t), ["EX"]);
}

/// X27 with X26: a view scrolled back keeps its top line while the live
/// screen takes back the joined line; a view whose top line is the joined
/// one is left with too few rows under it and goes live.
#[test]
fn x27_a_scrolled_back_view_keeps_its_top_line_as_the_joined_line_returns() {
    let mut t = term(4, 1, b"old1\r\nold2\r\nABCDE");
    t.scroll(2);
    assert_eq!(rows(&t), ["old2"]);
    t.resize(Size::new(6, 1));
    assert_eq!(rows(&t), ["old2"]);
    assert_eq!(t.scroll_position(), (1, 2));
    t.scroll(-1);
    assert_eq!(rows(&t), ["ABCDE"]);
    assert_eq!(at(&t), (0, 5));

    let mut t = term(4, 1, b"old1\r\nold2\r\nABCDE");
    t.scroll(1);
    assert_eq!(rows(&t), ["ABCD"]);
    t.resize(Size::new(6, 1));
    assert_eq!(rows(&t), ["ABCDE"]);
    assert_eq!(t.scroll_position(), (0, 2));
}

/// `bytes` fed to a `cols` x 3 primary screen and to a `cols` x 3
/// alternate one, each then resized to `to`.
fn x30_on_both_screens(cols: u16, bytes: &[u8], to: Size) -> [Terminal; 2] {
    [&b""[..], b"\x1b[?1049h"].map(|enter| {
        let mut t = term(cols, 3, &[enter, bytes].concat());
        t.resize(to);
        t
    })
}

/// X30: alacritty widens the alternate screen without touching a pending
/// wrap, so after `abc` on three columns the next character goes to the
/// next row. flummux-term puts the cursor after `c`, where the primary
/// screen's reflow puts it, whether the rows change too or not.
#[test]
fn x30_widening_the_alternate_screen_takes_back_a_pending_wrap() {
    for to in [Size::new(5, 3), Size::new(5, 2), Size::new(5, 4)] {
        for mut t in x30_on_both_screens(3, b"abc", to) {
            assert_eq!(at(&t), (0, 3), "{to:?}");
            t.feed(b"d");
            assert_eq!(rows(&t)[..2], ["abcd", ""], "{to:?}");
            assert_eq!(at(&t), (0, 4), "{to:?}");
        }
    }
}

/// X30: widened by one, the cursor is on the new last column with no wrap
/// pending; the next character fills it and waits there to wrap.
#[test]
fn x30_widening_by_one_lands_on_the_new_last_column() {
    for mut t in x30_on_both_screens(3, b"abc", Size::new(4, 3)) {
        assert_eq!(at(&t), (0, 3));
        t.feed(b"d");
        assert_eq!(at(&t), (0, 3));
        t.feed(b"e");
        assert_eq!(rows(&t)[..2], ["abcd", "e"]);
    }
}

/// X30: a wide character ending in the last column leaves the cursor on
/// its spacer; widening puts it after the spacer, not on it.
#[test]
fn x30_a_wide_character_in_the_last_column_is_followed_after_widening() {
    for mut t in x30_on_both_screens(4, "ab中".as_bytes(), Size::new(6, 3)) {
        assert_eq!(at(&t), (0, 4));
        t.feed(b"x");
        assert_eq!(cell(&t, 0, 2).ch, '中');
        assert_eq!(cell(&t, 0, 4).ch, 'x');
        assert_eq!(rows(&t)[1], "");
    }
}

/// X30 with autowrap off: the cursor is on the last character, not after it,
/// and stays on it, as in tmux. alacritty keeps the wrap that the last column
/// left pending, which moves `e` down once autowrap is back on.
#[test]
fn x30_with_autowrap_off_the_cursor_stays_on_the_last_character() {
    for mut t in x30_on_both_screens(3, b"\x1b[?7labc", Size::new(5, 3)) {
        assert_eq!(at(&t), (0, 2));
        t.feed(b"d\x1b[?7he");
        assert_eq!(rows(&t)[..2], ["abde", ""]);
        assert_eq!(at(&t), (0, 4));
    }
    let mut t = term(5, 3, b"\x1b[?7labcde");
    t.resize(Size::new(3, 3));
    t.feed(b"X");
    assert_eq!(rows(&t), ["abc", "dX", ""]);
}

/// As in tmux, the wrap mode the row was printed with decides, not the one in
/// force at the resize, and a cursor that narrowing left at the edge is after
/// its character with wrap mode off too. The saved cursor does the same.
#[test]
fn x30_the_wrap_mode_the_row_was_printed_with_decides() {
    for (text, widths, end) in [
        ("\x1b[?7labc", &[3, 5][..], "abcX"),
        ("abcde\x1b[?7l", &[10], "abcdeX"),
        ("\x1b[?7labcde\x1b[?7h", &[10], "abcdX"),
    ] {
        for (save, restore) in [("", ""), ("\x1b7", "\x1b[H\x1b8")] {
            let mut t = term(5, 3, format!("{text}{save}").as_bytes());
            for &cols in widths {
                t.resize(Size::new(cols, 3));
            }
            t.feed(format!("{restore}X").as_bytes());
            assert_eq!(rows(&t), [end, "", ""], "{text:?} {save:?}");
        }
    }
}

/// X30, narrowing: a cursor past the new last column waits there to wrap, on
/// the alternate screen too, as in tmux. alacritty clamps it onto the last
/// cell there, which the next character then overwrites.
#[test]
fn x30_narrowing_past_the_cursor_leaves_it_waiting_to_wrap() {
    for mut t in x30_on_both_screens(5, b"abc", Size::new(3, 3)) {
        assert_eq!(at(&t), (0, 2));
        t.feed(b"f");
        assert_eq!(rows(&t), ["abc", "f", ""]);
    }
    for text in ["abcd", "abcde", "\x1b[?7labcde\x1b[?7h"] {
        let mut t = term(5, 3, format!("\x1b[?1049h{text}").as_bytes());
        t.resize(Size::new(3, 3));
        assert_eq!(at(&t), (0, 2));
        t.feed(b"f");
        assert_eq!(rows(&t), ["abc", "f", ""], "{text:?}");
    }
}

#[test]
fn x30_the_alternate_screen_narrowed_to_its_text_and_widened_prints_after_it() {
    let mut t = term(5, 3, b"\x1b[?1049h\x1b[?7labc");
    t.resize(Size::new(3, 3));
    t.resize(Size::new(5, 3));
    t.feed(b"X");
    assert_eq!(rows(&t), ["abcX", "", ""]);
}

/// X30 needs the width to change: a resize of the rows alone keeps a
/// pending wrap on either screen.
#[test]
fn x30_a_rows_only_resize_keeps_the_pending_wrap() {
    for to in [Size::new(3, 2), Size::new(3, 4)] {
        for mut t in x30_on_both_screens(3, b"abc", to) {
            assert_eq!(at(&t), (0, 2), "{to:?}");
            t.feed(b"d");
            assert_eq!(rows(&t)[..2], ["abc", "d"], "{to:?}");
        }
    }
}

/// X30 and leaving: `?47` gives the primary screen the alternate cursor,
/// no longer waiting to wrap; `?1049` brings back the primary's own
/// cursor, whose pending wrap its reflow took back.
#[test]
fn x30_leaving_the_alternate_screen_after_widening() {
    let mut t = term(3, 3, b"\x1b[?47habc");
    t.resize(Size::new(5, 3));
    t.feed(b"\x1b[?47lz");
    assert_eq!(rows(&t), ["   z", "", ""]);
    let mut t = term(3, 3, b"xyz\x1b[?1049h\x1b[2;1Habc");
    t.resize(Size::new(5, 3));
    t.feed(b"d");
    assert_eq!(rows(&t)[1], "abcd");
    t.feed(b"\x1b[?1049lw");
    assert_eq!(rows(&t), ["xyzw", "", ""]);
    assert_eq!(at(&t), (0, 4));
}

/// Every character of the history and the screen that is not a space.
fn letters(t: &Terminal) -> String {
    let text: String = t.lines_text(0..usize::MAX, false).collect();
    text.replace(' ', "")
}

#[test]
fn x2_one_column_and_back_keeps_every_character() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let mut wide = 0;
    for case in 0..2000 {
        let (cols, rows) = (rng.range(2, 41), rng.range(1, 12));
        let size = Size::new(to_u16(cols), to_u16(rows));
        let mut t = Terminal::new(size, Config { history: 100_000 });
        t.feed(&output(&mut rng, cols, rows));
        // With no text after the cursor there is none to cut (X53).
        t.feed(b"\x1b[99;99H");
        let before = letters(&t);
        wide += usize::from(before.contains('中'));
        t.resize(Size::new(1, size.rows));
        assert_eq!(letters(&t), before, "at one column, case {case}");
        t.resize(Size::new(to_u16(rng.range(2, 41)), size.rows));
        assert_eq!(letters(&t), before, "widened, case {case}");
    }
    assert!(wide > 1000, "only {wide} cases had a wide character");
}

/// X2, on a cell that holds an emoji of several characters as marks.
#[test]
fn x2_the_spacer_dropped_for_one_column_is_restored() {
    let wide = Cell {
        ch: '👨',
        zerowidth: vec!['\u{200d}', '👩', '\u{200d}', '👧'].into(),
        width: CellWidth::Wide,
        fg: Color::Indexed(3),
        bg: Color::Rgb(1, 2, 3),
        attrs: Attrs::BOLD,
    };
    let spacer = Cell {
        ch: ' ',
        zerowidth: Marks::new(),
        width: CellWidth::WideSpacer,
        ..wide
    };
    let slot = |cell: &Cell, wrap| Slot {
        cell: cell.clone(),
        wrap,
        padding: false,
    };
    let whole = vec![slot(&wide, false), slot(&spacer, true)];
    let mut line = whole.clone();
    drop_spacers(&mut line);
    assert_eq!(line, [slot(&wide, true)]);
    restore_spacer(&mut line);
    assert_eq!(line, whole);
}
