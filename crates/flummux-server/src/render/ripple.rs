//! The ripple that moves from a highlighted pane's edge, inward across its
//! cells and outward across its neighbours', as `highlight-ripple-direction`
//! sets (inward by default).

use flummux_config::RippleDirection;
use flummux_protocol::{Attrs, Cell, CellWidth, Color, Size};

use super::highlight::{PULSE_PERIOD, mix};
use crate::layout::Rect;

/// The most rings a ripple can cross: a new wave starts each pulse period, so
/// its front never passes ring `PULSE_PERIOD - 1`.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the assert proves the period fits a u16, and `try_from` is not const"
)]
pub(crate) const MAX_RIPPLE_DEPTH: u16 = {
    assert!(
        PULSE_PERIOD <= u16::MAX as u64,
        "a pulse period of rings fits a u16"
    );
    PULSE_PERIOD as u16
};

/// How a requested highlight ripples from its pane's edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ripple {
    /// Rings from the pane's edge the wave travels before it stops.
    pub(crate) depth: u16,
    /// Rings tinted at once: the front and the trail fading behind it.
    pub(crate) width: u16,
    /// The colour of the front.
    pub(crate) colour: Color,
    /// Which way the wave moves from the pane's edge.
    pub(crate) direction: RippleDirection,
}

impl Ripple {
    /// Whether the wave moves in across the pane's own cells.
    pub(crate) fn inward(self) -> bool {
        matches!(self.direction, RippleDirection::In | RippleDirection::Both)
    }

    /// Whether the wave moves out across the cells around the pane.
    pub(crate) fn outward(self) -> bool {
        matches!(self.direction, RippleDirection::Out | RippleDirection::Both)
    }
}

/// Tints the cells of `pane` in `cells`, a `window`-sized grid, with the
/// ripple `age` ticks after the highlight began.
///
/// A cell's ring is its distance from the pane's nearest edge. A new wave
/// starts each pulse period, its front at ring `age % PULSE_PERIOD`; it stops
/// once the front reaches `depth`. Only the background a cell shows (its `fg`
/// when it is reversed) and `attrs` change, and a wide character's spacer
/// takes the tint of its first column.
pub(crate) fn ripple_tint(ripple: Ripple, pane: Rect, age: u64, cells: &mut [Cell], window: Size) {
    tint_rings(ripple, pane, age, cells, window, |col, row| {
        Some(ring(pane, col, row))
    });
}

/// Tints the cells around `pane` in `cells`, a `window`-sized grid, with the
/// ripple `age` ticks after the highlight began, as [`ripple_tint`] does
/// inside it.
///
/// Ring 0 is the cells just outside the pane's border, one cell beyond
/// the pane grown by one; the pane and its border are never tinted.
pub(crate) fn ripple_tint_outward(
    ripple: Ripple,
    pane: Rect,
    age: u64,
    cells: &mut [Cell],
    window: Size,
) {
    // One ring past the last that is tinted, so that a wide character's
    // spacer there still takes the tint of its first column.
    let region = pane.grown(ripple.depth.saturating_add(2));
    let border = pane.grown(1);
    tint_rings(ripple, region, age, cells, window, |col, row| {
        ring_outward(border, col, row)
    });
}

