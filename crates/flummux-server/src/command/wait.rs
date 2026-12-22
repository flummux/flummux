//! What an agent's wait for a pane's output waits for: [`WaitFor`], with
//! its pattern compiled once as a [`WaitPattern`], and [`ExitWatch`], the
//! foreground it watches when it ends on an exit.

use std::time::Duration;

use flummux_protocol::{MAX_WAIT_PATTERN, WAIT_MS_RANGE};
use regex_lite::{Regex, RegexBuilder};

use super::CommandError;

/// The most heap, in bytes, a wait's pattern may take once compiled. A
/// search costs time in proportion to the compiled size times the text
/// searched, so this bounds what one search costs. It admits every pattern
/// of [`MAX_WAIT_PATTERN`] bytes that is a plain literal, which no smaller
/// limit does, and searches never run on the state task.
pub(crate) const WAIT_PATTERN_SIZE: usize = 65_536;

/// A wait's regular expression (`regex-lite` syntax), compiled once, when
/// the wait starts, within a bounded compiled size. Equal when written
/// alike.
#[derive(Debug, Clone)]
pub struct WaitPattern {
    source: String,
    /// Boxed, so a command or outcome that carries a wait stays small.
    regex: Box<Regex>,
}

impl WaitPattern {
    /// Compiles `source`.
    ///
    /// # Errors
    ///
    /// [`CommandError::WaitPatternTooLong`] when `source` is over
    /// [`MAX_WAIT_PATTERN`] bytes, and [`CommandError::InvalidWaitPattern`]
    /// when it is not a regular expression or compiles past
    /// [`WAIT_PATTERN_SIZE`].
    pub(crate) fn new(source: &str) -> Result<WaitPattern, CommandError> {
        if source.len() > MAX_WAIT_PATTERN {
            return Err(CommandError::WaitPatternTooLong {
                bytes: source.len(),
            });
        }
        let regex = RegexBuilder::new(source)
            .size_limit(WAIT_PATTERN_SIZE)
            .build()
            .map_err(|err| CommandError::InvalidWaitPattern(err.to_string()))?;
        Ok(WaitPattern {
            source: source.to_owned(),
            regex: Box::new(regex),
        })
    }

    /// The pattern as written.
    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    /// Whether `text` holds a match that starts at or after byte `start`,
    /// which must be a character boundary. Anchors and word boundaries see
    /// the text before `start`.
    pub(crate) fn is_match_at(&self, text: &str, start: usize) -> bool {
        self.regex.is_match_at(text, start)
    }
}

impl PartialEq for WaitPattern {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Eq for WaitPattern {}

/// What ends a wait: the first of its pattern matching, the pane going
/// quiet, the foreground command exiting and its timeout; and where its text
/// starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitFor {
    /// Ends the wait once what the pane printed since the call, or from
    /// `after`, matches.
    pub pattern: Option<WaitPattern>,
    /// Ends the wait once the pane has printed nothing for this long.
    pub quiet: Option<Duration>,
    /// Ends the wait when the command in the pane's foreground at the call
    /// exits.
    pub until_exit: bool,
    /// Ends the wait after this long, whatever happened.
    pub timeout: Duration,
    /// The output cursor the wait's text starts at, which may be before the
    /// call; `None` is the pane's cursor at the call.
    pub after: Option<u64>,
}

impl WaitFor {
    /// What an agent's wait asks for, from the wire's values: the pattern
    /// compiled, the times in milliseconds, and the output cursor its text
    /// starts at.
    ///
    /// # Errors
    ///
    /// [`CommandError::WaitTimeOutOfRange`] when `timeout_ms` or `quiet_ms`
    /// is outside [`WAIT_MS_RANGE`], and the errors of [`WaitPattern::new`].
    pub(crate) fn from_wire(
        pattern: Option<String>,
        quiet_ms: Option<u32>,
        until_exit: bool,
        timeout_ms: u32,
        after: Option<u64>,
    ) -> Result<WaitFor, CommandError> {
        let timeout = within_range("timeout", timeout_ms)?;
        let quiet = quiet_ms.map(|ms| within_range("quiet", ms)).transpose()?;
        let pattern = pattern
            .map(|source| WaitPattern::new(&source))
            .transpose()?;
        Ok(WaitFor {
            pattern,
            quiet,
            until_exit,
            timeout,
            after,
        })
    }
}

