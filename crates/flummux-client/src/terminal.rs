//! Host terminal raw mode.

use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use std::io;

/// Puts the host terminal in raw mode and takes it out again on drop, so the
/// user's shell is usable again however the client exits.
///
/// It only changes the terminal's termios state, which takes effect at once
/// (`TCSANOW`), so it never waits for output to drain. Everything written to
/// the terminal goes through the paint thread.
#[derive(Debug)]
pub(crate) struct TerminalGuard {
    _private: (),
}

impl TerminalGuard {
    /// Enables raw mode.
    pub(crate) fn enter() -> io::Result<TerminalGuard> {
        enable_raw_mode()?;
        Ok(TerminalGuard { _private: () })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        if let Err(e) = disable_raw_mode() {
            tracing::warn!(error = %e, "failed to disable raw mode");
        }
    }
}
