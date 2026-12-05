//! The line written once the terminal is back, saying how the attachment
//! ended.
//!
//! The paint thread writes it as the last part of its teardown, after leaving
//! the alternate screen but while raw mode is still on, so the line supplies
//! its own carriage return. `write!` rather than `print!`, so that the
//! workspace's ban on stray prints still catches anything else.

use crate::AttachOutcome;
use std::io::{self, Write};

/// Writes the outcome's line, such as `[detached (from session 0)]`, to `out`,
/// ending it with `\r\n` because raw mode is still on when the paint thread
/// writes it.
///
/// # Errors
///
/// Fails if `out` cannot be written to.
pub(crate) fn write_exit_line<W: Write>(out: &mut W, outcome: &AttachOutcome) -> io::Result<()> {
    write!(out, "{outcome}\r\n")
}

/// Writes the outcome's line to the process's stdout and flushes it.
///
/// Call this after [`attach`](crate::attach) has returned, once the terminal
/// is restored.
///
/// # Errors
///
/// Fails if stdout cannot be written to.
pub fn report_exit(outcome: &AttachOutcome) -> io::Result<()> {
    let mut out = io::stdout().lock();
    write_exit_line(&mut out, outcome)?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_is_the_outcome_followed_by_a_carriage_return_and_newline() {
        let mut out = Vec::new();
        let outcome = AttachOutcome::Detached {
            session: "work".to_owned(),
        };
        write_exit_line(&mut out, &outcome).expect("write to a Vec");
        assert_eq!(out, b"[detached (from session work)]\r\n");
    }
}
