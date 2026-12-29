//! X52: widening gives back the blank rows that narrowing took from under the
//! cursor (X46) before it fills the screen from history, where alacritty and
//! tmux, which take none, always fill it from history.

use std::fmt::Write as _;

use super::{Rng, to_u16};
use crate::testing::{at, rows, term};
use crate::{Config, Size, Terminal};

/// All that a person can see of `t`: its rows, the cursor, how far back the
/// view is and the lines of history, and the text with the history.
type Seen = (Vec<String>, (u16, u16), (usize, usize), Vec<String>);

fn seen(t: &Terminal) -> Seen {
    let text = t.lines_text(0..usize::MAX, false).collect();
    (rows(t), at(t), t.scroll_position(), text)
}

/// Gives `t` each width of `widths` in turn, its rows unchanged.
fn widths(t: &mut Terminal, widths: &[u16]) {
    for &cols in widths {
        t.resize(Size::new(cols, t.size().rows));
    }
}

/// The screen of issue #415, 10 x 6 under four lines of history, with the
/// cursor moved by `goto`.
fn issue_415(goto: &str) -> Terminal {
    let text = "h1\r\nh2\r\nh3\r\nh4\r\n0123456789\r\n$ \r\n\n\n\n";
    term(10, 6, format!("{text}{goto}").as_bytes())
}

#[test]
fn x52_narrowing_and_widening_leaves_the_screen_as_it_was() {
    // After the prompt, and in the line that wraps, before and after the wrap.
    for goto in ["\x1b[2;3H", "\x1b[1;5H", "\x1b[1;9H", "\x1b[1;10H"] {
        let mut t = issue_415(goto);
        let start = seen(&t);
        assert_eq!(start.0, ["0123456789", "$", "", "", "", ""]);
        for narrow in [8, 9, 5, 8] {
            widths(&mut t, &[narrow, 10]);
            assert_eq!(seen(&t), start, "{goto:?} by way of {narrow}");
        }
        widths(&mut t, &[9, 8, 7, 5, 6, 9, 10]);
        assert_eq!(seen(&t), start, "{goto:?} in steps");
    }
}

/// Text of up to 14 lines over and on a screen of `cols` x `rows`, wide
/// characters among it, then a prompt with the cursor after it and up to
/// `rows - 1` blank rows below.
fn text_over_blank_rows(rng: &mut Rng, cols: usize, rows: usize) -> String {
    let mut text = String::new();
    for _ in 0..rng.below(14) {
        for _ in 0..rng.below(3 * cols) {
            text.push(['a', 'b', 'c', 'd', 'e', 'f', 'g', '中'][rng.below(8)]);
        }
        text.push_str("\r\n");
    }
    let below = rng.below(rows);
    text.push_str("$ x");
    text.extend(std::iter::repeat_n('\n', below));
    if below > 0 {
        write!(text, "\x1b[{below}A").unwrap();
    }
    text
}

/// A screen of text that was then given `resizes` widths, after each of which a
/// program may print more, or clear the rows from one on and print its prompt
/// there.
fn used_terminal(rng: &mut Rng, resizes: usize) -> Terminal {
    let (cols, rows) = (rng.range(4, 15), rng.range(1, 8));
    let size = Size::new(to_u16(cols), to_u16(rows));
    let mut t = Terminal::new(size, Config { history: 100_000 });
    t.feed(text_over_blank_rows(rng, cols, rows).as_bytes());
    for _ in 0..resizes {
        let cols = rng.range(2, 15);
        widths(&mut t, &[to_u16(cols)]);
        match rng.below(3) {
            0 => {}
            1 => {
                t.feed(b"\r\x1b[J");
                t.feed(text_over_blank_rows(rng, cols, rows).as_bytes());
            }
            _ => {
                let row = rng.range(1, rows);
                t.feed(format!("\x1b[{row};1H\x1b[J$ x").as_bytes());
            }
        }
    }
    t
}

