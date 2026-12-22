//! Folds a newer server frame into one the terminal has not been given yet.
//!
//! Server frames are diffs against the previous frame the server sent, so a
//! skipped frame cannot simply be dropped: the cells only it changed would
//! never be drawn. Folding keeps them. The server sends both halves of a wide
//! character whenever either changes, so the latest values of a pair are
//! always both present after a fold and no run starts on a spacer; `queue_run`
//! in `paint.rs` relies on that.

use flummux_protocol::{Cell, CellRun, FrameUpdate, Size};

/// Folds `newer` into `pending` so that painting `pending` once leaves the
/// terminal as painting the old `pending` and then `newer` would.
///
/// A full `newer` replaces `pending`. A non-full `newer` of a different size
/// breaks the server's contract (a size change always comes full); it replaces
/// `pending` too but keeps its clear. Otherwise the runs that hold cells are
/// appended and, once they hold more than two screens of cells, compacted to
/// the latest value of each cell inside the screen, which is at most one
/// screen: a compaction is paid for by a screen of new cells, not by every
/// small frame folded into a full one. The screen is the claimed size clamped
/// as the server clamps it, so a frame the server should not have sent cannot
/// make this panic or grow without bound.
pub(crate) fn fold(pending: &mut FrameUpdate, newer: FrameUpdate) {
    if newer.full {
        *pending = newer;
        return;
    }
    if newer.size != pending.size {
        let full = pending.full;
        *pending = newer;
        pending.full = full;
        return;
    }
    pending
        .runs
        .extend(newer.runs.into_iter().filter(|run| !run.cells.is_empty()));
    pending.cursor = newer.cursor;
    pending.modes = newer.modes;
    let screen = Size::new(pending.size.cols, pending.size.rows);
    let held: usize = pending.runs.iter().map(|run| run.cells.len()).sum();
    if held > 2 * screen.area() {
        pending.runs = compact(std::mem::take(&mut pending.runs), screen);
    }
}

