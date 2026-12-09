//! The pane numbers `display-panes` draws over each pane on show.

use flummux_protocol::{Cell, CellWidth, Color};

use super::Grid;
use crate::layout::Rect;

/// The rows of a big digit.
const DIGIT_ROWS: usize = 5;

/// The columns a big digit takes, with the one between it and the next.
const DIGIT_STEP: usize = 4;

/// The big digits, `0` to `9`: five rows of three cells each, a row a 3-bit
/// mask with the leftmost cell its most significant bit.
const DIGITS: [[u8; DIGIT_ROWS]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b001, 0b001, 0b001],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// A pane on show and the number drawn over it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Numbered {
    /// Where the pane is, in the grid's coordinates.
    pub(crate) rect: Rect,
    /// Its number.
    pub(crate) number: u32,
    /// Whether it is its window's active pane.
    pub(crate) active: bool,
}

/// Draws each pane's number centred over it in `grid`: in big digits, cells
/// painted with the colour as their background, when the pane has the room,
/// else as plain digits in the colour, cut to the pane. The active pane's
/// number is in `active`, the others' in `colour`. Nothing is drawn outside
/// the grid.
pub(crate) fn overlay_pane_numbers(
    grid: &mut Grid,
    panes: &[Numbered],
    colour: Color,
    active: Color,
) {
    for pane in panes {
        let colour = if pane.active { active } else { colour };
        draw_number(grid, pane.rect, pane.number, colour);
    }
}

/// Draws `number` centred in `rect` of `grid`, in `colour`.
fn draw_number(grid: &mut Grid, rect: Rect, number: u32, colour: Color) {
    let digits: Vec<u32> = number
        .to_string()
        .chars()
        .filter_map(|c| c.to_digit(10))
        .collect();
    let (left, top) = (usize::from(rect.col), usize::from(rect.row));
    let (cols, rows) = (usize::from(rect.cols), usize::from(rect.rows));
    let width = DIGIT_STEP * digits.len() - 1;
    if rows >= DIGIT_ROWS && cols >= width {
        let (col, row) = (left + (cols - width) / 2, top + (rows - DIGIT_ROWS) / 2);
        for (n, digit) in digits.into_iter().enumerate() {
            draw_big_digit(grid, (col + DIGIT_STEP * n, row), digit, colour);
        }
        return;
    }
    let (col, row) = (
        left + cols.saturating_sub(digits.len()) / 2,
        top + rows.saturating_sub(1) / 2,
    );
    let shown = digits.into_iter().filter_map(|d| char::from_digit(d, 10));
    for (n, ch) in shown.take(cols).enumerate() {
        let cell = Cell {
            ch,
            fg: colour,
            ..Cell::blank()
        };
        paint(grid, (col + n, row), cell);
    }
}

/// Paints the cells of the big `digit` whose top left corner is at
/// `(col, row)` of `grid` with `colour`.
fn draw_big_digit(grid: &mut Grid, (col, row): (usize, usize), digit: u32, colour: Color) {
    let Some(font) = usize::try_from(digit).ok().and_then(|d| DIGITS.get(d)) else {
        return;
    };
    let cell = Cell {
        bg: colour,
        ..Cell::blank()
    };
    for (y, mask) in font.iter().enumerate() {
        for x in 0..3 {
            if mask & (0b100 >> x) != 0 {
                paint(grid, (col + x, row + y), cell.clone());
            }
        }
    }
}

/// Puts `cell` at `(col, row)` of `grid` if that lies inside it, blanking the
/// other half of a wide character it covers half of.
fn paint(grid: &mut Grid, (col, row): (usize, usize), cell: Cell) {
    let cols = usize::from(grid.size.cols);
    if col >= cols || row >= usize::from(grid.size.rows) {
        return;
    }
    let at = row * cols + col;
    let partner = match grid.cells[at].width {
        CellWidth::Wide => (col + 1 < cols).then_some(at + 1),
        CellWidth::WideSpacer => (col > 0).then(|| at - 1),
        CellWidth::Normal => None,
    };
    if let Some(partner) = partner {
        grid.cells[partner] = Cell::blank();
    }
    grid.cells[at] = cell;
}

#[cfg(test)]
mod tests {
    use flummux_protocol::Size;

    use super::*;
    use crate::render::tests::snapshot;

    const BLUE: Color = Color::Indexed(4);
    const RED: Color = Color::Indexed(1);

    fn blank_grid(size: Size) -> Grid {
        snapshot(size, &[])
    }

    /// Where the cells of `grid` whose background is `colour` are, as
    /// `(col, row)`.
    fn cells_with_bg(grid: &Grid, colour: Color) -> Vec<(u16, u16)> {
        cells_where(grid, |cell| cell.bg == colour)
    }

