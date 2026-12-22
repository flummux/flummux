//! The client's painting, without the terminal.

use crate::fold::fold;
use crate::paint::Painter;
use flummux_protocol::FrameUpdate;
use std::io::{self, Write};

/// Paints server frames into a writer exactly as an attached client paints
/// them on its terminal, folding frames that arrive before a paint as it does.
///
/// Test support: it exists so that tests outside the client, the paint round
/// trip in the `flummux` crate, can see the bytes a client writes. The client
/// does not use it, and it holds no terminal: it writes only to the writer it
/// is given.
#[derive(Debug, Default)]
pub struct FramePainter {
    painter: Painter,
}

impl FramePainter {
    /// A painter that assumes the terminal has every mode off, as a client
    /// does when it attaches.
    #[must_use]
    pub fn new() -> FramePainter {
        FramePainter::default()
    }

    /// Writes to `out` what the paint thread writes to paint `frame`.
    ///
    /// # Errors
    ///
    /// Returns the error `out` fails with. The painter's mode state has then
    /// advanced past what the receiver applied, so stop painting: reset the
    /// receiver, use a new painter, and make the first frame painted a full
    /// one, since deltas assume screen contents the reset receiver lacks.
    pub fn paint<W: Write>(&mut self, out: &mut W, frame: &FrameUpdate) -> io::Result<()> {
        self.painter.paint(out, frame)
    }

    /// Paints `frames` as the paint thread paints frames that arrive before
    /// it gets to paint: the first is the pending frame, each later one is
    /// folded into it, and the result is painted once. Writes nothing for no
    /// frames.
    ///
    /// # Errors
    ///
    /// Returns the error `out` fails with. The painter's mode state has then
    /// advanced past what the receiver applied, so stop painting: reset the
    /// receiver, use a new painter, and make the first frame painted a full
    /// one, since deltas assume screen contents the reset receiver lacks.
    pub fn paint_folded<W: Write>(
        &mut self,
        out: &mut W,
        frames: impl IntoIterator<Item = FrameUpdate>,
    ) -> io::Result<()> {
        let mut frames = frames.into_iter();
        let Some(mut pending) = frames.next() else {
            return Ok(());
        };
        for newer in frames {
            fold(&mut pending, newer);
        }
        self.painter.paint(out, &pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flummux_protocol::{Cell, CellRun, Cursor, CursorStyle, Size, TermModes};

    fn frames() -> (FrameUpdate, FrameUpdate) {
        let run = |col: u16, text: &str| CellRun {
            row: 0,
            col,
            cells: text
                .chars()
                .map(|ch| Cell {
                    ch,
                    ..Cell::blank()
                })
                .collect(),
        };
        let at = |col: u16, full: bool, runs: Vec<CellRun>| FrameUpdate {
            size: Size::new(4, 1),
            full,
            runs,
            cursor: Cursor {
                row: 0,
                col,
                visible: true,
                style: CursorStyle::default(),
            },
            modes: TermModes::default(),
        };
        (
            at(2, true, vec![run(0, "ab")]),
            at(3, false, vec![run(1, "c")]),
        )
    }

    #[test]
    fn paint_writes_what_the_painter_writes() {
        let (full, _) = frames();
        let mut ours = Vec::new();
        FramePainter::new().paint(&mut ours, &full).unwrap();
        let mut theirs = Vec::new();
        Painter::new().paint(&mut theirs, &full).unwrap();
        assert_eq!(ours, theirs);
    }

    #[test]
    fn folded_frames_paint_as_their_fold() {
        let (full, delta) = frames();
        let mut folded = full.clone();
        fold(&mut folded, delta.clone());
        let mut expected = Vec::new();
        Painter::new().paint(&mut expected, &folded).unwrap();
        let mut actual = Vec::new();
        FramePainter::new()
            .paint_folded(&mut actual, [full, delta])
            .unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn folding_no_frames_writes_nothing() {
        let mut out = Vec::new();
        FramePainter::new().paint_folded(&mut out, []).unwrap();
        assert_eq!(out, Vec::<u8>::new());
    }
}
