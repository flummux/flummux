//! The line printed once the terminal is back, saying how the attachment
//! ended.
//!
//! It lives here because the client is the one crate that owns the terminal's
//! output. `writeln!` rather than `println!`, so that the workspace's ban on
//! stray prints still catches anything else.

use crate::AttachOutcome;
use std::io::{self, Write};

/// Writes the outcome's line, such as `[detached (from session 0)]`, to `out`.
///
/// # Errors
///
/// Fails if `out` cannot be written to.
pub fn write_exit_line<W: Write>(out: &mut W, outcome: &AttachOutcome) -> io::Result<()> {
    writeln!(out, "{outcome}")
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
    fn the_line_is_the_outcome_followed_by_a_newline() {
        let mut out = Vec::new();
        let outcome = AttachOutcome::Detached {
            session: "work".to_owned(),
        };
        write_exit_line(&mut out, &outcome).expect("write to a Vec");
        assert_eq!(out, b"[detached (from session work)]\n");
    }
}