/// The runs overlaid in order onto `screen`, one run per maximal span of
/// written cells in a row, in row-major order. Cells outside `screen` are
/// dropped.
fn compact(runs: Vec<CellRun>, screen: Size) -> Vec<CellRun> {
    let cols = usize::from(screen.cols);
    let rows = usize::from(screen.rows);
    let mut grid: Vec<Option<Cell>> = vec![None; screen.area()];
    for run in runs {
        let row = usize::from(run.row);
        if row >= rows {
            continue;
        }
        let col = usize::from(run.col);
        for (offset, cell) in run.cells.into_iter().enumerate() {
            let col = col + offset;
            if col >= cols {
                break;
            }
            grid[row * cols + col] = Some(cell);
        }
    }
    let mut out = Vec::new();
    for (row, line) in grid.chunks_mut(cols).enumerate() {
        let mut col = 0;
        while col < cols {
            if line[col].is_none() {
                col += 1;
                continue;
            }
            let start = col;
            let mut cells = Vec::new();
            while let Some(cell) = line.get_mut(col).and_then(Option::take) {
                cells.push(cell);
                col += 1;
            }
            out.push(CellRun {
                row: u16::try_from(row).unwrap_or(u16::MAX),
                col: u16::try_from(start).unwrap_or(u16::MAX),
                cells,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use flummux_protocol::{CellWidth, Cursor, CursorStyle, MAX_COLS, MAX_ROWS, TermModes};
    use std::collections::BTreeMap;

    fn cell(ch: char) -> Cell {
        Cell {
            ch,
            ..Cell::blank()
        }
    }

    fn text(s: &str) -> Vec<Cell> {
        s.chars().map(cell).collect()
    }

    fn run(row: u16, col: u16, cells: Vec<Cell>) -> CellRun {
        CellRun { row, col, cells }
    }

    fn cursor(row: u16, col: u16) -> Cursor {
        Cursor {
            row,
            col,
            visible: true,
            style: CursorStyle::default(),
        }
    }

    fn frame(size: Size, full: bool, runs: Vec<CellRun>) -> FrameUpdate {
        FrameUpdate {
            size,
            full,
            runs,
            cursor: cursor(0, 0),
            modes: TermModes::default(),
        }
    }

    fn final_cells(frame: &FrameUpdate) -> BTreeMap<(u16, u16), Cell> {
        let mut cells = BTreeMap::new();
        for run in &frame.runs {
            for (offset, cell) in run.cells.iter().enumerate() {
                let col = run.col + u16::try_from(offset).unwrap();
                cells.insert((run.row, col), cell.clone());
            }
        }
        cells
    }

    fn cell_at(frame: &FrameUpdate, col: u16, row: u16) -> Cell {
        final_cells(frame)[&(row, col)].clone()
    }

    fn text_of(cells: &BTreeMap<(u16, u16), Cell>, row: u16) -> String {
        cells
            .iter()
            .filter(|((r, _), _)| *r == row)
            .map(|(_, c)| c.ch)
            .collect()
    }

    /// A delta on a 4x2 screen that writes `abcd` across the top row.
    fn abcd_on_a_small_screen() -> FrameUpdate {
        frame(Size::new(4, 2), false, vec![run(0, 0, text("abcd"))])
    }

    fn cell_count(frame: &FrameUpdate) -> usize {
        frame.runs.iter().map(|r| r.cells.len()).sum()
    }

    #[test]
    fn a_full_frame_replaces_the_pending_one() {
        let mut pending = frame(Size::new(80, 24), false, vec![run(0, 0, text("ab"))]);
        let newer = frame(Size::new(100, 40), true, vec![run(1, 1, text("z"))]);
        fold(&mut pending, newer.clone());
        assert_eq!(pending, newer);
    }

    #[test]
    fn a_delta_is_painted_over_the_pending_one() {
        let size = Size::new(80, 24);
        let mut pending = frame(size, true, vec![run(0, 0, text("abc"))]);
        pending.cursor = cursor(0, 3);
        let mut newer = frame(
            size,
            false,
            vec![run(0, 1, text("X")), run(2, 0, text("q"))],
        );
        newer.cursor = cursor(2, 1);
        newer.modes.bracketed_paste = true;
        fold(&mut pending, newer);
        assert!(pending.full);
        assert_eq!(text_of(&final_cells(&pending), 0), "aXc");
        assert_eq!(cell_at(&pending, 0, 2).ch, 'q');
        assert_eq!(pending.cursor, cursor(2, 1));
        assert!(pending.modes.bracketed_paste);
    }

    #[test]
    fn folding_stays_within_two_screens_of_cells() {
        let size = Size::new(4, 2);
        let rewrite = |letter: char| {
            frame(
                size,
                false,
                (0..2)
                    .map(|row| run(row, 0, vec![cell(letter); 4]))
                    .collect(),
            )
        };
        let mut pending = rewrite('a');
        let mut last = 'a';
        for i in 1..50u8 {
            last = char::from(b'a' + i % 26);
            fold(&mut pending, rewrite(last));
            assert!(cell_count(&pending) <= 16);
        }
        assert!(final_cells(&pending).values().all(|c| c.ch == last));
    }

    #[test]
    fn a_small_frame_folded_into_a_full_screen_is_not_a_compaction() {
        let size = Size::new(4, 2);
        let screen = (0..2).map(|row| run(row, 0, text("abcd"))).collect();
        let mut pending = frame(size, true, screen);
        for ch in ['x', 'y', 'z'] {
            fold(
                &mut pending,
                frame(size, false, vec![run(1, 1, vec![cell(ch)])]),
            );
        }
        assert_eq!(pending.runs.len(), 5, "{:?}", pending.runs);
        assert_eq!(text_of(&final_cells(&pending), 1), "azcd");
    }

    #[test]
    fn compaction_keeps_a_wide_character_with_its_spacer() {
        let size = Size::new(6, 1);
        let mut pending = frame(size, false, vec![run(0, 0, text("abcdef"))]);
        for ch in ['x', 'y', 'z'] {
            fold(
                &mut pending,
                frame(size, false, vec![run(0, 1, vec![cell(ch)])]),
            );
        }
        let wide = Cell {
            width: CellWidth::Wide,
            ..cell('界')
        };
        let spacer = Cell {
            width: CellWidth::WideSpacer,
            ..cell(' ')
        };
        fold(
            &mut pending,
            frame(size, false, vec![run(0, 2, vec![wide, spacer])]),
        );
        for r in &pending.runs {
            let end = usize::from(r.col) + r.cells.len();
            if usize::from(r.col) <= 3 && end > 3 {
                assert!(r.col <= 2, "{:?}", pending.runs);
            }
        }
        assert!(
            pending
                .runs
                .iter()
                .all(|r| r.cells.first().map(|c| c.width) != Some(CellWidth::WideSpacer))
        );
        assert_eq!(cell_at(&pending, 2, 0).width, CellWidth::Wide);
        assert_eq!(cell_at(&pending, 3, 0).width, CellWidth::WideSpacer);
    }

    #[test]
    fn a_frame_the_server_should_not_have_sent_is_clipped_or_replaces() {
        let mut pending = abcd_on_a_small_screen();
        let size = pending.size;
        let stray = [
            run(9, 0, text("ab")),
            run(0, u16::MAX, text("ab")),
            run(0, 2, text("123456")),
        ];
        for run in stray {
            fold(&mut pending, frame(size, false, vec![run]));
        }
        // One more row takes the cells held past two screens, which compacts.
        fold(&mut pending, abcd_on_a_small_screen());
        assert!(
            pending
                .runs
                .iter()
                .all(|r| r.row < 2 && usize::from(r.col) + r.cells.len() <= 4)
        );

        let mut pending = frame(size, true, vec![run(0, 0, text("abcd"))]);
        let newer = frame(Size::new(6, 3), false, vec![run(2, 5, text("q"))]);
        fold(&mut pending, newer.clone());
        assert_eq!(pending.size, Size { cols: 6, rows: 3 });
        assert_eq!(pending.runs, newer.runs);
        assert!(pending.full);

        let huge = Size {
            cols: u16::MAX,
            rows: u16::MAX,
        };
        let line = || run(0, 0, vec![cell('x'); 2000]);
        let mut pending = frame(huge, false, vec![line()]);
        for _ in 0..100 {
            fold(&mut pending, frame(huge, false, vec![line()]));
        }
        assert!(cell_count(&pending) <= 2 * usize::from(MAX_COLS) * usize::from(MAX_ROWS));
    }

    #[test]
    fn runs_without_cells_are_not_kept() {
        let mut pending = abcd_on_a_small_screen();
        let empty = frame(pending.size, false, vec![run(1, 0, Vec::new()); 100]);
        fold(&mut pending, empty);
        assert_eq!(pending.runs, abcd_on_a_small_screen().runs);
    }
}
