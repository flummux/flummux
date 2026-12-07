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

/// Rounded corners with thin lines, for a floating box: no pane border uses
/// them.
const ROUNDED: GlyphSet = ['│', '─', '┼', '├', '┤', '┬', '┴', '╭', '╮', '╰', '╯'];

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

/// The glyph of `lines` for a cell of a floating box's frame with the given
/// neighbours: ASCII for simple lines, else rounded.
pub(crate) fn float_glyph(lines: BorderLines, near: Neighbours) -> char {
    let set = match lines {
        BorderLines::Simple => SIMPLE,
        BorderLines::Single | BorderLines::Double | BorderLines::Heavy => ROUNDED,
    };
    set[shape(near, Axis::LeftRight) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The expected glyph for each neighbour combination, indexed by the bits
    /// up=8, down=4, left=2, right=1. A cell with no neighbours is vertical for
    /// a left/right separator.
    fn expected(lines: BorderLines) -> &'static str {
        match lines {
            BorderLines::Single => "│───│┌┐┬│└┘┴│├┤┼",
            BorderLines::Double => "║═══║╔╗╦║╚╝╩║╠╣╬",
            BorderLines::Heavy => "┃━━━┃┏┓┳┃┗┛┻┃┣┫╋",
            BorderLines::Simple => "|---|+++|+++|+++",
        }
    }

    #[test]
    fn every_junction_in_every_line_set() {
        for lines in [
            BorderLines::Single,
            BorderLines::Double,
            BorderLines::Heavy,
            BorderLines::Simple,
        ] {
            for (bits, want) in expected(lines).chars().enumerate() {
                let on = |bit: usize| bits & bit != 0;
                let near = Neighbours::NONE
                    .with(Neighbours::UP, on(8))
                    .with(Neighbours::DOWN, on(4))
                    .with(Neighbours::LEFT, on(2))
                    .with(Neighbours::RIGHT, on(1));
                let got = glyph(lines, near, Axis::LeftRight);
                assert_eq!(got, want, "{lines:?} bits {bits:04b}");
            }
        }
    }

    #[test]
    fn an_isolated_cell_follows_its_axis() {
        let isolated = |lines, axis| glyph(lines, Neighbours::NONE, axis);
        assert_eq!(isolated(BorderLines::Single, Axis::TopBottom), '─');
        assert_eq!(isolated(BorderLines::Double, Axis::LeftRight), '║');
        assert_eq!(isolated(BorderLines::Simple, Axis::TopBottom), '-');
    }

    #[test]
    fn float_corners_are_rounded_unless_simple() {
        let down_right = Neighbours::NONE
            .with(Neighbours::DOWN, true)
            .with(Neighbours::RIGHT, true);
        let up_left = Neighbours::NONE
            .with(Neighbours::UP, true)
            .with(Neighbours::LEFT, true);
        assert_eq!(float_glyph(BorderLines::Single, down_right), '╭');
        assert_eq!(float_glyph(BorderLines::Heavy, up_left), '╯');
        assert_eq!(float_glyph(BorderLines::Simple, down_right), '+');
    }
}
