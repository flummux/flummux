//! The ripple that moves inward across a highlighted pane's cells.

use flummux_protocol::{Attrs, Cell, CellWidth, Color, Size};

use super::highlight::{PULSE_PERIOD, mix};
use crate::layout::Rect;

/// How a requested highlight ripples across its pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ripple {
    /// Rings in from the pane's edge the wave travels before it stops.
    pub(crate) depth: u16,
    /// Rings tinted at once: the front and the trail fading behind it.
    pub(crate) width: u16,
    /// The colour of the front.
    pub(crate) colour: Color,
}

/// Tints the cells of `pane` in `cells`, a `window`-sized grid, with the
/// ripple `age` ticks after the highlight began.
///
/// A cell's ring is its distance from the pane's nearest edge. A new wave
/// starts each pulse period, its front at ring `age % PULSE_PERIOD`; it stops
/// once the front reaches `depth`. Only `bg` and `attrs` change, and a wide
/// character's spacer takes the tint of its first column.
pub(crate) fn ripple_tint(ripple: Ripple, pane: Rect, age: u64, cells: &mut [Cell], window: Size) {
    let front = age % PULSE_PERIOD;
    if front >= u64::from(ripple.depth) {
        return;
    }
    let width = u64::from(ripple.width.clamp(1, ripple.depth));
    let window_cols = usize::from(window.cols);
    let right = pane.col.saturating_add(pane.cols).min(window.cols);
    let bottom = pane.row.saturating_add(pane.rows).min(window.rows);
    for row in pane.row..bottom {
        let start = usize::from(row) * window_cols;
        let Some(line) = cells.get_mut(start..start + window_cols) else {
            return;
        };
        for col in pane.col..right {
            let owner = if col > pane.col && line[usize::from(col)].width == CellWidth::WideSpacer {
                col - 1
            } else {
                col
            };
            let behind = front.checked_sub(u64::from(ring(pane, owner, row)));
            if let Some(behind) = behind.filter(|&behind| behind < width) {
                tint(
                    &mut line[usize::from(col)],
                    ripple.colour,
                    width - behind,
                    width,
                );
            }
        }
    }
}

/// How many cells `col`, `row` lies in from the nearest edge of `pane`.
fn ring(pane: Rect, col: u16, row: u16) -> u16 {
    let right = u32::from(pane.col) + u32::from(pane.cols) - 1;
    let bottom = u32::from(pane.row) + u32::from(pane.rows) - 1;
    let ring = u32::from(col - pane.col)
        .min(right - u32::from(col))
        .min(u32::from(row - pane.row))
        .min(bottom - u32::from(row));
    u16::try_from(ring).unwrap_or(u16::MAX)
}

