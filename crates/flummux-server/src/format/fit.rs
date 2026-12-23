//! The `=N:` and `pN:` modifiers: a value cut or padded to a width in cells.

use crate::render::{Cluster, clusters, text_width};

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
/// of a cut is left out, and with a character a cut leaves out go the
/// characters that join it: its combining marks, or the rest of its emoji.
pub(super) fn fit(text: &str, fit: Fit) -> String {
    match fit {
        Fit::First(cells) => text[..taken(clusters(text), cells)].to_owned(),
        Fit::Last(cells) => {
            let all: Vec<Cluster<'_>> = clusters(text).collect();
            let kept = taken(all.into_iter().rev(), cells);
            text[text.len() - kept..].to_owned()
        }
        Fit::PadRight(cells) => format!("{text}{}", padding(text, cells)),
        Fit::PadLeft(cells) => format!("{}{text}", padding(text, cells)),
    }
}

/// The bytes of the clusters up to the first that would take the cells they
/// fill past `cells`.
fn taken<'t>(clusters: impl Iterator<Item = Cluster<'t>>, cells: u16) -> usize {
    let mut used = 0;
    clusters
        .take_while(|cluster| {
            used += cluster.width;
            used <= usize::from(cells)
        })
        .map(|cluster| cluster.text.len())
        .sum()
}

/// The spaces that pad `text` to `cells` cells.
fn padding(text: &str, cells: u16) -> String {
    " ".repeat(usize::from(cells).saturating_sub(text_width(text)))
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
    fn an_emoji_of_several_characters_is_cut_whole() {
        let text = "\u{26a0}\u{fe0f}x";
        assert_eq!(fit(text, Fit::First(1)), "");
        assert_eq!(fit(text, Fit::First(2)), "\u{26a0}\u{fe0f}");
        assert_eq!(fit(text, Fit::PadRight(4)), format!("{text} "));
    }

    #[test]
    fn padding_follows_tmux() {
        assert_eq!(fit("x", Fit::PadRight(3)), "x  ");
        assert_eq!(fit("x", Fit::PadLeft(3)), "  x");
        assert_eq!(fit("long", Fit::PadRight(2)), "long");
    }
}
