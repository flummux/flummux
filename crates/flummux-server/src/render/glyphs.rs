//! Border line glyphs: one array per line set, indexed by junction shape.

use flummux_config::BorderLines;

use crate::command::Axis;

/// The shape of a border cell, by which neighbours are border cells.
///
/// The discriminants index the glyph arrays below.
#[derive(Debug, Clone, Copy)]
enum Shape {
    /// A vertical line.
    Vertical,
    /// A horizontal line.
    Horizontal,
    /// Neighbours on all four sides.
    Cross,
    /// A vertical line with a branch to the right.
    TeeRight,
    /// A vertical line with a branch to the left.
    TeeLeft,
    /// A horizontal line with a branch down.
    TeeDown,
    /// A horizontal line with a branch up.
    TeeUp,
    /// A corner joining down and right.
    TopLeft,
    /// A corner joining down and left.
    TopRight,
    /// A corner joining up and right.
    BottomLeft,
    /// A corner joining up and left.
    BottomRight,
}

/// Glyphs in [`Shape`] order.
type GlyphSet = [char; 11];

/// Thin single lines.
const SINGLE: GlyphSet = ['│', '─', '┼', '├', '┤', '┬', '┴', '┌', '┐', '└', '┘'];

/// Double lines.
const DOUBLE: GlyphSet = ['║', '═', '╬', '╠', '╣', '╦', '╩', '╔', '╗', '╚', '╝'];

/// Heavy lines.
const HEAVY: GlyphSet = ['┃', '━', '╋', '┣', '┫', '┳', '┻', '┏', '┓', '┗', '┛'];

/// ASCII lines, with `+` for every junction.
const SIMPLE: GlyphSet = ['|', '-', '+', '+', '+', '+', '+', '+', '+', '+', '+'];

/// Which of a border cell's four neighbours are border cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Neighbours(u8);

impl Neighbours {
    /// The cell above.
    pub(crate) const UP: Self = Self(1);
    /// The cell below.
    pub(crate) const DOWN: Self = Self(1 << 1);
    /// The cell to the left.
    pub(crate) const LEFT: Self = Self(1 << 2);
    /// The cell to the right.
    pub(crate) const RIGHT: Self = Self(1 << 3);

    /// No neighbours.
    pub(crate) const NONE: Self = Self(0);

    /// These neighbours, plus `side` when `present`.
    pub(crate) const fn with(self, side: Self, present: bool) -> Self {
        if present { Self(self.0 | side.0) } else { self }
    }

    /// Whether `side` is a neighbour.
    const fn has(self, side: Self) -> bool {
        self.0 & side.0 != 0
    }
}

/// The shape of a cell with the given neighbours. A cell with none uses its
/// separator's `axis`.
fn shape(near: Neighbours, axis: Axis) -> Shape {
    match (
        near.has(Neighbours::UP),
        near.has(Neighbours::DOWN),
        near.has(Neighbours::LEFT),
        near.has(Neighbours::RIGHT),
    ) {
        (false, false, false, false) => match axis {
            Axis::LeftRight => Shape::Vertical,
            Axis::TopBottom => Shape::Horizontal,
        },
        (_, _, false, false) => Shape::Vertical,
        (false, false, _, _) => Shape::Horizontal,
        (true, true, true, true) => Shape::Cross,
        (true, true, false, true) => Shape::TeeRight,
        (true, true, true, false) => Shape::TeeLeft,
        (false, true, true, true) => Shape::TeeDown,
        (true, false, true, true) => Shape::TeeUp,
        (false, true, false, true) => Shape::TopLeft,
        (false, true, true, false) => Shape::TopRight,
        (true, false, false, true) => Shape::BottomLeft,
        (true, false, true, false) => Shape::BottomRight,
    }
}

/// The glyph of `lines` for a border cell with the given neighbours.
pub(crate) fn glyph(lines: BorderLines, near: Neighbours, axis: Axis) -> char {
    let set = match lines {
        BorderLines::Single => SINGLE,
        BorderLines::Double => DOUBLE,
        BorderLines::Heavy => HEAVY,
        BorderLines::Simple => SIMPLE,
    };
    set[shape(near, axis) as usize]
}

#[cfg(test)]
mod tests;
