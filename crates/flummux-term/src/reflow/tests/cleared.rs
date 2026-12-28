//! X39: lines cleared off the screen by ED 2, a reset or ED 0 from the top
//! left, and the lines above them, stay in history when the pane grows, where
//! alacritty brings them back above the prompt. Lines that scrolled off after
//! the clear still come back.

use crate::testing::{at, rows};
use crate::{Config, Size, Terminal};

/// Three terminals of `sizes[0]`, columns by rows, keeping `history` lines and
/// fed `before`, a clear that leaves the cursor at the top left, and `after`,
/// then given each of the other `sizes` in turn: one cleared by ED 2, one by a
/// reset and one by ED 0 from the top left.
fn cleared(sizes: &[(u16, u16)], history: usize, before: &str, after: &str) -> Vec<Terminal> {
    let clears = ["\x1b[2J\x1b[H", "\x1bc", "\x1b[H\x1b[J"];
    let one = |clear| {
        let mut sizes = sizes.iter().map(|&(cols, rows)| Size::new(cols, rows));
        let first = sizes.next().expect("a size to start from");
        let mut t = Terminal::new(first, Config { history });
        t.feed(format!("{before}{clear}{after}").as_bytes());
        sizes.for_each(|size| t.resize(size));
        t
    };
    clears.into_iter().map(one).collect()
}

/// Asserts that `t` shows `expected` with the cursor at `cursor`, its view on
/// the live screen under `history` lines.
fn assert_shows(t: &Terminal, expected: &[&str], cursor: (u16, u16), history: usize) {
    assert_eq!(rows(t), expected);
    assert_eq!(at(t), cursor);
    assert_eq!(t.scroll_position(), (0, history));
}

#[test]
fn x39_more_rows_leave_cleared_lines_in_history() {
    for t in cleared(&[(10, 3), (10, 6)], 100, "a\r\nb\r\nc\r\nd", "$ ") {
        assert_shows(&t, &["$", "", "", "", "", ""], (0, 2), 4);
    }
}

#[test]
fn x39_more_rows_bring_back_only_the_lines_that_scrolled_off_after_the_clear() {
    for t in cleared(&[(10, 3), (10, 7)], 100, "a\r\nb", "c\r\nd\r\ne\r\nf") {
        assert_shows(&t, &["c", "d", "e", "f", "", "", ""], (3, 1), 2);
    }
}

#[test]
fn x39_fewer_rows_and_back_return_the_lines_since_the_clear() {
    for t in cleared(&[(10, 3), (10, 1), (10, 5)], 100, "a\r\nb", "c\r\nd\r\ne") {
        assert_shows(&t, &["c", "d", "e", "", ""], (2, 1), 2);
    }
}

#[test]
fn x39_widening_leaves_cleared_lines_in_history() {
    for t in cleared(&[(10, 3), (30, 3)], 100, "h1\r\nh2", "aaaaaaaaaabbbbbbbbbb") {
        assert_shows(&t, &["aaaaaaaaaabbbbbbbbbb", "", ""], (0, 20), 2);
    }
}

#[test]
fn x39_widening_above_blank_rows_leaves_cleared_lines_in_history() {
    for t in cleared(
        &[(10, 3), (15, 3)],
        100,
        "h1\r\nh2",
        "aaaaaaaaaabbbbbbbbbb\x1b[2;4H",
    ) {
        assert_shows(&t, &["aaaaaaaaaabbbbb", "bbbbb", ""], (0, 13), 2);
    }
}

#[test]
fn x39_cleared_lines_stay_when_the_width_splits_them() {
    for t in cleared(&[(8, 3), (4, 3), (4, 5)], 100, "abcdefgh\r\nij", "$") {
        assert_shows(&t, &["$", "", "", "", ""], (0, 1), 3);
    }
}

#[test]
fn x39_cleared_lines_stay_when_the_width_rejoins_them() {
    for t in cleared(&[(8, 3), (4, 3), (8, 7)], 100, "abcdefgh\r\nij", "$") {
        assert_shows(&t, &["$", "", "", "", "", "", ""], (0, 1), 2);
    }
}

#[test]
fn x39_cleared_lines_that_output_pushes_past_the_limit_no_longer_count() {
    for t in cleared(&[(10, 3), (10, 7)], 3, "a\r\nb", "c\r\nd\r\ne\r\nf\r\ng") {
        assert_shows(&t, &["c", "d", "e", "f", "g", "", ""], (4, 1), 1);
    }
}

#[test]
fn x39_cleared_lines_that_narrowing_pushes_past_the_limit_no_longer_count() {
    for t in cleared(
        &[(6, 2), (3, 2), (3, 5)],
        3,
        "aaaaaa\r\nbbbbbb",
        "c\r\nd\r\ne",
    ) {
        assert_shows(&t, &["c", "d", "e", "", ""], (2, 1), 2);
    }
}

#[test]
fn x39_a_view_scrolled_back_keeps_its_top_line_as_the_pane_grows() {
    for mut t in cleared(&[(10, 3)], 100, "a\r\nb\r\nc\r\nd\r\ne\r\nf", "$") {
        t.scroll(4);
        t.resize(Size::new(10, 6));
        assert_eq!(rows(&t), ["c", "d", "e", "f", "$", ""]);
        assert_eq!(t.scroll_position(), (4, 6));
    }
}

#[test]
fn x39_cleared_lines_stay_when_the_pane_grows_under_the_alternate_screen() {
    for mut t in cleared(&[(10, 3), (12, 6)], 100, "a\r\nb", "$\x1b[?1049h") {
        t.feed(b"\x1b[?1049l");
        assert_shows(&t, &["$", "", "", "", "", ""], (0, 1), 2);
    }
}

#[test]
fn x39_a_clear_of_the_alternate_screen_lets_the_primary_lines_come_back() {
    for clear in ["\x1b[2J", "\x1b[H\x1b[J"] {
        let mut t = Terminal::new(Size::new(10, 3), Config { history: 100 });
        t.feed(format!("a\r\nb\r\nc\r\nd\x1b[?1049h{clear}\x1b[?1049l").as_bytes());
        t.resize(Size::new(10, 4));
        assert_shows(&t, &["a", "b", "c", "d"], (3, 1), 0);
    }
}

#[test]
fn x39_a_clear_of_a_blank_screen_keeps_the_lines_above_it_in_history() {
    for t in cleared(&[(10, 3), (10, 6)], 100, "a\r\nb\r\nc\r\nd\x1b[1J", "$") {
        assert_shows(&t, &["$", "", "", "", "", ""], (0, 1), 1);
    }
}

#[test]
fn x39_lines_scrolled_off_after_ed_3_come_back() {
    for t in cleared(
        &[(10, 3), (10, 5)],
        100,
        "a\r\nb",
        "\x1b[3Jc\r\nd\r\ne\r\nf",
    ) {
        assert_shows(&t, &["c", "d", "e", "f", ""], (3, 1), 0);
    }
}

#[test]
fn x46_narrowing_takes_blank_rows_and_leaves_cleared_lines_in_history() {
    let sizes = [(10, 4), (5, 4), (5, 6)];
    for t in cleared(&sizes, 100, "old", "0123456789\r\n$") {
        assert_shows(&t, &["01234", "56789", "$", "", "", ""], (2, 1), 1);
    }
}