/// Tints the cells of `region` in `cells`, a `window`-sized grid, whose
/// `ring` the ripple's wave covers `age` ticks after the highlight began.
/// A cell whose `ring` is `None` is left alone, and a wide character's
/// spacer takes the ring of its first column.
fn tint_rings(
    ripple: Ripple,
    region: Rect,
    age: u64,
    cells: &mut [Cell],
    window: Size,
    ring: impl Fn(u16, u16) -> Option<u16>,
) {
    let front = age % PULSE_PERIOD;
    if front >= u64::from(ripple.depth) {
        return;
    }
    let width = u64::from(ripple.width.clamp(1, ripple.depth));
    let window_cols = usize::from(window.cols);
    let right = region.col.saturating_add(region.cols).min(window.cols);
    let bottom = region.row.saturating_add(region.rows).min(window.rows);
    for row in region.row..bottom {
        let start = usize::from(row) * window_cols;
        let Some(line) = cells.get_mut(start..start + window_cols) else {
            return;
        };
        for col in region.col..right {
            let owner = if col > region.col && line[usize::from(col)].width == CellWidth::WideSpacer
            {
                col - 1
            } else {
                col
            };
            let behind = ring(col, row)
                .and_then(|_| ring(owner, row))
                .and_then(|ring| front.checked_sub(u64::from(ring)));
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

/// The outward ring of `col`, `row` around `border`, a pane grown by one:
/// one less than its distance from `border`, in the larger of columns and
/// rows. `None` inside `border`.
fn ring_outward(border: Rect, col: u16, row: u16) -> Option<u16> {
    let gap = |at: u16, start: u16, len: u16| {
        let end = u32::from(start) + u32::from(len);
        if at < start {
            u32::from(start - at)
        } else {
            (u32::from(at) + 1).saturating_sub(end)
        }
    };
    let distance = gap(col, border.col, border.cols).max(gap(row, border.row, border.rows));
    distance
        .checked_sub(1)
        .map(|ring| u16::try_from(ring).unwrap_or(u16::MAX))
}

/// Tints the background `cell` shows, its `fg` when it is reversed,
/// `strength` parts in `width` toward `colour`. Without RGB the front, at
/// full strength, takes `colour` and the trail is dimmed.
fn tint(cell: &mut Cell, colour: Color, strength: u64, width: u64) {
    let shown = if cell.attrs.contains(Attrs::REVERSE) {
        &mut cell.fg
    } else {
        &mut cell.bg
    };
    if let Some(mixed) = mix(*shown, colour, strength, width) {
        *shown = mixed;
    } else if strength == width {
        *shown = colour;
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
            direction: RippleDirection::In,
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

    type Paint = fn(Ripple, Rect, u64, &mut [Cell], Size);

    fn painted(
        paint: Paint,
        ripple: Ripple,
        pane: Rect,
        age: u64,
        window: Size,
        bg: Color,
    ) -> Vec<Cell> {
        let mut cells = filled(window, bg);
        paint(ripple, pane, age, &mut cells, window);
        cells
    }

    fn tinted(ripple: Ripple, pane: Rect, age: u64, window: Size, bg: Color) -> Vec<Cell> {
        painted(ripple_tint, ripple, pane, age, window, bg)
    }

    fn ring_8x8(col: u16, row: u16) -> u16 {
        col.min(SIDE - 1 - col).min(row).min(SIDE - 1 - row)
    }

    fn cell_at(cells: &[Cell], side: u16, col: u16, row: u16) -> &Cell {
        &cells[usize::from(row) * usize::from(side) + usize::from(col)]
    }

    fn at(cells: &[Cell], col: u16, row: u16) -> &Cell {
        cell_at(cells, SIDE, col, row)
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
        assert_trail_fades(
            |ripple, age| tinted(ripple, PANE, age, WINDOW, BLACK),
            bg_of_ring,
        );
    }

    /// Checks the trail behind the front, of two rings and of three, fades
    /// in RGB, with the cells `paint` tints and `bg_of` the colour of a ring.
    fn assert_trail_fades(
        paint: impl Fn(Ripple, u64) -> Vec<Cell>,
        bg_of: impl Fn(&[Cell], u16) -> Color,
    ) {
        let cells = paint(ripple(4, 2, ORANGE), 1);
        assert_eq!(bg_of(&cells, 1), ORANGE);
        assert_eq!(bg_of(&cells, 0), Color::Rgb(100, 50, 0));
        assert_eq!(bg_of(&cells, 2), BLACK);

        let cells = paint(ripple(4, 3, ORANGE), 2);
        assert_eq!(bg_of(&cells, 2), ORANGE);
        assert_eq!(bg_of(&cells, 1), Color::Rgb(133, 66, 0));
        assert_eq!(bg_of(&cells, 0), Color::Rgb(66, 33, 0));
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

    const TEXT: Color = Color::Rgb(1, 2, 3);

    fn reversed(window: Size, shown_bg: Color) -> Vec<Cell> {
        let cell = Cell {
            ch: 'x',
            fg: shown_bg,
            bg: TEXT,
            attrs: Attrs::REVERSE,
            ..Cell::blank()
        };
        vec![cell; usize::from(window.cols) * usize::from(window.rows)]
    }

    #[test]
    fn a_wide_cell_and_its_spacer_share_a_tint() {
        for (mut cells, shown_bg) in [
            (
                filled(WINDOW, BLACK),
                (|cell: &Cell| cell.bg) as fn(&Cell) -> Color,
            ),
            (reversed(WINDOW, BLACK), |cell: &Cell| cell.fg),
        ] {
            let index = 2 * usize::from(SIDE) + 1;
            cells[index].width = CellWidth::Wide;
            cells[index + 1].width = CellWidth::WideSpacer;
            let ripple = ripple(3, 1, ORANGE);
            for (age, want) in [(1, ORANGE), (2, BLACK)] {
                let mut frame = cells.clone();
                ripple_tint(ripple, PANE, age, &mut frame, WINDOW);
                for (cell, original) in frame[index..=index + 1].iter().zip(&cells[index..]) {
                    assert_eq!(shown_bg(cell), want, "age {age}");
                    assert_eq!(cell.attrs, original.attrs, "age {age}");
                }
                if cells[index].attrs.contains(Attrs::REVERSE) {
                    assert!(frame.iter().all(|cell| cell.bg == TEXT), "age {age}");
                }
            }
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

    /// The `fg`, `bg` and `attrs` of rings 0 to 2 of a grid of reversed
    /// cells showing `shown_bg`, one tick into a ripple in `colour`.
    fn reversed_rings(colour: Color, shown_bg: Color) -> Vec<(Color, Color, Attrs)> {
        let mut cells = reversed(WINDOW, shown_bg);
        ripple_tint(ripple(4, 2, colour), PANE, 1, &mut cells, WINDOW);
        assert!(
            cells
                .iter()
                .all(|cell| cell.ch == 'x' && cell.width == CellWidth::Normal)
        );
        (0..3)
            .map(|ring| {
                let cell = at(&cells, ring, ring);
                (cell.fg, cell.bg, cell.attrs)
            })
            .collect()
    }

    #[test]
    fn a_reversed_cell_tints_its_shown_background() {
        let reverse = Attrs::REVERSE;
        assert_eq!(
            reversed_rings(ORANGE, BLACK),
            [
                (Color::Rgb(100, 50, 0), TEXT, reverse),
                (ORANGE, TEXT, reverse),
                (BLACK, TEXT, reverse),
            ]
        );
        let colour = Color::Indexed(3);
        assert_eq!(
            reversed_rings(colour, Color::Default),
            [
                (Color::Default, TEXT, reverse | Attrs::DIM),
                (colour, TEXT, reverse),
                (Color::Default, TEXT, reverse),
            ]
        );
    }

    const BIG: u16 = 12;
    const BIG_WINDOW: Size = Size {
        cols: BIG,
        rows: BIG,
    };
    const MIDDLE: Rect = Rect {
        col: 4,
        row: 4,
        cols: 4,
        rows: 4,
    };

    fn tinted_outward(ripple: Ripple, pane: Rect, age: u64, bg: Color) -> Vec<Cell> {
        painted(ripple_tint_outward, ripple, pane, age, BIG_WINDOW, bg)
    }

    fn big_at(cells: &[Cell], col: u16, row: u16) -> &Cell {
        cell_at(cells, BIG, col, row)
    }

    fn distance(pane: Rect, col: u16, row: u16) -> u16 {
        let gap = |at: u16, start: u16, len: u16| {
            if at < start {
                start - at
            } else {
                at.saturating_sub(start + len - 1)
            }
        };
        gap(col, pane.col, pane.cols).max(gap(row, pane.row, pane.rows))
    }

    #[test]
    fn outward_front_moves_one_ring_per_tick() {
        let ripple = ripple(3, 1, ORANGE);
        for age in [0, 1, 2, 3, PULSE_PERIOD, PULSE_PERIOD + 1] {
            let cells = tinted_outward(ripple, MIDDLE, age, BLACK);
            let front = u16::try_from(age % PULSE_PERIOD).expect("a small age");
            for row in 0..BIG {
                for col in 0..BIG {
                    let want = if front < 3 && distance(MIDDLE, col, row) == front + 2 {
                        ORANGE
                    } else {
                        BLACK
                    };
                    assert_eq!(big_at(&cells, col, row).bg, want, "age {age} ({col},{row})");
                }
            }
        }
    }

    #[test]
    fn outward_never_touches_the_grown_rect() {
        let mut cells = filled(BIG_WINDOW, BLACK);
        let index = 5 * usize::from(BIG) + 2;
        cells[index].width = CellWidth::Wide;
        cells[index + 1].width = CellWidth::WideSpacer;
        for age in 0..PULSE_PERIOD {
            let mut frame = cells.clone();
            ripple_tint_outward(ripple(4, 4, ORANGE), MIDDLE, age, &mut frame, BIG_WINDOW);
            for row in 0..BIG {
                for col in (0..BIG).filter(|&col| distance(MIDDLE, col, row) <= 1) {
                    let cell = big_at(&frame, col, row);
                    assert_eq!(
                        (cell.bg, cell.attrs),
                        (BLACK, Attrs::EMPTY),
                        "age {age} ({col},{row})"
                    );
                }
            }
        }
    }

    #[test]
    fn outward_with_nothing_beyond_is_a_no_op() {
        let whole = Rect {
            col: 0,
            row: 0,
            cols: BIG,
            rows: BIG,
        };
        for colour in [ORANGE, Color::Indexed(5)] {
            for age in 0..PULSE_PERIOD {
                assert_eq!(
                    tinted_outward(ripple(4, 3, colour), whole, age, BLACK),
                    filled(BIG_WINDOW, BLACK),
                    "age {age}"
                );
            }
        }
    }

    #[test]
    fn outward_is_clipped_at_the_window_edge() {
        let ripple = ripple(4, 4, ORANGE);
        let corner = Rect {
            col: BIG - 2,
            row: BIG - 2,
            cols: 2,
            rows: 2,
        };
        let cells = tinted_outward(ripple, corner, 0, BLACK);
        for (col, row) in [(BIG - 4, BIG - 4), (BIG - 4, BIG - 1), (BIG - 1, BIG - 4)] {
            assert_eq!(big_at(&cells, col, row).bg, ORANGE, "({col},{row})");
        }
        assert_eq!(big_at(&cells, BIG - 3, BIG - 3).bg, BLACK);
        let origin = Rect {
            col: 0,
            row: 0,
            cols: 2,
            rows: 2,
        };
        let cells = tinted_outward(ripple, origin, 0, BLACK);
        for (col, row) in [(3, 0), (0, 3), (3, 3)] {
            assert_eq!(big_at(&cells, col, row).bg, ORANGE, "({col},{row})");
        }
        assert_eq!(big_at(&cells, 2, 2).bg, BLACK);
        let far = Rect {
            col: u16::MAX - 1,
            row: u16::MAX - 1,
            cols: 4,
            rows: 4,
        };
        let past = Rect {
            col: BIG + 2,
            row: 0,
            cols: 4,
            rows: 4,
        };
        for age in 0..PULSE_PERIOD {
            assert_eq!(
                tinted_outward(ripple, far, age, BLACK),
                filled(BIG_WINDOW, BLACK)
            );
            let cells = tinted_outward(ripple, past, age, BLACK);
            let tinted: Vec<u16> = (0..BIG)
                .filter(|&col| big_at(&cells, col, 0).bg != BLACK)
                .collect();
            let rings_of_age: Vec<u16> = (0..BIG)
                .filter(|&col| {
                    let ring = u64::from(BIG - col);
                    age < u64::from(ripple.depth)
                        && ring <= age
                        && age - ring < u64::from(ripple.width)
                })
                .collect();
            assert_eq!(tinted, rings_of_age, "age {age}: ring 0 is off the window");
        }
        let cells = tinted_outward(ripple, past, 1, BLACK);
        assert_eq!(big_at(&cells, BIG - 1, 0).bg, ORANGE);
        assert_eq!(big_at(&cells, BIG - 2, 0).bg, BLACK);
    }

    #[test]
    fn outward_wide_cell_and_spacer_share_a_tint() {
        let mut cells = filled(BIG_WINDOW, BLACK);
        let left = 5 * usize::from(BIG);
        let right = 6 * usize::from(BIG) + 10;
        for index in [left, right] {
            cells[index].width = CellWidth::Wide;
            cells[index + 1].width = CellWidth::WideSpacer;
        }
        for (age, want_left, want_right) in
            [(0, BLACK, BLACK), (1, BLACK, ORANGE), (2, BLACK, BLACK)]
        {
            let mut frame = cells.clone();
            ripple_tint_outward(ripple(2, 1, ORANGE), MIDDLE, age, &mut frame, BIG_WINDOW);
            assert_eq!(frame[left].bg, want_left, "age {age}");
            assert_eq!(frame[left + 1].bg, want_left, "age {age}");
            assert_eq!(frame[right].bg, want_right, "age {age}");
            assert_eq!(frame[right + 1].bg, want_right, "age {age}");
        }
    }

    #[test]
    fn outward_rgb_trail_fades() {
        assert_trail_fades(
            |ripple, age| tinted_outward(ripple, MIDDLE, age, BLACK),
            |cells, ring| big_at(cells, 2 - ring, 2 - ring).bg,
        );
    }
}
