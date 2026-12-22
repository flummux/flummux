//! The shape and blink of the cursor, and the DECSCUSR numbers for them.

use serde::{Deserialize, Serialize};

/// A shape a program can give the cursor. The order of the variants is the
/// wire format: postcard encodes the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CursorShape {
    /// The whole cell.
    Block,
    /// A line under the character.
    Underline,
    /// A line at the left of the character.
    Bar,
}

/// How the cursor is drawn. The order of the variants is the wire format:
/// postcard encodes the index.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CursorStyle {
    /// The terminal's own cursor, whose shape and blink are the person's
    /// choice.
    #[default]
    Default,
    /// The terminal's own shape, with the blink turned on or off by mode 12.
    /// Steady is not the same as [`CursorStyle::Default`], which blinks where
    /// the terminal's own cursor does.
    DefaultShape {
        /// Whether the cursor blinks.
        blinking: bool,
    },
    /// A shape of the program's choice.
    Shaped {
        /// The cursor's shape.
        shape: CursorShape,
        /// Whether the cursor blinks.
        blinking: bool,
    },
}

impl CursorStyle {
    /// The style DECSCUSR (`CSI Ps SP q`) sets with the number `ps`; `None`
    /// for a number it does not know.
    pub fn from_decscusr(ps: u16) -> Option<CursorStyle> {
        let (shape, blinking) = match ps {
            0 => return Some(CursorStyle::Default),
            1 => (CursorShape::Block, true),
            2 => (CursorShape::Block, false),
            3 => (CursorShape::Underline, true),
            4 => (CursorShape::Underline, false),
            5 => (CursorShape::Bar, true),
            6 => (CursorShape::Bar, false),
            _ => return None,
        };
        Some(CursorStyle::Shaped { shape, blinking })
    }

    /// The number DECSCUSR sets this style with. The terminal's own shape is
    /// 0 whether or not it blinks, as no number says that it does.
    pub fn decscusr(self) -> u16 {
        let CursorStyle::Shaped { shape, blinking } = self else {
            return 0;
        };
        match (shape, blinking) {
            (CursorShape::Block, true) => 1,
            (CursorShape::Block, false) => 2,
            (CursorShape::Underline, true) => 3,
            (CursorShape::Underline, false) => 4,
            (CursorShape::Bar, true) => 5,
            (CursorShape::Bar, false) => 6,
        }
    }

    /// Whether a program asked for a cursor that blinks. The terminal's own
    /// may blink without that.
    pub fn is_blinking(self) -> bool {
        match self {
            CursorStyle::Default => false,
            CursorStyle::DefaultShape { blinking } | CursorStyle::Shaped { blinking, .. } => {
                blinking
            }
        }
    }

    /// This style with its blink turned on or off and its shape kept, as mode
    /// 12 does.
    #[must_use]
    pub fn with_blinking(self, blinking: bool) -> CursorStyle {
        match self {
            CursorStyle::Default | CursorStyle::DefaultShape { .. } => {
                CursorStyle::DefaultShape { blinking }
            }
            CursorStyle::Shaped { shape, .. } => CursorStyle::Shaped { shape, blinking },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_decscusr_number_names_a_style_and_comes_back() {
        let style = |shape, blinking| Some(CursorStyle::Shaped { shape, blinking });
        let expected = [
            Some(CursorStyle::Default),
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
    fn a_blink_of_the_default_shape_is_a_style_of_its_own() {
        for blinking in [true, false] {
            let style = CursorStyle::Default.with_blinking(blinking);
            assert_eq!(style, CursorStyle::DefaultShape { blinking });
            assert_eq!(style.is_blinking(), blinking);
            assert_eq!(style.decscusr(), 0);
        }
        assert!(!CursorStyle::Default.is_blinking());
    }
}
