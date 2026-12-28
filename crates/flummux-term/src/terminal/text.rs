//! The text of a range of lines, for reading a pane without a view.

use std::ops::Range;

use flummux_protocol::{Attrs, Cell, CellWidth, Color, Style};

use super::Terminal;
use crate::grid::Row;

/// The character a cell prints: a control character, such as the tab cell's,
/// is a space.
fn drawn(ch: char) -> char {
    if ch.is_control() { ' ' } else { ch }
}

/// Whether `cell` is a blank in the default style, which a line may end
/// without.
fn is_default_blank(cell: &Cell) -> bool {
    drawn(cell.ch) == ' '
        && cell.zerowidth.is_empty()
        && cell.width == CellWidth::Normal
        && Style::of(cell) == Style::DEFAULT
}

fn push_char(out: &mut String, cell: &Cell) {
    out.push(drawn(cell.ch));
    out.extend(cell.zerowidth.iter());
}

/// A row as text without escapes, its trailing spaces dropped.
fn plain(cells: &[Cell]) -> String {
    let mut out = String::new();
    for cell in cells.iter().filter(|c| c.width != CellWidth::WideSpacer) {
        push_char(&mut out, cell);
    }
    out.truncate(out.trim_end_matches(' ').len());
    out
}

/// Writes `params` as SGR parameters, each after a `;`.
fn push_params(out: &mut String, params: &[u8]) {
    for param in params {
        out.push(';');
        out.push_str(&param.to_string());
    }
}

/// Writes the colour of `layer` (38 or 48) as an SGR parameter.
fn push_color(out: &mut String, layer: u8, color: Color) {
    match color {
        Color::Default => {}
        Color::Indexed(i) => push_params(out, &[layer, 5, i]),
        Color::Rgb(r, g, b) => push_params(out, &[layer, 2, r, g, b]),
    }
}

/// One SGR that starts from a reset and sets all of `style`.
fn push_style(out: &mut String, style: Style) {
    out.push_str("\x1b[0");
    for (flag, code) in Attrs::SGR {
        if style.attrs.contains(flag) {
            push_params(out, &[code]);
        }
    }
    push_color(out, 38, style.fg);
    push_color(out, 48, style.bg);
    out.push('m');
}

/// A row as text with the SGR sequences for its styles, ending in the default
/// style and without its trailing default blanks.
fn styled(cells: &[Cell]) -> String {
    let end = cells
        .iter()
        .rposition(|cell| !is_default_blank(cell))
        .map_or(0, |last| last + 1);
    let mut out = String::new();
    let mut current = Style::DEFAULT;
    for cell in cells[..end]
        .iter()
        .filter(|c| c.width != CellWidth::WideSpacer)
    {
        let style = Style::of(cell);
        if style != current {
            push_style(&mut out, style);
            current = style;
        }
        push_char(&mut out, cell);
    }
    if current != Style::DEFAULT {
        out.push_str("\x1b[0m");
    }
    out
}