/// Every other pane was never resized before, the others up to four times.
#[test]
fn x52_any_way_through_narrower_widths_and_back_changes_nothing() {
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    for case in 0..2000 {
        let resizes = rng.below(5) * (case % 2);
        let mut t = used_terminal(&mut rng, resizes);
        let cols = t.size().cols;
        let start = seen(&t);
        let mut way: Vec<u16> = (0..rng.range(1, 12))
            .map(|_| to_u16(rng.range(1, usize::from(cols))))
            .collect();
        way.push(cols);
        for round in 0..2 {
            widths(&mut t, &way);
            assert_eq!(seen(&t), start, "case {case}, round {round}: {way:?}");
        }
    }
}

/// Widened part of the way, the first cell that belongs on the screen is in the
/// middle of a row that would go into history. A blank row left under the
/// cursor then would pass for one that the program freed at the next width.
#[test]
fn x52_widening_part_of_the_way_leaves_no_blank_row_under_lines_pushed_out() {
    let mut t = term(8, 4, b"abcdefghijklmnop\r\n$ \n\n\x1b[2A");
    let start = seen(&t);
    assert_eq!(start.0, ["ijklmnop", "$", "", ""]);
    widths(&mut t, &[4, 5]);
    assert_eq!(rows(&t), ["fghij", "klmno", "p", "$"]);
    widths(&mut t, &[2, 5, 8]);
    assert_eq!(seen(&t), start);
}

/// The first cell of a wider screen takes no blank row in a pane that was never
/// narrowed, and lines that narrowing pushed out take none that the program has
/// freed since, as in tmux.
#[test]
fn x52_widening_keeps_blank_rows_that_narrowing_did_not_leave() {
    let mut t = term(4, 3, b"abcdefghijkl\r\n$ \n\x1b[A");
    let start = seen(&t);
    widths(&mut t, &[5]);
    assert_eq!(rows(&t), ["kl", "$", ""]);
    widths(&mut t, &[4]);
    assert_eq!(seen(&t), start);

    let text = b"h1\r\nABCDEFGHIJKL\r\nabcdefghijkl\r\n$ \r\nmenu\x1b[A";
    let mut t = term(12, 4, text);
    widths(&mut t, &[8]);
    t.feed(b"\x1b[2;1H\x1b[J$ ");
    for cols in [10, 12] {
        widths(&mut t, &[cols]);
        assert_eq!(rows(&t), ["abcdefgh", "$", "", ""], "{cols}");
    }

    // The narrower width after it does not change that.
    let mut t = term(6, 4, b"aaaaaaaa\r\nbbbbbbbbbbbbbbb\r\n$");
    widths(&mut t, &[4]);
    t.feed(b"\x1b[3;1H\x1b[Jaaaaaa\r\n$\n\n\x1b[2A");
    widths(&mut t, &[3, 5]);
    assert_eq!(rows(&t), ["a", "$", "", ""]);
}

/// The lines that narrowing pushed out would come down on the rows that the
/// program has freed since, one more on each round.
#[test]
fn x52_rows_freed_while_narrow_stay_blank_through_a_narrower_width() {
    let text = "h1\r\nh2\r\nh3\r\nh4\r\nABCDEFGHIJKL\r\nabcdefghijkl\r\nABCDEFGHIJKL\r\n$ ";
    let mut t = term(12, 6, text.as_bytes());
    widths(&mut t, &[10]);
    t.feed(b"\x1b[3;1H\x1b[J$ ");
    let start = seen(&t);
    assert_eq!(start.0, ["KL", "abcdefghij", "$", "", "", ""]);
    for _ in 0..3 {
        widths(&mut t, &[8, 10]);
        assert_eq!(seen(&t), start);
    }
    widths(&mut t, &[12]);
    assert_eq!(rows(&t), ["ABCDEFGHIJKL", "abcdefghij", "$", "", "", ""]);
}

