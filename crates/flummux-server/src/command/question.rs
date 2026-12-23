//! What an agent asks a person with [`Command::PromptUser`](super::Command):
//! the text of a question, and the rules its request must keep.

use std::time::Duration;

use flummux_protocol::{MAX_PROMPT_ID, MAX_PROMPT_OPTIONS, PROMPT_MS_RANGE};

use crate::model::is_hidden;

/// What an agent asks, as it wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionText {
    /// The line over the text, if any.
    pub title: Option<String>,
    /// The question; `\n` starts a line.
    pub text: String,
    /// The options to choose from.
    pub options: Vec<Choice>,
    /// Whether several options may be chosen.
    pub multiple: bool,
    /// Whether the person may type an answer. Without options they always
    /// may.
    pub allow_text: bool,
}

/// An option of a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// Its name, on one line.
    pub label: String,
    /// What is said under it; `\n` starts a line.
    pub description: Option<String>,
}

/// Why a request to ask, await or withdraw a question is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum QuestionError {
    /// The id is empty, too long or holds a hidden character.
    #[error("id must be 1 to {MAX_PROMPT_ID} bytes with no hidden characters")]
    Id,
    /// A question of the agent's with this id, which is a valid one, has not
    /// ended, or its result is kept.
    #[error("id {0:?} is still in use by another of your questions")]
    IdInUse(String),
    /// The text is empty or blank.
    #[error("text must not be empty")]
    NoText,
    /// A label is empty or blank.
    #[error("an option's label must not be empty")]
    NoLabel,
    /// There are more options than a question may have.
    #[error("a question has at most {MAX_PROMPT_OPTIONS} options, not {0}")]
    TooManyOptions(usize),
    /// Several options may be chosen, but there are none.
    #[error("multiple needs options")]
    MultipleWithoutOptions,
    /// The timeout, in milliseconds, is out of range.
    #[error(
        "timeout must be {} to {} ms, not {ms}",
        PROMPT_MS_RANGE.start(),
        PROMPT_MS_RANGE.end()
    )]
    Timeout {
        /// What was asked for.
        ms: u64,
    },
    /// The time to wait, in milliseconds, is out of range.
    #[error(
        "wait must be {} to {} ms, not {ms}",
        PROMPT_MS_RANGE.start(),
        PROMPT_MS_RANGE.end()
    )]
    Wait {
        /// What was asked for.
        ms: u64,
    },
    /// The agent has no question with this id, which is a valid one, and none
    /// whose result is kept.
    #[error(
        "no question {0:?} to wait for: it was never asked on this connection, was withdrawn, or \
         its result was already given or dropped"
    )]
    Unknown(String),
    /// Another call waits for the question with this id.
    #[error("another call already waits for question {0:?}")]
    Awaited(String),
}

impl QuestionText {
    /// Checks everything of this question that an agent is told is wrong,
    /// rather than that it cannot be shown.
    ///
    /// # Errors
    ///
    /// The first [`QuestionError`] it finds.
    pub(crate) fn check(&self) -> Result<(), QuestionError> {
        let is_blank = |text: &str| text.trim().is_empty();
        if is_blank(&self.text) {
            return Err(QuestionError::NoText);
        }
        if self.options.len() > MAX_PROMPT_OPTIONS {
            return Err(QuestionError::TooManyOptions(self.options.len()));
        }
        if self.options.iter().any(|option| is_blank(&option.label)) {
            return Err(QuestionError::NoLabel);
        }
        if self.multiple && self.options.is_empty() {
            return Err(QuestionError::MultipleWithoutOptions);
        }
        Ok(())
    }
}

/// Checks that `id` can name a question.
///
/// # Errors
///
/// [`QuestionError::Id`] when it cannot.
pub(crate) fn check_question_id(id: &str) -> Result<(), QuestionError> {
    if id.is_empty() || id.len() > MAX_PROMPT_ID || id.chars().any(is_hidden) {
        return Err(QuestionError::Id);
    }
    Ok(())
}

/// How long a question stays whose request says `timeout_ms`.
///
/// # Errors
///
/// [`QuestionError::Timeout`] when that is outside [`PROMPT_MS_RANGE`].
pub(crate) fn question_lasts(timeout_ms: Option<u64>) -> Result<Option<Duration>, QuestionError> {
    match timeout_ms {
        Some(ms) if !PROMPT_MS_RANGE.contains(&ms) => Err(QuestionError::Timeout { ms }),
        ms => Ok(ms.map(Duration::from_millis)),
    }
}

/// How long a call waits for a question whose request says `wait_ms`.
///
/// # Errors
///
/// [`QuestionError::Wait`] when that is outside [`PROMPT_MS_RANGE`].
pub(crate) fn question_wait(wait_ms: u64) -> Result<Duration, QuestionError> {
    if !PROMPT_MS_RANGE.contains(&wait_ms) {
        return Err(QuestionError::Wait { ms: wait_ms });
    }
    Ok(Duration::from_millis(wait_ms))
}
