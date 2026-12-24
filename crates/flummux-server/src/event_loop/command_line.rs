//! Commands sent by `flummux <command>` from a shell, rather than typed as
//! keys by an attached client.
//!
//! They run as the human who owns the socket (`Actor::Human`), whatever pane
//! they name. Of `[agents]` only `command-line` concerns them, and it is
//! checked before a command gets here: an agent's process is refused, and
//! nothing of it is parsed (`State::command_line_refusal`).

use flummux_protocol::ServerMessage;

mod listing;
mod output;

use self::output::output;
use super::request::human;
use crate::bindings::{Binding, BufferBinding, CommandLineError, parse_args};
use crate::command::{
    Command, CommandError, Outcome, PaneFields, PaneScope, Requester, WindowScope,
};
use crate::format::Format;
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
    /// The command only makes sense for the client that typed it.
    #[error("{0} is not available from the command line")]
    Refused(&'static str),
    /// The command acts on an attached client and there is none.
    #[error("no client attached")]
    NoClient,
}

impl State {
    /// Runs the command line `args` as the human, for the command-line client
    /// `client`, aimed at `pane` or, without one, at the session a person
    /// created or attached to last.
    ///
    /// The result is the reply to send, except for a `source-file`, which
    /// replies once the file has been read, and a command that creates a
    /// pane or starts a new process in one, which replies once that process
    /// has started or failed to.
    /// A `kill-server`'s reply is queued before the server stops, so it
    /// reaches the client before its connection closes.
    pub(super) fn command_line_request(
        &mut self,
        client: ClientId,
        args: &[String],
        pane: Option<u32>,
    ) -> Option<ServerMessage> {
        let (error, output) = match self.run_command_line(client, args, pane) {
            Ok(Some((Outcome::ReloadQueued, _))) => return None,
            Ok(Some((
                Outcome::PaneCreated { pane }
                | Outcome::WindowCreated { pane, .. }
                | Outcome::PaneRespawned { pane },
                _,
            ))) => {
                self.owe_start_reply(pane, client, StartReply::CommandResult);
                return None;
            }
            Ok(Some((outcome, format))) => {
                let user = |session| self.user_values(session);
                match output(&outcome, format.as_ref(), &user, self.output_bytes()) {
                    Ok(text) => (None, text),
                    Err(err) => (Some(err.to_string()), String::new()),
                }
            }
            Ok(None) => (None, String::new()),
            Err(err) => (Some(err.to_string()), String::new()),
        };
        Some(ServerMessage::CommandResult { error, output })
    }

    /// Runs the command line `args`: its outcome and the `-F` format its
    /// output is written with, or `None` when it had nothing to run.
    fn run_command_line(
        &mut self,
        client: ClientId,
        args: &[String],
        pane: Option<u32>,
    ) -> Result<Option<(Outcome, Option<Format>)>, CommandLineFailure> {
        let binding = parse_args(args)?;
        binding.needs_an_argument()?;
        if let Some(cmd) = unaimed(&binding, client) {
            let outcome = self.dispatch(&human(client), cmd)?;
            return Ok(Some((outcome, binding.format().cloned())));
        }
        let focus = self.command_line_focus(pane)?;
        let Some(binding) = self.resolve_binding(&binding, focus) else {
            return Ok(None);
        };
        binding.needs_an_argument()?;
        if let Some(name) = refused(binding) {
            return Err(CommandLineFailure::Refused(name));
        }
        let requester = self.command_line_requester(binding, client, focus)?;
        let Some(cmd) = self.command_for_binding(binding, requester, focus)? else {
            return Ok(None);
        };
        let outcome = self.dispatch(&human(client), cmd)?;
        Ok(Some((outcome, binding.format().cloned())))
    }