/// A wide character is one cell in one column, so the first cell that belongs
/// on the screen is fewer cells into its row there.
#[test]
fn x52_rounds_by_way_of_one_column_change_nothing() {
    let mut t = term(8, 3, "cb中c中中a中a中\r\n$\n\x1b[A".as_bytes());
    widths(&mut t, &[7]);
    let start = seen(&t);
    assert_eq!(start.0, ["中 a中 a", "中", "$"]);
    for round in 0..4 {
        widths(&mut t, &[5, 1, 7]);
        assert_eq!(seen(&t), start, "round {round}");
    }
}

/// The start of the top row was in history at the wider width, and goes back
/// there when it fills a row of its own, but not with the cursor on it.
#[test]
fn x52_blank_rows_never_push_the_cursor_off_the_screen() {
    let mut t = term(5, 3, b"abcdef\r\n$\n\x1b[A");
    widths(&mut t, &[3]);
    assert_eq!(rows(&t), ["def", "$", ""]);
    t.feed(b"\x1b[1;1H");
    widths(&mut t, &[2]);
    assert_eq!(rows(&t), ["cd", "ef", "$"]);
    assert_eq!(at(&t), (0, 1));
}

#[test]
fn x52_lines_that_narrowing_pushed_out_come_back_before_blank_rows() {
    // One blank row for the two rows that `aaaa...` and `bbbb...` gain.
    let mut t = term(10, 4, b"h\r\naaaaaaaaaa\r\nbbbbbbbbbb\r\n$ \n\x1b[A");
    let start = seen(&t);
    assert_eq!(start.0, ["aaaaaaaaaa", "bbbbbbbbbb", "$", ""]);
    widths(&mut t, &[8]);
    assert_eq!(rows(&t), ["aa", "bbbbbbbb", "bb", "$"]);
    widths(&mut t, &[10]);
    assert_eq!(seen(&t), start);
}

#[test]
fn x52_lines_that_scroll_off_use_up_the_blank_rows() {
    let mut t = term(10, 5, b"h\r\naaaaaaaaaa\r\nbbbbbbbbbb\r\n$\n\n\x1b[2A");
    widths(&mut t, &[8]);
    assert_eq!(rows(&t), ["aaaaaaaa", "aa", "bbbbbbbb", "bb", "$"]);
    // At 10 columns there was room for these two.
    t.feed(b"\r\n1\r\n2");
    widths(&mut t, &[10]);
    assert_eq!(rows(&t), ["aaaaaaaaaa", "bbbbbbbbbb", "$", "1", "2"]);
    widths(&mut t, &[8]);
    t.feed(b"\r\n3");
    widths(&mut t, &[10]);
    assert_eq!(rows(&t), ["bbbbbbbbbb", "$", "1", "2", "3"]);
}

/// A shell that draws a prompt with text at its right edge again after each
/// resize clears the row it wrapped onto.
#[test]
fn x52_a_prompt_drawn_again_at_each_width_lends_no_row_twice() {
    let prompt = |cols: u16| {
        let right = usize::from(cols) - 3;
        format!("\r\x1b[J> {:>right$}\r\x1b[2C", "#")
    };
    let mut t = term(10, 4, prompt(10).as_bytes());
    for cols in [8, 10, 8, 10, 8, 10] {
        widths(&mut t, &[cols]);
        t.feed(prompt(cols).as_bytes());
    }
    t.feed(b"\r\n1\r\n2\r\n3\r\n4\r\n0123456789\r\n$\x1b[2;1H\x1b[J0123456789\r\n$");
    let start = seen(&t);
    assert_eq!(start.0, ["3", "0123456789", "$", ""]);
    widths(&mut t, &[8, 10]);
    assert_eq!(seen(&t), start);
}