impl Terminal {
    /// The text of `lines`, one `String` per line without a line ending.
    ///
    /// Lines are numbered from the oldest line of history kept. On the
    /// primary screen lines `0..h` are history, `h` being the second number
    /// of [`Terminal::scroll_position`], and the screen's rows follow. The
    /// alternate screen has no history, so its rows are lines `0..rows`.
    /// Lines past the last are not yielded.
    ///
    /// It reads the live screen and history, whatever the view shows: a view
    /// scrolled back, or frozen by a synchronized update, does not change it.
    /// It is lazy: each line is made when the iterator is advanced, so a
    /// caller can stop at a bound.
    ///
    /// A wide character is written once, as itself in a screen of one column
    /// too (X2), marks follow their character and a control character in a
    /// cell, the tab's, is a space.
    /// Wrapped rows are separate lines. Without `escapes` a line's trailing
    /// spaces are dropped. With `escapes`, cells after the last that is not a
    /// default blank are dropped, and each change of style is written as one
    /// SGR sequence that resets, then sets the whole style: `ESC [ 0`, `;N`
    /// for each attribute in [`Attrs::SGR`], the foreground, the background,
    /// `m`. A line that ends in a style other than the default ends with
    /// `ESC [ 0 m`, so every line stands alone.
    pub fn lines_text(
        &self,
        lines: Range<usize>,
        escapes: bool,
    ) -> impl Iterator<Item = String> + '_ {
        let past_history = self.scroll_position().1;
        let total = past_history + usize::from(self.emu.grid.rows());
        let lines = lines.start.min(total)..lines.end.min(total);
        lines
            .map_while(move |line| self.line(line, past_history))
            .map(move |row| {
                if escapes {
                    styled(&row.cells)
                } else {
                    plain(&row.cells)
                }
            })
    }

    /// Line `line`, given `history` lines of history above the screen.
    fn line(&self, line: usize, history: usize) -> Option<&Row> {
        match line.checked_sub(history) {
            None => self.emu.history.rows().get(line).map(|row| &**row),
            Some(row) => u16::try_from(row).ok().and_then(|r| self.emu.grid.row(r)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::term;

    fn lines(t: &Terminal, escapes: bool) -> Vec<String> {
        t.lines_text(0..usize::MAX, escapes).collect()
    }

    #[test]
    fn plain_lines_drop_trailing_spaces() {
        let t = term(6, 2, b"ab  \r\ncd");
        assert_eq!(lines(&t, false), ["ab", "cd"]);
    }

    #[test]
    fn a_wide_character_is_written_once_and_marks_follow_their_character() {
        let t = term(6, 1, "中e\u{301}x".as_bytes());
        assert_eq!(lines(&t, false), ["中e\u{301}x"]);
        let t = term(6, 1, "👨\u{200d}👩x".as_bytes());
        assert_eq!(lines(&t, false), ["👨\u{200d}👩x"]);
    }

    #[test]
    fn a_wrapped_line_is_two_lines() {
        let t = term(4, 2, b"abcdef");
        assert_eq!(lines(&t, false), ["abcd", "ef"]);
    }

    #[test]
    fn a_tab_cell_is_a_space() {
        let t = term(10, 1, b"a\tb");
        assert_eq!(lines(&t, false), ["a       b"]);
    }

    #[test]
    fn history_comes_first_then_the_screen() {
        let t = term(4, 2, b"h1\r\nh2\r\ns1\r\ns2");
        assert_eq!(t.scroll_position().1, 2);
        assert_eq!(lines(&t, false), ["h1", "h2", "s1", "s2"]);
        let tail: Vec<String> = t.lines_text(1..3, false).collect();
        assert_eq!(tail, ["h2", "s1"]);
        assert_eq!(t.lines_text(9..12, false).count(), 0);
    }

    #[test]
    fn the_view_does_not_change_what_is_read() {
        let mut t = term(4, 2, b"h1\r\nh2\r\ns1\r\ns2");
        let live = lines(&t, false);
        t.scroll(2);
        assert_eq!(lines(&t, false), live);
    }

    #[test]
    fn the_alternate_screen_has_no_history() {
        let t = term(4, 2, b"h1\r\nh2\r\ns1\r\ns2\x1b[?1049h\x1b[Halt");
        assert_eq!(lines(&t, false), ["alt", ""]);
    }

    #[test]
    fn every_attribute_and_colour_has_its_sgr() {
        let cases: [(&[u8], &str); 12] = [
            (b"\x1b[1mx", "\x1b[0;1mx\x1b[0m"),
            (b"\x1b[2mx", "\x1b[0;2mx\x1b[0m"),
            (b"\x1b[3mx", "\x1b[0;3mx\x1b[0m"),
            (b"\x1b[4mx", "\x1b[0;4mx\x1b[0m"),
            (b"\x1b[5mx", "\x1b[0;5mx\x1b[0m"),
            (b"\x1b[7mx", "\x1b[0;7mx\x1b[0m"),
            (b"\x1b[8mx", "\x1b[0;8mx\x1b[0m"),
            (b"\x1b[9mx", "\x1b[0;9mx\x1b[0m"),
            (b"\x1b[31mx", "\x1b[0;38;5;1mx\x1b[0m"),
            (b"\x1b[48;5;200mx", "\x1b[0;48;5;200mx\x1b[0m"),
            (
                b"\x1b[38;2;1;2;3;48;2;4;5;6mx",
                "\x1b[0;38;2;1;2;3;48;2;4;5;6mx\x1b[0m",
            ),
            (b"\x1b[1;4;31mx\x1b[0my", "\x1b[0;1;4;38;5;1mx\x1b[0my"),
        ];
        for (bytes, expected) in cases {
            let t = term(10, 1, bytes);
            assert_eq!(lines(&t, true), [expected], "{bytes:?}");
        }
    }

    #[test]
    fn with_escapes_a_wide_character_is_written_once() {
        let t = term(6, 1, "\x1b[31m中x".as_bytes());
        assert_eq!(lines(&t, true), ["\x1b[0;38;5;1m中x\x1b[0m"]);
    }

    #[test]
    fn with_escapes_combining_marks_follow_their_character() {
        let t = term(6, 1, "\x1b[1me\u{301}\u{323}x".as_bytes());
        assert_eq!(lines(&t, true), ["\x1b[0;1me\u{301}\u{323}x\x1b[0m"]);
    }

    #[test]
    fn with_escapes_a_tab_cell_is_a_space() {
        let t = term(10, 1, b"a\x1b[41m\tb");
        assert_eq!(lines(&t, true), ["a       \x1b[0;48;5;1mb\x1b[0m"]);
        let plain = term(10, 1, b"a\tb");
        assert_eq!(lines(&plain, true), ["a       b"]);
    }

    #[test]
    fn with_escapes_a_coloured_blank_is_kept_and_a_plain_one_is_not() {
        let t = term(10, 1, b"a\x1b[41m  \x1b[0m  ");
        assert_eq!(lines(&t, true), ["a\x1b[0;48;5;1m  \x1b[0m"]);
        assert_eq!(lines(&t, false), ["a"]);
    }
}
