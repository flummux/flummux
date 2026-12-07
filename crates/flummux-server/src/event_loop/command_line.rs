//! Commands sent by `flummux <command>` from a shell, rather than typed as
//! keys by an attached client.
//!
//! They run as the human who owns the socket (`Actor::Human`), whatever pane
//! they name. `[agents]` governs the agent interface, not the command line.

use flummux_protocol::ServerMessage;

mod output;

use self::output::output;
use super::request::human;
use crate::bindings::{Binding, CommandLineError, parse_args};
use crate::command::{Command, CommandError, Outcome, Requester};
use crate::model::{ClientId, Focus, PaneId};
use crate::state::{StartReply, State};

/// Why a command line did not run.
#[derive(Debug, thiserror::Error)]
enum CommandLineFailure {
    /// The line is not a command.
    #[error(transparent)]
    Parse(#[from] CommandLineError),
    /// The command ran and failed.
    #[error(transparent)]
    Command(#[from] CommandError),
    /// The command only makes sense for an attached client.
    #[error("{0} is not available from the command line")]
    Refused(&'static str),
    /// The command shows something to a client and none is attached.
    #[error("no client attached")]
    NoClient,
}

impl State {
    /// Runs the command line `args` as the human, for the command-line client
    /// `client`, aimed at `pane` or, without one, at the most recently used
    /// session.
    ///
    /// The result is the reply to send, except for a `source-file`, which
    /// replies once the file has been read, and a command that creates a
    /// pane, which replies once the pane's process has started or failed to.
    /// A `kill-server`'s reply is queued before the server stops, so it
    /// reaches the client before its connection closes.
    pub(super) fn command_line_request(
        &mut self,
        client: ClientId,
        args: &[String],
        pane: Option<u32>,
    ) -> Option<ServerMessage> {
        let (error, output) = match self.run_command_line(client, args, pane) {
            Ok(Some(Outcome::ReloadQueued)) => return None,
            Ok(Some(Outcome::PaneCreated { pane } | Outcome::WindowCreated { pane, .. })) => {
                self.owe_start_reply(pane, client, StartReply::CommandResult);
                return None;
            }
            Ok(Some(outcome)) => (None, output(&outcome)),
            Ok(None) => (None, String::new()),
            Err(err) => (Some(err.to_string()), String::new()),
        };
        Some(ServerMessage::CommandResult { error, output })
    }

    fn run_command_line(
        &mut self,
        client: ClientId,
        args: &[String],
        pane: Option<u32>,
    ) -> Result<Option<Outcome>, CommandLineFailure> {
        let binding = parse_args(args)?;
        if let Some(cmd) = unaimed(&binding, client) {
            return Ok(Some(self.dispatch(&human(client), cmd)?));
        }
        let focus = self.command_line_focus(pane)?;
        let Some(binding) = self.resolve_binding(&binding, focus) else {
            return Ok(None);
        };
        if let Some(name) = refused(binding) {
            return Err(CommandLineFailure::Refused(name));
        }
        let requester = match binding {
            Binding::DisplayMessage(_) => {
                let shown_on = self.latest_client_of(focus.session);
                Requester::Attached(shown_on.ok_or(CommandLineFailure::NoClient)?)
            }
            _ => Requester::Cli(client),
        };
        let Some(cmd) = self.command_for_binding(binding, requester, focus)? else {
            return Ok(None);
        };
        Ok(Some(self.dispatch(&human(client), cmd)?))
    }

    /// Where a command line aimed at `pane` runs.
    fn command_line_focus(&self, pane: Option<u32>) -> Result<Focus, CommandError> {
        match pane.map(PaneId) {
            Some(pane) => self
                .focus_of_pane(pane)
                .ok_or(CommandError::PaneNotFound(pane)),
            None => self.default_focus().ok_or(CommandError::NoSessions),
        }
    }
}

/// The command `binding` stands for when it needs no focus, so it runs
/// even with no session or with `$FLUMMUX_PANE` naming a pane that has gone.
fn unaimed(binding: &Binding, client: ClientId) -> Option<Command> {
    match binding {
        Binding::SourceFile(path) => Some(Command::SourceFile {
            path: path.clone(),
            requester: Some(Requester::Cli(client)),
        }),
        Binding::KillServer => Some(Command::KillServer),
        _ => None,
    }
}

/// The name of the command `binding` is, if it only makes sense for an
/// attached client.
fn refused(binding: &Binding) -> Option<&'static str> {
    match binding {
        Binding::Detach => Some("detach-client"),
        Binding::SendPrefix { .. } => Some("send-prefix"),
        _ => None,
    }
}