    /// Where the cells of `grid` that `keep` keeps are, as `(col, row)`.
    fn cells_where(grid: &Grid, keep: impl Fn(&Cell) -> bool) -> Vec<(u16, u16)> {
        let cols = grid.size.cols;
        (0..grid.size.rows)
            .flat_map(|row| (0..cols).map(move |col| (col, row)))
            .filter(|&(col, row)| keep(&grid.cells[usize::from(row * cols + col)]))
            .collect()
    }

    /// The text of `row` of `grid`.
    fn row_text(grid: &Grid, row: u16) -> String {
        let cols = usize::from(grid.size.cols);
        let start = usize::from(row) * cols;
        grid.cells[start..start + cols]
            .iter()
            .map(|c| c.ch)
            .collect()
    }

    fn pane(cols: u16, rows: u16, number: u32) -> Numbered {
        Numbered {
            rect: Rect {
                col: 0,
                row: 0,
                cols,
                rows,
            },
            number,
            active: false,
        }
    }

    #[test]
    fn a_big_eight_paints_thirteen_cells_in_the_middle() {
        let mut grid = blank_grid(Size::new(20, 9));
        overlay_pane_numbers(&mut grid, &[pane(20, 9, 8)], BLUE, RED);
        let painted = cells_with_bg(&grid, BLUE);
        assert_eq!(painted.len(), 13);
        assert!(
            painted
                .iter()
                .all(|&(col, row)| (8..11).contains(&col) && (2..7).contains(&row)),
            "{painted:?}"
        );
    }

    #[test]
    fn a_two_digit_number_needs_seven_columns() {
        let mut grid = blank_grid(Size::new(7, 5));
        overlay_pane_numbers(&mut grid, &[pane(7, 5, 12)], BLUE, RED);
        let one = cells_with_bg(&grid, BLUE);
        assert!(one.iter().any(|&(col, _)| col < 3), "{one:?}");
        assert!(one.iter().any(|&(col, _)| col > 3), "{one:?}");
        assert!(one.iter().all(|&(col, _)| col != 3), "a gap between digits");

        let mut grid = blank_grid(Size::new(6, 5));
        overlay_pane_numbers(&mut grid, &[pane(6, 5, 12)], BLUE, RED);
        assert_eq!(cells_with_bg(&grid, BLUE), []);
        assert_eq!(row_text(&grid, 2), "  12  ");
        let coloured = cells_where(&grid, |cell| cell.fg == BLUE);
        assert_eq!(coloured, [(2, 2), (3, 2)]);
    }

    #[test]
    fn the_active_pane_uses_the_active_colour() {
        let mut grid = blank_grid(Size::new(20, 9));
        let left = Numbered {
            rect: Rect {
                col: 0,
                row: 0,
                cols: 10,
                rows: 9,
            },
            number: 0,
            active: true,
        };
        let right = Numbered {
            rect: Rect {
                col: 11,
                row: 0,
                cols: 9,
                rows: 9,
            },
            number: 1,
            active: false,
        };
        overlay_pane_numbers(&mut grid, &[left, right], BLUE, RED);
        let red = cells_with_bg(&grid, RED);
        let blue = cells_with_bg(&grid, BLUE);
        assert!(!red.is_empty() && red.iter().all(|&(col, _)| col < 10));
        assert!(!blue.is_empty() && blue.iter().all(|&(col, _)| col > 10));
    }

    #[test]
    fn a_small_pane_gets_plain_digits_cut_to_it() {
        let mut grid = blank_grid(Size::new(3, 3));
        overlay_pane_numbers(&mut grid, &[pane(1, 3, 12)], BLUE, RED);
        assert_eq!(row_text(&grid, 1), "1  ");
        assert_eq!(cells_where(&grid, |cell| cell.fg == BLUE), [(0, 1)]);
    }

    #[test]
    fn a_digit_over_half_a_wide_character_blanks_the_other_half() {
        let mut grid = blank_grid(Size::new(3, 1));
        grid.cells[0].ch = '世';
        grid.cells[0].width = CellWidth::Wide;
        grid.cells[1].width = CellWidth::WideSpacer;
        let over_the_spacer = Numbered {
            rect: Rect {
                col: 1,
                row: 0,
                cols: 1,
                rows: 1,
            },
            number: 1,
            active: false,
        };
        overlay_pane_numbers(&mut grid, &[over_the_spacer], BLUE, RED);
        assert_eq!(grid.cells[0], Cell::blank());
        assert_eq!(
            (grid.cells[1].ch, grid.cells[1].width),
            ('1', CellWidth::Normal)
        );
    }

    #[test]
    fn a_number_never_paints_outside_the_grid() {
        let mut grid = blank_grid(Size::new(4, 2));
        overlay_pane_numbers(&mut grid, &[pane(20, 9, 8)], BLUE, RED);
        assert_eq!(cells_with_bg(&grid, BLUE), []);
    }
}
