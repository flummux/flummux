//! Searching the copy for plain text: what a search asks for and the
//! search a pane remembers.

mod piece;
#[cfg(test)]
mod tests;

/// The most bytes a search's text may hold.
pub(crate) const MAX_SEARCH_BYTES: usize = 256;

/// Which way a search goes through the copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchDirection {
    /// Towards the copy's end: the next match after the cursor.
    Down,
    /// Towards the copy's start: the last match before the cursor.
    Up,
}

impl SearchDirection {
    /// The other way.
    pub(crate) fn flipped(self) -> SearchDirection {
        match self {
            SearchDirection::Down => SearchDirection::Up,
            SearchDirection::Up => SearchDirection::Down,
        }
    }
}

/// The text a search looks for: 1 to [`MAX_SEARCH_BYTES`] bytes with no
/// control character, matched character for character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchText(String);

impl SearchText {
    /// `text` as a search's text; `None` when it is empty, longer than
    /// [`MAX_SEARCH_BYTES`] or holds a control character.
    pub(crate) fn new(text: &str) -> Option<SearchText> {
        let fits = !text.is_empty() && text.len() <= MAX_SEARCH_BYTES;
        (fits && !text.chars().any(char::is_control)).then(|| SearchText(text.to_owned()))
    }

    /// The text.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// A search in copy mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopySearch {
    /// A new search for `text`, going `direction`.
    New {
        /// What to look for.
        text: SearchText,
        /// Which way to go.
        direction: SearchDirection,
    },
    /// The pane's last search again, the way it went.
    Again,
    /// The pane's last search again, the other way.
    Reverse,
}

impl CopySearch {
    /// The `send-keys -X` name of this search.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            CopySearch::New {
                direction: SearchDirection::Down,
                ..
            } => "search-forward",
            CopySearch::New {
                direction: SearchDirection::Up,
                ..
            } => "search-backward",
            CopySearch::Again => "search-again",
            CopySearch::Reverse => "search-reverse",
        }
    }
}

/// The search a pane remembers for `search-again` and `search-reverse`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LastSearch {
    /// What it looked for.
    pub(crate) text: SearchText,
    /// Which way it went.
    pub(crate) direction: SearchDirection,
}
