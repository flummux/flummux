//! The text of a message: plain, as an agent wrote it, or a format that a
//! person bound or typed, expanded against a pane when it is shown.

use crate::format::Format;
use crate::model::PaneId;

/// What a [`Command::DisplayMessage`](super::Command::DisplayMessage)
/// shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayText(Shown);

/// How a message's text becomes what it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Shown {
    /// Text shown as it is written: no format is expanded, no style applied.
    Plain(String),
    /// A format, expanded against a pane when the message is shown.
    Format {
        /// The format.
        format: Format,
        /// The pane it describes.
        pane: PaneId,
    },
}

impl DisplayText {
    /// Text shown exactly as written.
    #[must_use]
    pub fn plain(text: impl Into<String>) -> DisplayText {
        DisplayText(Shown::Plain(text.into()))
    }

    /// `format`, expanded against `pane` when the message is shown.
    pub(crate) fn format(format: Format, pane: PaneId) -> DisplayText {
        DisplayText(Shown::Format { format, pane })
    }

    /// How the text becomes what the message shows.
    pub(crate) fn shown(&self) -> &Shown {
        &self.0
    }

    /// The text as it was written: a plain text, or a format's source.
    pub(crate) fn source(&self) -> &str {
        match &self.0 {
            Shown::Plain(text) => text,
            Shown::Format { format, .. } => format.source(),
        }
    }
}

impl From<String> for DisplayText {
    fn from(text: String) -> DisplayText {
        DisplayText::plain(text)
    }
}

impl From<&str> for DisplayText {
    fn from(text: &str) -> DisplayText {
        DisplayText::plain(text)
    }
}
