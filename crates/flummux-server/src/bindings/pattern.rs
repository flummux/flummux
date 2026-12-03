//! The regular expression of an `if-pane-command`.

use regex_lite::Regex;

/// A pattern matched, unanchored, against a pane's foreground process name.
/// Equal when written alike.
#[derive(Debug, Clone)]
pub(crate) struct PanePattern {
    source: String,
    regex: Regex,
}

impl PanePattern {
    /// Compiles `source`.
    ///
    /// # Errors
    ///
    /// The reason `source` is not a valid regular expression.
    pub(crate) fn new(source: &str) -> Result<PanePattern, String> {
        let regex = Regex::new(source).map_err(|e| e.to_string())?;
        Ok(PanePattern {
            source: source.to_owned(),
            regex,
        })
    }

    /// Whether `name` contains a match.
    pub(crate) fn is_match(&self, name: &str) -> bool {
        self.regex.is_match(name)
    }
}

impl PartialEq for PanePattern {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Eq for PanePattern {}