/// Text leaves the screen only when no blank row is left, however wide the
/// pane was in between: a line that came down whole stays (X46).
#[test]
fn x52_a_pane_widened_first_keeps_its_text_while_blank_rows_are_left() {
    let mut t = term(6, 2, b"$ abcdefghijklmnopq");
    widths(&mut t, &[19]);
    assert_eq!(rows(&t), ["$ abcdefghijklmnopq", ""]);
    widths(&mut t, &[12]);
    assert_eq!(rows(&t), ["$ abcdefghij", "klmnopq"]);

    // A shell that goes to the start of its line, clears and draws it again.
    let line = format!("$ {}", "0123456789".repeat(10));
    let mut t = term(20, 3, format!("old\r\n\x1b[H\x1b[2J{line}").as_bytes());
    for cols in [110, 38] {
        widths(&mut t, &[cols]);
        let first = at(&t).0 - to_u16((line.len() - 1) / usize::from(cols)) + 1;
        t.feed(format!("\x1b[{first};1H\x1b[J{line}").as_bytes());
    }
    t.resize(Size::new(38, 6));
    let shown = rows(&t);
    assert_eq!(shown[..3].concat(), line);
    assert_eq!(shown[3..], ["", "", ""]);
}

/// The same after the program freed rows while the pane was narrow, which
/// makes the screen at that width the one to go back to.
#[test]
fn x52_a_pane_widened_after_rows_were_freed_keeps_its_text() {
    let mut t = term(5, 4, b"aaaaa\r\nbbbbbbbbbb\r\n$\n\x1b[A");
    widths(&mut t, &[3]);
    t.feed(b"\x1b[2;1H\x1b[J$");
    widths(&mut t, &[2, 4]);
    assert_eq!(rows(&t), ["bbbb", "bb", "$", ""]);
    widths(&mut t, &[3]);
    assert_eq!(rows(&t), ["bbb", "bbb", "$", ""]);
}

#[test]
fn x52_narrowing_from_the_widest_width_keeps_the_text_while_blank_rows_are_left() {
    let text = |t: &Terminal| rows(t).concat().replace(' ', "");
    let mut rng = Rng(0x0F0F_7777_3333_4445);
    let mut narrowed = 0;
    for case in 0..2000 {
        let (cols, height) = (rng.range(4, 15), rng.range(2, 8));
        let start = text_over_blank_rows(&mut rng, cols, height);
        let mut t = term(to_u16(cols), to_u16(height), start.as_bytes());
        let mut widest = cols;
        for _ in 0..4 {
            let (from, to) = (usize::from(t.size().cols), rng.range(2, 20));
            let before = text(&t);
            widths(&mut t, &[to_u16(to)]);
            // The prompt is the last text, so the rows under it are blank.
            let blank = height - 1 - usize::from(at(&t).0);
            if to < from && from == widest && blank > 0 {
                narrowed += 1;
                assert!(text(&t).ends_with(&before), "case {case}: {from} to {to}");
            }
            widest = widest.max(to);
        }
    }
    assert!(narrowed > 500, "only {narrowed} left a blank row");
}

/// The row that began with text of the wider screen's history went, so all of
/// the rows under it belong on the screen.
#[test]
fn x52_after_the_top_row_scrolled_off_the_next_one_belongs_on_the_screen() {
    let mut t = term(6, 5, b"aaaaaaaa\r\nbbbbb\r\ncccccccc\r\n$");
    widths(&mut t, &[5]);
    t.feed(b"\r\x1b[Jd\r\n$\n\n\x1b[2A");
    assert_eq!(rows(&t), ["ccc", "d", "$", "", ""]);
    widths(&mut t, &[3]);
    assert_eq!(rows(&t), ["ccc", "cc", "d", "$", ""]);
}

/// The top row began with text of the wider screen's history, but no longer
/// does: a program that draws it again ends the line that went on there, and
/// widening can bring the whole line down.
#[test]
fn x52_a_line_that_begins_on_the_top_row_stays_while_blank_rows_are_left() {
    let mut t = term(6, 3, b"aaaaaaaa\r\n$\n\x1b[A");
    widths(&mut t, &[4]);
    assert_eq!(rows(&t), ["aaaa", "$", ""]);
    t.feed(b"\r\x1b[A\x1b[J$ bc");
    widths(&mut t, &[2]);
    assert_eq!(rows(&t), ["$", "bc", ""]);

    let mut t = term(10, 3, b"$ x");
    widths(&mut t, &[7]);
    t.feed(b"\r\n$ abcdefgh\n\n\x1b[2A");
    assert_eq!(rows(&t), ["fgh", "", ""]);
    widths(&mut t, &[8]);
    assert_eq!(rows(&t), ["$ abcdef", "gh", ""]);
    widths(&mut t, &[5]);
    assert_eq!(rows(&t), ["$ abc", "defgh", ""]);
}

