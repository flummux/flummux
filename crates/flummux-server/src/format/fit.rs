//! The `=N:` and `pN:` modifiers: a value cut or padded to a width in cells.

use crate::render::text_width;

/// How a modifier fits a value to a width, in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fit {
    /// `=N:`: the first `N` cells.
    First(u16),
    /// `=-N:`: the last `N` cells.
    Last(u16),
    /// `pN:`: padded with spaces on the right to at least `N` cells.
    PadRight(u16),
    /// `p-N:`: padded with spaces on the left to at least `N` cells.
    PadLeft(u16),
}

/// `text` fitted as `fit` says. A wide character that would cross the limit
/// of a cut is left out, and so are the combining marks of a character a cut
/// leaves out.
pub(super) fn fit(text: &str, fit: Fit) -> String {
    match fit {
        Fit::First(cells) => take(text.chars(), cells).collect(),
        Fit::Last(cells) => {
            let mut kept: Vec<char> = take(text.chars().rev(), cells).collect();
            if kept.len() < text.chars().count() {
                while kept.last().is_some_and(|&c| width(c) == 0) {
                    kept.pop();
                }
            }
            kept.reverse();
            kept.into_iter().collect()
        }
        Fit::PadRight(cells) => format!("{text}{}", padding(text, cells)),
        Fit::PadLeft(cells) => format!("{}{text}", padding(text, cells)),
    }
}

/// The characters of `chars` up to the first that would take the cells they
/// fill past `cells`.
fn take(chars: impl Iterator<Item = char>, cells: u16) -> impl Iterator<Item = char> {
    let mut used = 0;
    chars.take_while(move |&c| {
        used += width(c);
        used <= usize::from(cells)
    })
}

/// The spaces that pad `text` to `cells` cells.
fn padding(text: &str, cells: u16) -> String {
    " ".repeat(usize::from(cells).saturating_sub(text_width(text)))
}

/// The cells `c` takes.
fn width(c: char) -> usize {
    text_width(c.encode_utf8(&mut [0; 4]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_and_last_count_cells() {
        assert_eq!(fit("abcdef", Fit::First(3)), "abc");
        assert_eq!(fit("abcdef", Fit::Last(2)), "ef");
    }

    #[test]
    fn a_wide_character_never_crosses_the_limit() {
        assert_eq!(fit("a世b", Fit::First(2)), "a");
        assert_eq!(fit("a世b", Fit::Last(2)), "b");
    }

    #[test]
    fn a_cut_keeps_combining_marks_with_their_base() {
        assert_eq!(fit("ae\u{301}b", Fit::Last(1)), "b");
        assert_eq!(fit("ae\u{301}b", Fit::Last(2)), "e\u{301}b");
        assert_eq!(fit("ae\u{301}b", Fit::First(2)), "ae\u{301}");
        assert_eq!(fit("\u{301}b", Fit::Last(1)), "\u{301}b");
    }

    #[test]
    fn padding_follows_tmux() {
        assert_eq!(fit("x", Fit::PadRight(3)), "x  ");
        assert_eq!(fit("x", Fit::PadLeft(3)), "  x");
        assert_eq!(fit("long", Fit::PadRight(2)), "long");
    }
}
