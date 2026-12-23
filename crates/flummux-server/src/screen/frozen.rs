//! What copy mode reads: a frozen copy of a pane's lines.

use flummux_protocol::Cell;
#[cfg(test)]
use flummux_protocol::Size;
use flummux_term::Scrollback;

/// A frozen copy of a pane's lines, numbered from the oldest line of
/// history: the history (none on the alternate screen) and then the screen,
/// as they stood when it was taken. Later output does not change it.
#[derive(Debug, Clone)]
pub(crate) struct FrozenLines(Scrollback);

impl FrozenLines {
    /// Wraps a terminal's copy.
    pub(super) fn new(scrollback: Scrollback) -> FrozenLines {
        FrozenLines(scrollback)
    }

    /// Lines in the copy: history and screen.
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Lines of history at the front of the copy.
    #[cfg(test)]
    pub(crate) fn history(&self) -> usize {
        self.0.history()
    }

    /// The width of the screen when the copy was taken.
    pub(crate) fn cols(&self) -> u16 {
        self.0.cols()
    }

    /// The cells of line `line`, none past the end. A line may be shorter
    /// than [`FrozenLines::cols`]: the cells it leaves out are blanks, and a
    /// last cell of padding before a wide character on the next line is
    /// left out. In a copy of a one-column screen a wide character is a
    /// `Wide` cell with no spacer after it (X2).
    pub(crate) fn cells(&self, line: usize) -> &[Cell] {
        self.0.cells(line)
    }

    /// Whether line `line` continues on the next; false past the end.
    pub(crate) fn wraps(&self, line: usize) -> bool {
        self.0.wraps(line)
    }

    /// The pane's cursor when the copy was taken, as (line, column).
    pub(crate) fn cursor(&self) -> (usize, u16) {
        self.0.cursor()
    }
}

/// The lines of a `size` screen keeping `history` lines, fed `output`.
#[cfg(test)]
pub(crate) fn frozen_lines(size: Size, history: usize, output: &[u8]) -> FrozenLines {
    let mut screen = super::new_screen(size, history);
    screen.feed(output);
    screen.freeze()
}

#[cfg(test)]
mod tests {
    use flummux_protocol::Size;

    use super::frozen_lines;

    #[test]
    fn freeze_gives_the_screens_lines() {
        let lines = frozen_lines(Size { cols: 8, rows: 2 }, 50, b"x\r\ny\r\nz");
        assert_eq!((lines.len(), lines.history(), lines.cols()), (3, 1, 8));
        assert_eq!(lines.cells(2)[0].ch, 'z');
        assert_eq!(lines.cursor(), (2, 1));
    }
}
