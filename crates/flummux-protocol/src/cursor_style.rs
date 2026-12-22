//! The shape and blink of the cursor, and the DECSCUSR numbers for them.

use serde::{Deserialize, Serialize};

/// The shape of the cursor. The order of the variants is the wire format:
/// postcard encodes the index.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CursorShape {
    /// The shape the terminal is configured with.
    #[default]
    Default,
    /// The whole cell.
    Block,
    /// A line under the character.
    Underline,
    /// A line at the left of the character.
    Bar,
}

/// The shape of the cursor and whether it blinks. The default shape can blink
/// too: mode 12 turns the blink on and off and leaves the shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorStyle {
    /// The cursor's shape.
    pub shape: CursorShape,
    /// Whether the cursor blinks.
    pub blinking: bool,
}

impl CursorStyle {
    /// The style DECSCUSR (`CSI Ps SP q`) sets with the number `ps`; `None`
    /// for a number it does not know.
    pub fn from_decscusr(ps: u16) -> Option<CursorStyle> {
        let (shape, blinking) = match ps {
            0 => (CursorShape::Default, false),
            1 => (CursorShape::Block, true),
            2 => (CursorShape::Block, false),
            3 => (CursorShape::Underline, true),
            4 => (CursorShape::Underline, false),
            5 => (CursorShape::Bar, true),
            6 => (CursorShape::Bar, false),
            _ => return None,
        };
        Some(CursorStyle { shape, blinking })
    }

    /// The number DECSCUSR sets this style with. The default shape is 0
    /// whether or not it blinks, as no number says that it does.
    pub fn decscusr(self) -> u16 {
        match (self.shape, self.blinking) {
            (CursorShape::Default, _) => 0,
            (CursorShape::Block, true) => 1,
            (CursorShape::Block, false) => 2,
            (CursorShape::Underline, true) => 3,
            (CursorShape::Underline, false) => 4,
            (CursorShape::Bar, true) => 5,
            (CursorShape::Bar, false) => 6,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_decscusr_number_names_a_style_and_comes_back() {
        let style = |shape, blinking| Some(CursorStyle { shape, blinking });
        let expected = [
            style(CursorShape::Default, false),
            style(CursorShape::Block, true),
            style(CursorShape::Block, false),
            style(CursorShape::Underline, true),
            style(CursorShape::Underline, false),
            style(CursorShape::Bar, true),
            style(CursorShape::Bar, false),
        ];
        for (ps, expected) in (0..).zip(expected) {
            let read = CursorStyle::from_decscusr(ps);
            assert_eq!(read, expected, "{ps}");
            assert_eq!(read.map(CursorStyle::decscusr), Some(ps));
        }
        assert_eq!(CursorStyle::from_decscusr(7), None);
        assert_eq!(CursorStyle::from_decscusr(u16::MAX), None);
    }

    #[test]
    fn the_default_shape_blinking_is_still_number_0() {
        let style = CursorStyle {
            blinking: true,
            ..CursorStyle::default()
        };
        assert_eq!(style.decscusr(), 0);
    }
}