/// Tints `cell` `strength` parts in `width` toward `colour`. Without RGB the
/// front, at full strength, takes `colour` and the trail is dimmed.
fn tint(cell: &mut Cell, colour: Color, strength: u64, width: u64) {
    if let Some(mixed) = mix(cell.bg, colour, strength, width) {
        cell.bg = mixed;
    } else if strength == width {
        cell.bg = colour;
    } else {
        cell.attrs = cell.attrs | Attrs::DIM;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORANGE: Color = Color::Rgb(200, 100, 0);
    const BLACK: Color = Color::Rgb(0, 0, 0);
    const SIDE: u16 = 8;
    const WINDOW: Size = Size {
        cols: SIDE,
        rows: SIDE,
    };
    const PANE: Rect = Rect {
        col: 0,
        row: 0,
        cols: SIDE,
        rows: SIDE,
    };

    fn ripple(depth: u16, width: u16, colour: Color) -> Ripple {
        Ripple {
            depth,
            width,
            colour,
        }
    }

    fn filled(window: Size, bg: Color) -> Vec<Cell> {
        let cell = Cell {
            ch: 'x',
            bg,
            ..Cell::blank()
        };
        vec![cell; usize::from(window.cols) * usize::from(window.rows)]
    }

    fn tinted(ripple: Ripple, pane: Rect, age: u64, window: Size, bg: Color) -> Vec<Cell> {
        let mut cells = filled(window, bg);
        ripple_tint(ripple, pane, age, &mut cells, window);
        cells
    }

    fn ring_8x8(col: u16, row: u16) -> u16 {
        col.min(SIDE - 1 - col).min(row).min(SIDE - 1 - row)
    }

    fn at(cells: &[Cell], col: u16, row: u16) -> &Cell {
        &cells[usize::from(row) * usize::from(SIDE) + usize::from(col)]
    }

    fn bg_of_ring(cells: &[Cell], target: u16) -> Color {
        at(cells, target, target).bg
    }

    #[test]
    fn front_ring_moves_one_cell_per_tick() {
        let ripple = ripple(3, 1, ORANGE);
        for age in [0, 1, 2, PULSE_PERIOD, PULSE_PERIOD + 2] {
            let cells = tinted(ripple, PANE, age, WINDOW, BLACK);
            let front = u16::try_from(age % PULSE_PERIOD).expect("a small age");
            for row in 0..SIDE {
                for col in 0..SIDE {
                    let want = if ring_8x8(col, row) == front {
                        ORANGE
                    } else {
                        BLACK
                    };
                    assert_eq!(at(&cells, col, row).bg, want, "age {age} ({col},{row})");
                }
            }
        }
    }

    #[test]
    fn nothing_tinted_past_depth() {
        let ripple = ripple(2, 2, ORANGE);
        let untouched = filled(WINDOW, BLACK);
        for age in 0..PULSE_PERIOD {
            let cells = tinted(ripple, PANE, age, WINDOW, BLACK);
            for row in 0..SIDE {
                for col in (0..SIDE).filter(|&col| ring_8x8(col, row) >= 2) {
                    assert_eq!(at(&cells, col, row).bg, BLACK, "age {age} ({col},{row})");
                }
            }
            if age >= 2 {
                assert_eq!(cells, untouched, "age {age}");
            }
        }
    }

    #[test]
    fn rgb_trail_fades_behind_the_front() {
        let cells = tinted(ripple(4, 2, ORANGE), PANE, 1, WINDOW, BLACK);
        assert_eq!(bg_of_ring(&cells, 1), ORANGE);
        assert_eq!(bg_of_ring(&cells, 0), Color::Rgb(100, 50, 0));
        assert_eq!(bg_of_ring(&cells, 2), BLACK);

        let cells = tinted(ripple(4, 3, ORANGE), PANE, 2, WINDOW, BLACK);
        assert_eq!(bg_of_ring(&cells, 2), ORANGE);
        assert_eq!(bg_of_ring(&cells, 1), Color::Rgb(133, 66, 0));
        assert_eq!(bg_of_ring(&cells, 0), Color::Rgb(66, 33, 0));
        assert!(cells.iter().all(|cell| cell.attrs == Attrs::EMPTY));
    }

    #[test]
    fn indexed_trail_is_dim() {
        let colour = Color::Indexed(3);
        let cells = tinted(ripple(4, 2, colour), PANE, 1, WINDOW, Color::Default);
        let front = at(&cells, 1, 1);
        assert_eq!((front.bg, front.attrs), (colour, Attrs::EMPTY));
        let trail = at(&cells, 0, 0);
        assert_eq!((trail.bg, trail.attrs), (Color::Default, Attrs::DIM));
        let inside = at(&cells, 2, 2);
        assert_eq!((inside.bg, inside.attrs), (Color::Default, Attrs::EMPTY));
    }

    #[test]
    fn a_tiny_pane_ripples_without_overflow() {
        let window = Size { cols: 3, rows: 1 };
        let pane = Rect {
            col: 0,
            row: 0,
            cols: 3,
            rows: 1,
        };
        let ripple = ripple(4, 4, ORANGE);
        let expected = [
            ORANGE,
            Color::Rgb(150, 75, 0),
            Color::Rgb(100, 50, 0),
            Color::Rgb(50, 25, 0),
            BLACK,
        ];
        for (age, want) in (0..).zip(expected) {
            let cells = tinted(ripple, pane, age, window, BLACK);
            assert!(cells.iter().all(|cell| cell.bg == want), "age {age}");
        }
        for age in 0..2 * PULSE_PERIOD {
            tinted(ripple, pane, age, window, BLACK);
        }
    }

    #[test]
    fn a_pane_past_the_window_is_clipped() {
        let ripple = ripple(4, 4, ORANGE);
        let empty = Rect {
            col: 2,
            row: 2,
            cols: 0,
            rows: 0,
        };
        let outside = Rect {
            col: SIDE - 2,
            row: SIDE - 2,
            cols: 6,
            rows: 6,
        };
        let far = Rect {
            col: u16::MAX - 1,
            row: u16::MAX - 1,
            cols: 4,
            rows: 4,
        };
        for age in 0..PULSE_PERIOD {
            assert_eq!(
                tinted(ripple, empty, age, WINDOW, BLACK),
                filled(WINDOW, BLACK)
            );
            assert_eq!(
                tinted(ripple, far, age, WINDOW, BLACK),
                filled(WINDOW, BLACK)
            );
            tinted(ripple, outside, age, WINDOW, BLACK);
        }
        let cells = tinted(ripple, outside, 0, WINDOW, BLACK);
        assert_eq!(at(&cells, SIDE - 2, SIDE - 2).bg, ORANGE);
        assert_eq!(at(&cells, SIDE - 1, SIDE - 1).bg, BLACK);
        assert_eq!(at(&cells, SIDE - 3, SIDE - 1).bg, BLACK);
    }

    #[test]
    fn a_wide_cell_and_its_spacer_share_a_tint() {
        let mut cells = filled(WINDOW, BLACK);
        let index = 2 * usize::from(SIDE) + 1;
        cells[index].width = CellWidth::Wide;
        cells[index + 1].width = CellWidth::WideSpacer;
        let ripple = ripple(3, 1, ORANGE);
        for (age, want) in [(1, ORANGE), (2, BLACK)] {
            let mut frame = cells.clone();
            ripple_tint(ripple, PANE, age, &mut frame, WINDOW);
            assert_eq!(frame[index].bg, want, "age {age}");
            assert_eq!(frame[index + 1].bg, want, "age {age}");
        }
    }

    #[test]
    fn only_bg_and_attrs_change() {
        let original = Cell {
            ch: '界',
            width: CellWidth::Wide,
            fg: Color::Rgb(1, 2, 3),
            bg: BLACK,
            attrs: Attrs::UNDERLINE,
            ..Cell::blank()
        };
        for colour in [ORANGE, Color::Indexed(5)] {
            for age in 0..PULSE_PERIOD {
                let mut cells = vec![original.clone(); usize::from(SIDE) * usize::from(SIDE)];
                ripple_tint(ripple(4, 3, colour), PANE, age, &mut cells, WINDOW);
                for cell in &cells {
                    let restored = Cell {
                        bg: original.bg,
                        attrs: original.attrs,
                        ..cell.clone()
                    };
                    assert_eq!(restored, original, "age {age}");
                    assert!(cell.attrs.contains(Attrs::UNDERLINE));
                }
            }
        }
    }
}