/// `ms` milliseconds, the value of `what`, if within [`WAIT_MS_RANGE`]: a
/// value outside it is refused, never clamped.
fn within_range(what: &'static str, ms: u32) -> Result<Duration, CommandError> {
    if WAIT_MS_RANGE.contains(&ms) {
        Ok(Duration::from_millis(ms.into()))
    } else {
        Err(CommandError::WaitTimeOutOfRange { what, ms })
    }
}

/// The foreground a wait that ends on an exit watches: the process group in
/// the pane's foreground when the wait began, and whether it is the pane's
/// own process (its shell).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitWatch {
    /// The foreground process group at the call.
    pub group: u32,
    /// Whether that group is the pane's own process.
    pub shell: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The message of the error `result` holds.
    fn err<T: std::fmt::Debug>(result: Result<T, CommandError>) -> String {
        result.expect_err("refused").to_string()
    }

    #[test]
    fn bounds_are_refused_not_clamped() {
        assert!(WaitFor::from_wire(None, None, true, 600_000, None).is_ok());
        assert_eq!(
            err(WaitFor::from_wire(None, None, true, 0, None)),
            "timeout must be 1 to 600000 ms, not 0"
        );
        assert_eq!(
            err(WaitFor::from_wire(None, None, true, 600_001, None)),
            "timeout must be 1 to 600000 ms, not 600001"
        );
        assert_eq!(
            err(WaitFor::from_wire(None, Some(0), false, 1, None)),
            "quiet must be 1 to 600000 ms, not 0"
        );
    }

    #[test]
    fn the_wire_values_become_durations_and_a_compiled_pattern() {
        let until = WaitFor::from_wire(Some("ok".into()), Some(250), true, 1_000, Some(7));
        let expected = WaitFor {
            pattern: Some(WaitPattern::new("ok").expect("compiles")),
            quiet: Some(Duration::from_millis(250)),
            until_exit: true,
            timeout: Duration::from_secs(1),
            after: Some(7),
        };
        assert_eq!(until.expect("in bounds"), expected);
    }

    #[test]
    fn a_pattern_of_1024_bytes_compiles_and_1025_is_refused() {
        assert!(WaitPattern::new(&"a".repeat(1_024)).is_ok());
        assert_eq!(
            err(WaitPattern::new(&"a".repeat(1_025))),
            "pattern too long: 1025 bytes, at most 1024"
        );
    }

    #[test]
    fn a_pattern_past_the_size_limit_is_refused() {
        let refused = err(WaitPattern::new("a{1000}{1000}"));
        assert!(refused.starts_with("invalid pattern: "), "{refused}");
        let unclosed = err(WaitPattern::new("("));
        assert!(unclosed.starts_with("invalid pattern: "), "{unclosed}");
    }

    #[test]
    fn the_syntax_is_regex_lites_as_the_tool_says() {
        for refused in [r"[a-z&&[^aeiou]]", r"[a-z--b]", r"\p{L}"] {
            let told = err(WaitPattern::new(refused));
            assert!(told.starts_with("invalid pattern: "), "{refused}: {told}");
        }
        let ascii = WaitPattern::new(r"^\w+$").expect("compiles");
        assert!(ascii.is_match_at("ok_1", 0));
        assert!(!ascii.is_match_at("é", 0), "\\w is ASCII only");
    }

    #[test]
    fn patterns_are_equal_when_written_alike() {
        let ok = || WaitPattern::new("ok").expect("compiles");
        assert_eq!(ok(), ok());
        assert_ne!(ok(), WaitPattern::new("o k").expect("compiles"));
    }

    #[test]
    fn a_search_from_an_offset_sees_the_text_before_it() {
        let word = WaitPattern::new(r"\bok").expect("compiles");
        assert!(word.is_match_at("an ok", 3));
        assert!(!word.is_match_at("xok", 1));
    }
}