    /// Who asks for `binding` when the command-line client `client` runs it
    /// at `focus`: an attached client, for a command that acts on one, or
    /// `client` itself.
    ///
    /// A message, the pane numbers and a tree go to a client of the session
    /// they are aimed at. `switch-client -t` moves a client of the session
    /// the command runs in, as the one it names is where that client goes. A
    /// target that does not exist is reported before a missing client.
    fn command_line_requester(
        &self,
        binding: &Binding,
        client: ClientId,
        focus: Focus,
    ) -> Result<Requester, CommandLineFailure> {
        Ok(match binding {
            Binding::DisplayMessage { print: false, .. }
            | Binding::DisplayPanes
            | Binding::ChooseTree(_)
            | Binding::SwitchSession(_) => {
                let aimed = self.aim(binding, focus)?;
                let session = match binding {
                    Binding::SwitchSession(_) => focus.session,
                    _ => aimed.session,
                };
                let viewer = self.latest_client_of(session);
                Requester::Attached(viewer.ok_or(CommandLineFailure::NoClient)?)
            }
            Binding::Buffer(BufferBinding::Set {
                clipboard: true, ..
            }) => self
                .latest_client_of(focus.session)
                .map_or(Requester::Cli(client), Requester::Attached),
            Binding::Copy(copy) if copy.copies() => self
                .latest_client_of(focus.session)
                .map_or(Requester::Cli(client), Requester::Attached),
            _ => Requester::Cli(client),
        })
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
/// The lists of the whole server are among them, so a server with no
/// sessions answers them with nothing rather than with `no sessions`, and
/// so are the paste buffer commands, which are server-wide, except a paste
/// and a `set-buffer -w`, which need a pane and a session.
fn unaimed(binding: &Binding, client: ClientId) -> Option<Command> {
    match binding {
        Binding::SourceFile(path) => Some(Command::SourceFile {
            path: path.clone(),
            requester: Some(Requester::Cli(client)),
        }),
        Binding::KillServer => Some(Command::KillServer),
        Binding::ListSessions(_) => Some(Command::ListSessions),
        Binding::ListWindows { all: true, .. } => Some(Command::ListWindows {
            scope: WindowScope::All,
        }),
        Binding::ListPanes {
            all: true, format, ..
        } => Some(Command::ListPanes {
            scope: PaneScope::All,
            fields: PaneFields::written_by(format.as_ref()),
        }),
        Binding::Buffer(buffer) if buffer.is_unaimed() => {
            buffer.command(Requester::Cli(client), None)
        }
        _ => None,
    }
}

/// The name of the command `binding` is, if it only makes sense for the
/// client that typed it.
fn refused(binding: &Binding) -> Option<&'static str> {
    match binding {
        Binding::Detach => Some("detach-client"),
        Binding::SendPrefix { .. } => Some("send-prefix"),
        Binding::SwitchClient(_) => Some("switch-client -T"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reloads_kill_server_and_the_lists_of_everything_need_no_focus() {
        let windows = |all| Binding::ListWindows {
            all,
            target: None,
            format: None,
        };
        let panes = |all, session| Binding::ListPanes {
            all,
            session,
            target: None,
            format: None,
        };
        let all_windows = Command::ListWindows {
            scope: WindowScope::All,
        };
        let all_panes = Command::ListPanes {
            scope: PaneScope::All,
            fields: PaneFields::NONE,
        };
        let client = ClientId(1);
        let reload = Command::SourceFile {
            path: None,
            requester: Some(Requester::Cli(client)),
        };
        let table = [
            (Binding::SourceFile(None), Some(reload)),
            (Binding::KillServer, Some(Command::KillServer)),
            (Binding::ListSessions(None), Some(Command::ListSessions)),
            (windows(true), Some(all_windows)),
            (windows(false), None),
            (panes(true, false), Some(all_panes)),
            (panes(false, true), None),
            (panes(false, false), None),
            (Binding::HasSession(None), None),
            (Binding::KillSession(None), None),
            (Binding::ZoomPane, None),
        ];
        for (binding, command) in table {
            assert_eq!(unaimed(&binding, client), command, "{binding:?}");
        }
    }

    #[test]
    fn buffer_commands_need_no_focus_but_a_paste_and_a_clipboard() {
        let set = |clipboard| {
            Binding::Buffer(BufferBinding::Set {
                name: None,
                text: "x".into(),
                append: false,
                clipboard,
            })
        };
        let sets = Command::SetBuffer {
            name: None,
            text: "x".into(),
            append: false,
            clipboard: None,
            shown: None,
            pin: None,
        };
        let table = [
            (set(false), Some(sets)),
            (set(true), None),
            (
                Binding::Buffer(BufferBinding::Rename {
                    name: None,
                    new_name: "n".into(),
                }),
                Some(Command::RenameBuffer {
                    name: None,
                    new_name: "n".into(),
                    pin: None,
                }),
            ),
            (
                Binding::Buffer(BufferBinding::Delete(None)),
                Some(Command::DeleteBuffer {
                    name: None,
                    pin: None,
                }),
            ),
            (
                Binding::Buffer(BufferBinding::List),
                Some(Command::ListBuffers),
            ),
            (
                Binding::Buffer(BufferBinding::Paste {
                    name: None,
                    delete: false,
                    bracket: true,
                    separator: None,
                    target: None,
                }),
                None,
            ),
        ];
        for (binding, command) in table {
            assert_eq!(unaimed(&binding, ClientId(1)), command, "{binding:?}");
        }
    }
}
