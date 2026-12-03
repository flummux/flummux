//! How many columns a character takes.

use unicode_width::UnicodeWidthChar;

/// The columns `c` takes on screen: 0 for a combining mark or other
/// zero-width character, 1 or 2 otherwise. A control character takes 0.
pub fn char_width(c: char) -> usize {
    printable_width(c).unwrap_or(0)
}

/// The columns `c` takes, or `None` for a control character, which prints
/// nothing at all.
pub(crate) fn printable_width(c: char) -> Option<usize> {
    UnicodeWidthChar::width(c).map(|w| w.min(2))
}
