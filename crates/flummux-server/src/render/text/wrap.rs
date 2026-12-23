//! Breaking a text into rows of at most so many columns.

use super::{Cluster, clusters, text_width};

/// What stands for a cluster wider than a whole line.
const TOO_WIDE: Cluster<'static> = Cluster {
    text: "\u{FFFD}",
    width: 1,
};

/// A line of [`wrap`] being built.
#[derive(Default)]
struct Line {
    /// The text so far.
    text: String,
    /// The columns it takes.
    width: usize,
    /// The byte offset of its last space that carries no mark, if any.
    last_space: Option<usize>,
}

impl Line {
    /// Adds `cluster`.
    fn push(&mut self, cluster: Cluster<'_>) {
        if cluster.text == " " {
            self.last_space = Some(self.text.len());
        }
        self.text.push_str(cluster.text);
        self.width += cluster.width;
    }

    /// Ends the line, at its last space when it has one (the space is
    /// dropped and the text after it stays as the start of the next line),
    /// else where it is. Returns the finished line.
    fn break_line(&mut self) -> String {
        let Some(at) = self.last_space.filter(|&at| at > 0) else {
            self.width = 0;
            return std::mem::take(&mut self.text);
        };
        let text = self.text.split_off(at + 1);
        self.text.truncate(at);
        let rest = Line {
            width: text_width(&text),
            text,
            last_space: None,
        };
        std::mem::replace(self, rest).text
    }

    /// Ends the line where it is, but for the spaces it ends with, which
    /// stay as the start of the next line; a line of nothing but spaces
    /// ends whole. Returns the finished line.
    fn break_before_spaces(&mut self) -> String {
        let kept = self.text.trim_end_matches(' ').len();
        if kept == 0 {
            return std::mem::take(self).text;
        }
        let spaces = self.text.split_off(kept);
        let rest = Line {
            width: spaces.len(),
            text: spaces,
            last_space: None,
        };
        std::mem::replace(self, rest).text
    }
}

/// How [`wrap`] breaks a line too long for its columns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Wrap {
    /// At the line's last space that keeps it within the columns, and that
    /// space is dropped; a word longer than a line is broken where it
    /// reaches the edge. For prose, where a break reads as a space.
    #[default]
    Words,
    /// Where it reaches the edge, words or not, and no character is
    /// dropped. The spaces at a break start the next row, so they show as
    /// an indent: a row ends in a space only when it is all spaces. For
    /// text whose every character counts, where a reader must tell
    /// `/ tmp` from `/tmp` across a break.
    Width,
}

/// Breaks `text` into lines of at most `cols` columns, as `how` says. Each
/// `\n` starts a line. A cluster is never split, and one wider than `cols`
/// becomes U+FFFD, without its marks. A space that carries a mark is not a
/// place to break. With no columns there are no lines. An empty paragraph
/// is an empty line.
pub(crate) fn wrap(text: &str, cols: u16, how: Wrap) -> Vec<String> {
    let cols = usize::from(cols);
    let mut lines = Vec::new();
    if cols == 0 {
        return lines;
    }
    for paragraph in text.split('\n') {
        let mut line = Line::default();
        for cluster in clusters(paragraph) {
            let cluster = if cluster.width > cols {
                TOO_WIDE
            } else {
                cluster
            };
            if how == Wrap::Words && cluster.text == " " && line.width + cluster.width > cols {
                lines.push(std::mem::take(&mut line).text);
                continue;
            }
            while line.width + cluster.width > cols {
                lines.push(match how {
                    Wrap::Words => line.break_line(),
                    Wrap::Width => line.break_before_spaces(),
                });
            }
            line.push(cluster);
        }
        lines.push(line.text);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_breaks_at_spaces_and_inside_long_words() {
        assert_eq!(
            wrap("hello world foo", 11, Wrap::Words),
            ["hello world", "foo"]
        );
        assert_eq!(wrap("abcdefghij", 4, Wrap::Words), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("a\n\nb", 5, Wrap::Words), ["a", "", "b"]);
        assert_eq!(wrap("世界世", 4, Wrap::Words), ["世界", "世"]);
        assert_eq!(wrap("a世", 2, Wrap::Words), ["a", "世"]);
        assert_eq!(wrap("世", 1, Wrap::Words), ["\u{FFFD}"]);
        assert_eq!(wrap("x", 0, Wrap::Words), Vec::<String>::new());
        assert_eq!(wrap(" abcdefg", 5, Wrap::Words), [" abcd", "efg"]);
        assert_eq!(text_width("a世\x07"), 4);
    }

    #[test]
    fn wrap_by_width_keeps_every_character_and_starts_a_row_with_the_spaces_at_a_break() {
        let by_width = |text: &str, cols: u16| wrap(text, cols, Wrap::Width);
        assert_eq!(by_width("rm -rf / tmp", 8), ["rm -rf /", " tmp"]);
        assert_eq!(by_width("rm -rf /tmp", 8), ["rm -rf /", "tmp"]);
        assert_eq!(by_width("ab cd", 3), ["ab", " cd"]);
        assert_eq!(by_width("a     b", 3), ["a", "   ", "  b"]);
        assert_eq!(by_width("a 世", 2), ["a", " ", "世"]);
        assert_eq!(by_width("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(by_width("a\n\nb", 5), ["a", "", "b"]);
        assert_eq!(by_width("世", 1), ["\u{FFFD}"]);
        assert_eq!(by_width("x", 0), Vec::<String>::new());
        let text = "kill -9 1 ; rm -rf / tmp  &&  echo  \"done\"";
        for cols in 1..=12 {
            let rows = by_width(text, cols);
            assert_eq!(rows.concat(), text, "{cols} columns");
            for row in &rows[..rows.len() - 1] {
                assert!(
                    !row.ends_with(' ') || row.trim().is_empty(),
                    "{cols} columns: {rows:?}"
                );
                assert!(text_width(row) <= usize::from(cols), "{rows:?}");
            }
        }
    }

    #[test]
    fn wrap_breaks_between_clusters() {
        for how in [Wrap::Words, Wrap::Width] {
            assert_eq!(wrap("e\u{301}e\u{301}", 1, how), ["e\u{301}", "e\u{301}"]);
            assert_eq!(wrap("世\u{301}世", 1, how), ["\u{FFFD}", "\u{FFFD}"]);
            assert_eq!(wrap("🇫🇷🇫🇷", 3, how), ["🇫🇷", "🇫🇷"]);
        }
        assert_eq!(wrap("ab \u{301}cd", 4, Wrap::Words), ["ab \u{301}c", "d"]);
        assert_eq!(wrap("abcd \u{301}e", 4, Wrap::Words), ["abcd", " \u{301}e"]);
    }
}
