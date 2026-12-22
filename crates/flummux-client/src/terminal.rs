//! The host terminal: the check that the client has one, and its raw mode.

use crate::attached::ClientError;
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use std::io::{self, IsTerminal};

/// Checks that there is a terminal to attach. [`attach`](crate::attach)
/// reads keys from stdin and draws on stdout, so both must be terminals.
///
/// To be called before a server is started or connected to, so that a
/// refusal leaves nothing behind.
///
/// # Errors
///
/// [`ClientError::NotATerminal`] if stdin or stdout is not a terminal.
pub fn require_terminal() -> Result<(), ClientError> {
    if io::stdin().is_terminal() && io::stdout().is_terminal() {
        Ok(())
    } else {
        Err(ClientError::NotATerminal)
    }
}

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
