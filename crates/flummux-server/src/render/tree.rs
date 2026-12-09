//! Drawing `choose-tree`'s lines: the glyphs that hang an item off its
//! parent.

use flummux_config::BorderLines;

/// The pieces of text that draw a tree's branches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Glyphs {
    /// An item with a later sibling.
    pub(crate) tee: &'static str,
    /// An item with no later sibling.
    pub(crate) corner: &'static str,
    /// Under an ancestor with a later sibling.
    pub(crate) rail: &'static str,
    /// Under an ancestor with no later sibling.
    pub(crate) gap: &'static str,
}

impl Glyphs {
    /// The glyphs for a set of border lines: ASCII for
    /// [`BorderLines::Simple`], thin lines for every other set.
    pub(crate) fn for_lines(lines: BorderLines) -> Glyphs {
        match lines {
            BorderLines::Simple => Glyphs {
                tee: "|-> ",
                corner: "`-> ",
                rail: "|   ",
                gap: "    ",
            },
            BorderLines::Single | BorderLines::Double | BorderLines::Heavy => Glyphs {
                tee: "├─> ",
                corner: "└─> ",
                rail: "│   ",
                gap: "    ",
            },
        }
    }
}
