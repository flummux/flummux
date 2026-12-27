//! One pane's emulator and the frames a client of its size is sent.

use flummux_protocol::{Cell, Cursor, FrameUpdate, Size};

use crate::render::{Grid, Look, View, compose, diff};
use crate::screen::{Screen, new_screen};
use crate::settings::ServerConfig;

/// One pane's terminal emulator with no PTY, session or client around it, and
/// the frames a client exactly its size would be sent.
///
/// Test support: it exists so that tests outside the server, the paint round
/// trip and the end-to-end tests in the `flummux` crate, can drive the
/// emulator and the frame composition the server uses. The server never makes
/// one, and it reaches no server state.
pub struct LonePane {
    screen: Box<dyn Screen>,
    sent: Option<Grid>,
    look: Look,
}

impl LonePane {
    /// A blank pane of `size` that keeps `history` lines of scrollback.
    #[must_use]
    pub fn new(size: Size, history: usize) -> Self {
        Self {
            screen: new_screen(size, history),
            sent: None,
            look: ServerConfig::defaults(None).look,
        }
    }

    /// Feeds program output to the emulator and returns the bytes it wants
    /// written back to the program.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.screen.feed(bytes)
    }

    /// Resizes the emulator. A change of size makes the next frame a full one.
    pub fn resize(&mut self, size: Size) {
        self.screen.resize(size);
        if self.sent.as_ref().is_some_and(|g| g.size != size) {
            self.sent = None;
        }
    }

    /// Composes the screen as the only pane of a window of its size and
    /// returns what changed since the last frame returned: everything the
    /// first time and after a size change.
    pub fn frame(&mut self) -> FrameUpdate {
        let grid = compose(
            self.screen.size(),
            &View::single(self.screen.snapshot()),
            &self.look,
        );
        let update = diff(self.sent.as_ref(), &grid);
        self.sent = Some(grid);
        update
    }

    /// The emulator's size.
    #[must_use]
    pub fn size(&self) -> Size {
        self.screen.size()
    }

    /// The emulator's cells, row-major; `len == size.area()`.
    #[must_use]
    pub fn cells(&self) -> Vec<Cell> {
        self.screen.snapshot().cells
    }

    /// The emulator's cursor.
    #[must_use]
    pub fn cursor(&self) -> Cursor {
        self.screen.snapshot().cursor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_full_first_and_after_a_size_change_and_deltas_between() {
        let mut pane = LonePane::new(Size::new(4, 2), 0);
        let first = pane.frame();
        assert!(first.full);
        assert_eq!(first.runs.len(), 2);
        pane.feed(b"ab");
        let delta = pane.frame();
        assert!(!delta.full);
        assert_eq!(delta.runs.len(), 1);
        assert_eq!((delta.runs[0].row, delta.runs[0].col), (0, 0));
        assert_eq!(
            delta.runs[0].cells.iter().map(|c| c.ch).collect::<String>(),
            "ab"
        );
        assert_eq!((delta.cursor.row, delta.cursor.col), (0, 2));
        pane.resize(Size::new(3, 2));
        let resized = pane.frame();
        assert!(resized.full);
        assert_eq!(resized.size, Size::new(3, 2));
        pane.resize(Size::new(3, 2));
        let same = pane.frame();
        assert!(!same.full);
        assert_eq!(same.runs.len(), 0);
    }

    #[test]
    fn cells_and_cursor_are_the_emulators() {
        let mut pane = LonePane::new(Size::new(10, 1), 0);
        pane.feed(b"a\tb");
        let cells = pane.cells();
        assert_eq!(cells.len(), 10);
        assert_eq!((cells[1].ch, cells[8].ch), ('\t', 'b'));
        assert_eq!((pane.cursor().row, pane.cursor().col), (0, 9));
        assert_eq!(pane.size(), Size::new(10, 1));
    }
}
