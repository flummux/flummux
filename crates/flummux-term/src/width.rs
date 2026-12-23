//! How many columns a character takes, and which characters share a cell.

use flummux_protocol::MAX_ZEROWIDTH;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// The variation selector that asks for the emoji form of the character
/// before it, two columns wide.
pub(crate) const EMOJI_SELECTOR: char = '\u{fe0f}';

/// Joins the character after it to the cell it ends, as [`joined_width`] says.
const ZERO_WIDTH_JOINER: char = '\u{200d}';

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

/// The columns `cluster` takes once `c` has joined it, or `None` if `c` does
/// not join it and starts a cluster of its own.
///
/// `cluster` is the characters that share one cell, the first and those that
/// joined it, in order; `width` is the columns they take now, 1 or 2. A
/// cluster is full with one character and [`MAX_ZEROWIDTH`] more: then only a
/// zero-width character still joins, which is not kept and changes no width.
pub fn joined_width<I>(mut cluster: I, width: usize, c: char) -> Option<usize>
where
    I: DoubleEndedIterator<Item = char> + Clone,
{
    let columns = printable_width(c).filter(|_| !c.is_ascii())?;
    let full = cluster.clone().nth(MAX_ZEROWIDTH).is_some();
    if columns == 0 {
        let widens = c == EMOJI_SELECTOR && !full;
        return Some(if widens { 2 } else { width });
    }
    if full {
        return None;
    }
    if is_regional_indicator(c) {
        return is_half_a_flag(cluster).then_some(2);
    }
    if is_skin_tone(c) {
        let first = cluster.next()?;
        return takes_skin_tone(first, c).then_some(2);
    }
    (cluster.next_back() == Some(ZERO_WIDTH_JOINER)).then_some(width.max(columns))
}

/// Whether `c` is one of the letters that make a flag in pairs.
fn is_regional_indicator(c: char) -> bool {
    matches!(c, '\u{1f1e6}'..='\u{1f1ff}')
}

/// Whether `cluster` starts with a regional indicator and holds no second.
fn is_half_a_flag(mut cluster: impl Iterator<Item = char>) -> bool {
    cluster.next().is_some_and(is_regional_indicator) && !cluster.any(is_regional_indicator)
}

/// Whether `c` is an emoji modifier, which colours the emoji before it.
fn is_skin_tone(c: char) -> bool {
    matches!(c, '\u{1f3fb}'..='\u{1f3ff}')
}

/// Whether `tone` colours `base`: Unicode's `Emoji_Modifier_Base`, for which
/// the width tables give the pair fewer columns than its two characters.
fn takes_skin_tone(base: char, tone: char) -> bool {
    let pair = String::from_iter([base, tone]);
    UnicodeWidthStr::width(pair.as_str()) < char_width(base) + char_width(tone)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What [`joined_width`] says of adding `c` to `cluster`, `width`
    /// columns wide.
    fn joined(cluster: &str, width: usize, c: char) -> Option<usize> {
        joined_width(cluster.chars(), width, c)
    }

    #[test]
    fn what_joins_a_cluster_and_how_wide_it_gets() {
        let cases = [
            ("\u{26a0}", 1, '\u{fe0f}', Some(2)),
            ("a", 1, '\u{fe0f}', Some(2)),
            ("中", 2, '\u{fe0f}', Some(2)),
            ("👍", 2, '\u{fe0e}', Some(2)),
            ("e", 1, '\u{301}', Some(1)),
            ("👨", 2, '\u{200d}', Some(2)),
            ("👨\u{200d}", 2, '👩', Some(2)),
            ("\u{2764}\u{200d}", 1, '🔥', Some(2)),
            ("\u{647}\u{200d}", 1, '\u{647}', Some(1)),
            ("a\u{200d}", 1, 'b', None),
            ("👨", 2, '👩', None),
            ("🇫", 1, '🇷', Some(2)),
            ("🇫🇷", 2, '🇩', None),
            ("a", 1, '🇩', None),
            ("👍", 2, '🏽', Some(2)),
            ("✊", 2, '🏽', Some(2)),
            ("\u{261d}", 1, '🏽', Some(2)),
            ("👍🏽", 2, '🏽', Some(2)),
            ("🏽", 2, '👍', None),
            ("中", 2, '🏽', None),
            ("👍", 2, '\x07', None),
        ];
        for (cluster, width, c, expected) in cases {
            assert_eq!(joined(cluster, width, c), expected, "{cluster:?} {c:?}");
        }
    }

    #[test]
    fn a_full_cluster_takes_no_more() {
        let marks = |n: usize| "\u{301}".repeat(n);
        let room = format!("👍{}", marks(MAX_ZEROWIDTH - 1));
        assert_eq!(joined(&room, 2, '🏽'), Some(2));
        let full = format!("👍{}", marks(MAX_ZEROWIDTH));
        assert_eq!(joined(&full, 2, '🏽'), None);
        let narrow = format!("\u{26a0}{}", marks(MAX_ZEROWIDTH));
        assert_eq!(joined(&narrow, 1, '\u{fe0f}'), Some(1));
        let joiner = format!("👨{}\u{200d}", marks(MAX_ZEROWIDTH - 1));
        assert_eq!(joined(&joiner, 2, '👩'), None);
    }
}