#[test]
fn x52_a_line_that_a_taller_pane_brought_down_stays_when_it_narrows() {
    let mut t = term(4, 4, b"aaaaaaaaa\r\n$\n\n\x1b[2A");
    widths(&mut t, &[3]);
    t.resize(Size::new(3, 5));
    assert_eq!(rows(&t), ["aaa", "aaa", "$", "", ""]);
    widths(&mut t, &[2]);
    assert_eq!(rows(&t), ["aa", "aa", "aa", "a", "$"]);
}

/// The pane is then like one that was never wider: widening keeps its blank
/// row, as in tmux.
#[test]
fn x52_ed_3_while_narrow_makes_the_screen_all_that_is_left() {
    let mut t = term(7, 3, b"$");
    widths(&mut t, &[3]);
    t.feed(b"\x1b[3J\r\ncccccc\r\n$\n\x1b[A");
    assert_eq!(rows(&t), ["ccc", "$", ""]);
    widths(&mut t, &[5]);
    assert_eq!(rows(&t), ["c", "$", ""]);
}

#[test]
fn x52_the_blank_rows_come_back_behind_the_alternate_screen_and_under_a_view_in_history() {
    let mut t = issue_415("\x1b[2;3H");
    let start = seen(&t);
    t.feed(b"\x1b[?1049h");
    widths(&mut t, &[8, 10]);
    t.feed(b"\x1b[?1049l");
    assert_eq!(seen(&t), start);
    t.scroll(2);
    let start = seen(&t);
    assert_eq!(start.2, (2, 4));
    widths(&mut t, &[8, 10]);
    assert_eq!(seen(&t), start);
}

#[test]
fn x52_the_blank_rows_come_back_at_any_history_limit() {
    for history in [0, 1, 4] {
        let mut t = Terminal::new(Size::new(10, 4), Config { history });
        t.feed(b"1\r\n2\r\n3\r\n4\r\n0123456789\r\n$ \r\n\n\x1b[2;3H");
        let start = seen(&t);
        assert_eq!(start.2, (0, history));
        widths(&mut t, &[8, 9, 5, 10]);
        assert_eq!(seen(&t), start, "{history} lines");
    }
}

/// Rows added while the pane is narrow leave what they leave when it is wide.
#[test]
fn x52_more_rows_while_narrow_change_nothing_else() {
    let grown = |sizes: &[(u16, u16)]| {
        let mut t = issue_415("\x1b[2;3H");
        for &(cols, rows) in sizes {
            t.resize(Size::new(cols, rows));
        }
        seen(&t)
    };
    let wide = grown(&[(10, 8)]);
    assert_eq!(wide.0[..5], ["h3", "h4", "0123456789", "$", ""]);
    assert_eq!(grown(&[(8, 6), (8, 8), (10, 8)]), wide);
    assert_eq!(grown(&[(8, 6), (10, 8)]), wide);

    // The line that the added row brings down is on the screen from then on.
    let mut t = term(5, 3, b"aaaaaa\r\nbbbbb\r\n$\n\x1b[A");
    for (cols, rows) in [(2, 3), (2, 4), (5, 4)] {
        t.resize(Size::new(cols, rows));
    }
    assert_eq!(rows(&t), ["a", "bbbbb", "$", ""]);
}

#[test]
fn x52_lines_cleared_while_narrow_stay_in_history() {
    let mut t = issue_415("\x1b[2;3H");
    widths(&mut t, &[8]);
    t.feed(b"\x1b[H\x1b[2J0123456789\r\n$");
    let history = t.scroll_position();
    widths(&mut t, &[10]);
    assert_eq!(rows(&t), ["0123456789", "$", "", "", "", ""]);
    assert!(
        t.scroll_position().1 < history.1,
        "the cleared line rejoined"
    );
}
